use crate::bound_pages::achievements::Tab as AchievementTab;
use super::*;
use crate::navigation_model::{COMMANDS, Overlay, UiCommand};
use dewpoint_voice::{HandsFree, VoiceCommand};

/// Navigation history holds only local page identities, never device intents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Location {
    page: usize,
    section: Option<usize>,
    voice_panel: usize,
    achievement_tab: AchievementTab,
}
impl Location {
    fn capture(s: &State) -> Self {
        let (section, voice_panel) = if s.page == 6 {
            (s.experience.section, s.experience.voice_panel)
        } else { (None, 0) };
        Self { page: s.page, section, voice_panel, achievement_tab:s.achievement_tab }
    }
}
#[derive(Debug)]
struct LastReply {
    display: String,
    spoken: Option<String>,
}
#[derive(Debug, Default)]
pub(crate) struct Navigator {
    pub(crate) paused: bool,
    history: Vec<Location>,
    // Only a bounded display result and separately vetted speech are retained.
    // Repeat never reruns the query or replays an action against a new device.
    reply: Option<LastReply>,
}
impl Navigator {
    fn remember(&mut self, location: Location) {
        if self.history.last() == Some(&location) { return; }
        if self.history.len() == 16 { self.history.remove(0); }
        self.history.push(location);
    }
    pub(super) fn reset_voice_session(&mut self) {
        self.paused = false;
        self.reply = None;
        // Keep page navigation independent of microphone generations.
    }
}

pub(super) fn allowed_while_paused(route: &VoiceRoute) -> bool {
    match route {
        VoiceRoute::HandsFree(HandsFree::Resume | HandsFree::Cancel | HandsFree::Pause)
        | VoiceRoute::VoiceAlreadyMuteRequested | VoiceRoute::LocalStartInvalidated(_) => true,
        VoiceRoute::LocalPhysicalReview(review) => {
            matches!(review.command, VoiceCommand::StopSession | VoiceCommand::StopCurve)
        }
        _ => false,
    }
}

fn title(page: usize) -> &'static str {
    COMMANDS.iter().find(|entry| entry.command == UiCommand::Page(page))
        .map_or("Dewpoint", |entry| entry.title)
}

fn location(s: &State) -> String {
    if s.error_popup.is_some() {
        return "An error is open. Say close dialog to dismiss it.".into();
    }
    if s.navigation.overlay != Overlay::None {
        return "A dialog is open. Say close dialog to return to the page.".into();
    }
    if s.page == 6 {
        return format!("Settings. {}.", crate::settings_nav::current_title(s));
    }
    if s.page==5 && s.achievement_tab==AchievementTab::Challenges {return "Achievements. Challenges.".into();}
    if s.page==5 && s.achievement_tab==AchievementTab::Progress { return "Achievements. Progress.".into(); }
    format!("Page {}. {}.", s.page + 1, title(s.page))
}

fn hint(page: usize) -> &'static str {
    match page {
        0 => "Ask for battery, temperature, device or session status.",
        1 => "Say scroll down to explore curves, or open history to review a run.",
        2 => "Ask for your active profile or say open device picker.",
        3 => "Ask for brightness or say open appearance for app colors.",
        4 => "Say open last session, show profiles, or show all history.",
        5 => "Say open progress or scroll down.",
        6 => "Say find setting followed by a topic, such as GPU or captions.",
        _ => "Say next theme, previous theme, or turn on high contrast.",
    }
}

pub(crate) fn guide(p: Palette, s: &State) -> El {
    let prefs = current_voice_prefs(s).for_family(carta_family(s));
    let name = wake_word(&prefs.wake_word).map(|w| w.label).unwrap_or(&prefs.wake_word);
    let wake = if prefs.wake_enabled { format!("{name}, ") } else { String::new() };
    let example = format!("{wake}take me home");
    let empty = TextEdit::new("");
    let edit = s.service_ui.practice.as_ref().unwrap_or(&empty);
    let phrase = edit.text.trim();
    let feedback = if phrase.is_empty() {
        "Preview a request without running it. No microphone needed.".into()
    } else {
        format!("{} · practice only", dewpoint_voice::preview_request(phrase, &prefs))
    };
    let mut panel = col().key("hands-free-guide").w_full().min_w(0.).gap(9.)
        .child(label("Try a phrase", 17., 650., TEXT))
        .child(row().w_full().min_w(0.).center_y().gap(8.)
            .child(crate::text_fields::single_line(edit, TextStyle::new(13., 500.))
                .key("voice-try").label("Practice a voice request without executing it")
                .max_len(160).grow(1.).min_w(0.).h(36.).px(10.).radius(8.)
                .fill(p.inset_surface()).color(crate::c(TEXT)).placeholder(example, crate::c(DIM))
                .on_edit_opt(|s: &mut State| Some(s.service_ui.practice.get_or_insert_with(|| TextEdit::new("")))))
            .child(button(p, "voice-try-clear", "Clear", !edit.text.is_empty())
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.service_ui.practice = None;
                    tx.focus_when_shown("voice-try", true);
                })))
        .child(label(feedback, 13., 500., if phrase.is_empty() { MUTED } else { p.primary })
            .key("voice-try-result").role("status").w_full().wrap_anywhere())
        .child(crate::settings_nav::separator())
        .child(label("Jump to a page", 15., 650., TEXT))
        .child(label(format!("Say “{wake}profiles”. Or say “{wake}show numbers”, then “three”."),
            12.5, 450., TEXT).w_full().wrap());
    let mut choices = row().gap(6.).flex_wrap().w_full();
    for entry in COMMANDS {
        if let UiCommand::Page(page) = entry.command {
            choices = choices.child(crate::experience::chip(p, format!("{}  {}", page + 1, entry.title))
                .key(format!("hands-free-page-{page}")).on_press(move |s: &mut State| s.page(page)));
        }
    }
    panel = panel.child(choices)
        .child(label(if prefs.wake_enabled {
            format!("After “{name}, profiles” you have {} seconds to say “scroll down” or “go back”.", prefs.phrase_window_ms as f32 / 1000.)
        } else {
            "Your wake word is optional. Say a request directly.".to_string()
        }, 12., 450., MUTED).w_full().wrap());
    for (group, examples) in [
        ("Navigate", "Take me home · Next page · Go back · Scroll down"),
        ("Ask", "Battery level · How hot is it · Active profile · Time remaining"),
        ("Get help", "Where am I · What can you do · Say that again"),
        ("Settings", "Open voice settings · Find setting GPU · Open spoken replies"),
        ("Display", "Open HUD · Turn on captions · Make text larger"),
        ("Voice", "Pause hands free · Resume hands free · Mute"),
        ("Session", "Start a session · Stop session"),
    ] {
        panel = panel.child(crate::settings_nav::separator()).child(
            row().w_full().gap(12.).center_y()
                .child(label(group, 13.5, 600., TEXT).w(100.))
                .child(label(examples, 13., 450., MUTED).grow(1.).min_w(0.).wrap()));
    }
    let start = match (prefs.wake_enabled, prefs.start_mode) {
        (true, VoiceStartMode::Direct) => "Say the wake word and device command together. An exact Start can begin heating immediately.",
        (true, VoiceStartMode::Confirm) => "Say the wake word and device command together. Repeat the wake word with “confirm start” when asked.",
        (false, VoiceStartMode::Direct) => "An exact Start can begin heating immediately without a wake word.",
        (false, VoiceStartMode::Confirm) => "Say “confirm start” when asked, or “cancel start” to dismiss.",
    };
    panel.child(label(start, 12., 550., TEXT).w_full().wrap())
        .child(label("Pause keeps listening. Mute stops capture. Press Ctrl+Shift+M to unmute.", 12., 500., TEXT).wrap())
}

impl State {
    pub(crate) fn remember_hands_free_location(&mut self) {
        let current = Location::capture(self);
        self.service_ui.navigator.remember(current);
    }

    fn remember_settings_transition(&mut self, previous: Location) {
        if previous.page == 6 && Location::capture(self) != previous {
            self.service_ui.navigator.remember(previous);
        }
    }

    pub(crate) fn open_hands_free(&mut self, tx: &mut Tx) {
        let previous = Location::capture(self);
        self.page(6);
        self.experience.search = None;
        crate::settings_nav::open(self, Some(crate::settings_nav::VOICE), tx);
        tx.scroll_center_in_instant("settings-page", "service-voice-toggle");
        // A disabled or hidden microphone control must not strand keyboard focus.
        let enable_available = local_voice_can_begin(self) && self.ai.is_some();
        tx.focus_when_shown(if enable_available { "service-voice-toggle" }
            else { "settings-search" }, true);
        self.remember_settings_transition(previous);
    }

    fn hands_free_page(&mut self, page: usize) -> String {
        if page >= 8 {
            return "Choose a page from one to eight.".into();
        }
        self.page(page);
        self.voice_open_primary();
        location(self)
    }

    pub(super) fn hands_free_action(&mut self, action: HandsFree, tx: &mut Tx) -> String {
        match action {
            HandsFree::Pause => {
                self.service_ui.navigator.paused = true;
                "Hands-Free paused. Microphone remains on. Stop is still available.".into()
            }
            HandsFree::Resume => {
                self.service_ui.navigator.paused = false;
                "Hands-Free resumed.".into()
            }
            HandsFree::Repeat => self.service_ui.navigator.reply.as_ref()
                .map(|reply| reply.display.clone())
                .unwrap_or_else(|| "No previous spoken reply.".into()),
            HandsFree::ReadPage => {
                let snapshot = self.bridge.snapshot();
                let summary = match self.page {
                    0 => voice_status_summary(VoiceStatusQuery::Session, &snapshot, now_ms()),
                    1 => format!("{} curves in the current library.", snapshot.curves.len()),
                    2 => format!("{} profiles loaded.", snapshot.profiles.len()),
                    4 => format!("{} recorded sessions.", snapshot.stats.total_sessions),
                    5 if self.achievement_tab==AchievementTab::Progress => "Device tracking, maintenance and creative tools.".into(),
                    5 => format!("Level {}. {} achievements unlocked.", snapshot.level.level,
                        snapshot.achievements.iter().filter(|a| a.unlocked).count()),
                    _ => hint(self.page).to_owned(),
                };
                format!("{} {summary}", location(self))
            }
            HandsFree::Help | HandsFree::Numbers => {
                let context = hint(self.page);
                let previous = Location::capture(self);
                self.page(6);
                self.experience.search = None;
                crate::settings_nav::open(self, Some(crate::settings_nav::VOICE), tx);
                crate::settings_nav::voice_tab(self, 3, tx);
                self.remember_settings_transition(previous);
                self.voice_open_primary();
                if action == HandsFree::Numbers {
                    "One home. Two curves. Three profiles. Four lights. Five history. Six achievements. Seven settings. Eight appearance.".into()
                } else {
                    format!("{context} Say show numbers for all pages, or go back to return.")
                }
            }
            HandsFree::Setting(request) => crate::voice_settings::dispatch(self,request),
            HandsFree::FindSetting(query) => {
                let previous = Location::capture(self);
                self.page(6);
                self.voice_open_primary();
                let result = crate::settings_nav::find_spoken(self, &query, tx);
                self.remember_settings_transition(previous);
                result
            }
            HandsFree::Page(page) => self.hands_free_page(usize::from(page)),
            HandsFree::Progress => {
                let previous=Location::capture(self);
                self.page(5);
                self.achievement_tab=AchievementTab::Progress;
                if previous.page==5 && previous.achievement_tab!=AchievementTab::Progress { self.service_ui.navigator.remember(previous); }
                self.voice_open_primary();
                location(self)
            },
            HandsFree::Next => self.hands_free_page((self.page + 1) % 8),
            HandsFree::Previous => self.hands_free_page((self.page + 7) % 8),
            HandsFree::Back | HandsFree::Cancel => {
                if self.error_popup.is_some() || self.navigation.overlay != Overlay::None {
                    return self.apply_voice_app_route(&VoiceRoute::CloseDialog).unwrap_or_default();
                }
                if action == HandsFree::Cancel {
                    if self.experience.search.take().is_some() {
                        return "Search cleared.".into();
                    }
                    return "No pending start or dialog. Active sessions are unchanged.".into();
                }
                let Some(previous) = self.service_ui.navigator.history.pop() else {
                    return "No earlier page in this navigation history.".into();
                };
                // Restoring a destination must not push the abandoned location
                // back on the history stack, otherwise Back toggles forever.
                let history = std::mem::take(&mut self.service_ui.navigator.history);
                self.page(previous.page);
                if previous.page==5 { self.achievement_tab=previous.achievement_tab; }
                if previous.page == 6 {
                    self.experience.search = None;
                    crate::settings_nav::open(self, previous.section, tx);
                    if previous.section == Some(crate::settings_nav::VOICE) {
                        crate::settings_nav::voice_tab(self, previous.voice_panel, tx);
                    }
                }
                self.service_ui.navigator.history = history;
                self.voice_open_primary();
                location(self)
            }
            HandsFree::Up | HandsFree::Down | HandsFree::Top | HandsFree::Bottom => {
                if self.navigation.overlay != Overlay::None || self.error_popup.is_some() {
                    return "Close the dialog before scrolling the page.".into();
                }
                let key = match self.page {
                    0 => "dashboard-page",
                    1 => "curves-page",
                    2 => "profiles-page",
                    3 => "lantern-page",
                    4 if self.experience.lab.tab == crate::intelligence::Tab::Recent => {
                        let inner = if self.selected_session.is_some() { "history-inspector" } else { "history-record-list" };
                        match action {
                            HandsFree::Top => tx.scroll_to_instant(inner, 0., 0.),
                            HandsFree::Bottom => tx.scroll_to_bottom_instant(inner),
                            _ => tx.scroll_by_f64(inner, None, Some(if action == HandsFree::Down { 240. } else { -240. })),
                        }
                        "history-page"
                    }
                    4 => "lab-body",
                    5 if self.achievement_tab==AchievementTab::Challenges => "challenges-page",
                    5 if self.achievement_tab==AchievementTab::Progress => "achievements-progress-page",
                    5 => "achievements-page",
                    6 => "settings-page",
                    _ => "appearance-page",
                };
                match action {
                    HandsFree::Top => tx.scroll_to_instant(key, 0., 0.),
                    HandsFree::Bottom => tx.scroll_to_bottom_instant(key),
                    _ => tx.scroll_by_f64(key, None, Some(if action == HandsFree::Down { 240. } else { -240. })),
                }
                format!("Scroll requested on {}.", title(self.page))
            }
        }
    }

    fn speak_bounded(&self, text: String) {
        #[cfg(windows)]
        if self.live_launch && self.experience.setting("voice") != 0 && safe_reply(&text) {
            dewpoint_rune_preview::local_tts::speak_for(
                dewpoint_rune_preview::local_tts::Provider::Pocket, text, 0,
            );
        }
        #[cfg(not(windows))]
        let _ = text;
    }

    pub(super) fn remember_and_speak(&mut self, display: &str, spoken: Option<String>) {
        // A malformed/unbounded result is still visible to the existing UI but
        // must not leave a stale replayable reply behind.
        let spoken = spoken.filter(|text| safe_reply(text));
        if !safe_reply(display) {
            self.service_ui.navigator.reply = None;
        } else {
            self.service_ui.navigator.reply = Some(LastReply { display: display.to_owned(), spoken: spoken.clone() });
        }
        if let Some(text) = spoken { self.speak_bounded(text); }
    }

    pub(super) fn speak_navigation(&mut self, text: &str) {
        self.remember_and_speak(text, Some(text.to_owned()));
    }

    pub(super) fn speak_repeat(&self) {
        match self.service_ui.navigator.reply.as_ref() {
            Some(LastReply { spoken: Some(text), .. }) => {
                let repeat = format!("Previous reply: {text}");
                if safe_reply(&repeat) { self.speak_bounded(repeat); }
                else { self.speak_bounded("Previous reply is available in the voice result.".into()); }
            }
            Some(_) => self.speak_bounded("Previous reply is available in the voice result.".into()),
            None => self.speak_bounded("No previous spoken reply.".into()),
        }
    }
}

fn safe_reply(text: &str) -> bool {
    !text.is_empty() && text.len() <= 240 && !text.chars().any(char::is_control)
}

#[cfg(test)]
mod tests;
