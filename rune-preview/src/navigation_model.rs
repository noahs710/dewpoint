//! Keyboard routing shared by Rune shell and future command palette. No device actions.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    #[default]
    None,
    Palette,
    Shortcuts,
    DevicePicker,
    CurveImport,
    CurveRunConfirm,
    HistoryConfirm,
    Profile,
    Unlock,
    Cleaning,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    K,
    H,
    Digit(u8),
    Question,
    Escape,
    Up,
    Down,
    Enter,
    Other,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Navigation {
    pub page: usize,
    pub hud_open: bool,
    pub overlay: Overlay,
    pub query: String,
    pub selected: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Consumed,
    ActivateSelection(usize),
}
impl Navigation {
    pub fn open(&mut self, overlay: Overlay) {
        self.overlay = overlay;
        if overlay == Overlay::Palette {
            self.query.clear();
            self.selected = 0;
        }
    }
    pub fn set_query(&mut self, query: String) {
        if self.overlay == Overlay::Palette {
            self.query = query;
            self.selected = 0;
        }
    }
    pub fn key(&mut self, k: Key, m: Modifiers, text_focus: bool, result_count: usize) -> Outcome {
        if m.command && m.alt && k == Key::H {
            self.hud_open = !self.hud_open;
            return Outcome::Consumed;
        }
        if m.command && !m.alt && k == Key::K {
            if self.overlay == Overlay::Palette {
                self.open(Overlay::None);
                self.query.clear();
                self.selected = 0;
            } else {
                self.open(Overlay::Palette)
            }
            return Outcome::Consumed;
        }
        if m.command && !m.alt {
            if let Key::Digit(n) = k {
                if (1..=8).contains(&n) && self.overlay != Overlay::Palette {
                    self.page = usize::from(n - 1);
                    if self.overlay == Overlay::Shortcuts {
                        self.open(Overlay::None);
                    }
                    return Outcome::Consumed;
                }
            }
        }
        if !m.command
            && !m.alt
            && k == Key::Question
            && !text_focus
            && self.overlay != Overlay::Palette
        {
            if self.overlay == Overlay::Shortcuts {
                self.open(Overlay::None)
            } else {
                self.open(Overlay::Shortcuts)
            }
            return Outcome::Consumed;
        }
        if !m.command && !m.alt && k == Key::Escape && self.overlay != Overlay::None {
            self.open(Overlay::None);
            self.query.clear();
            self.selected = 0;
            return Outcome::Consumed;
        }
        if self.overlay == Overlay::Palette && !m.command && !m.alt {
            self.selected = self.selected.min(result_count.saturating_sub(1));
            match k {
                Key::Up => {
                    self.selected = self.selected.saturating_sub(1);
                    return Outcome::Consumed;
                }
                Key::Down => {
                    self.selected = (self.selected + 1).min(result_count.saturating_sub(1));
                    return Outcome::Consumed;
                }
                Key::Enter if result_count > 0 => return Outcome::ActivateSelection(self.selected),
                Key::Enter => return Outcome::Consumed,
                _ => {}
            }
        }
        Outcome::Pass
    }
}
/// Local commands used by the searchable palette. Device commands are never emitted here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiCommand {
    Page(usize),
    ToggleHud,
    ShowShortcuts,
    DevicePicker,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandEntry {
    pub title: &'static str,
    pub terms: &'static str,
    pub command: UiCommand,
}
pub const COMMANDS: [CommandEntry; 11] = [
    CommandEntry {
        title: "Control Deck",
        terms: "dashboard home telemetry",
        command: UiCommand::Page(0),
    },
    CommandEntry {
        title: "Heat Curve Studio",
        terms: "curves editor",
        command: UiCommand::Page(1),
    },
    CommandEntry {
        title: "Flash Profiles",
        terms: "profiles slots",
        command: UiCommand::Page(2),
    },
    CommandEntry {
        title: "Mood Lights",
        terms: "lantern led appearance color",
        command: UiCommand::Page(3),
    },
    CommandEntry {
        title: "Session History",
        terms: "history logs",
        command: UiCommand::Page(4),
    },
    CommandEntry {
        title: "Achievements",
        terms: "stats xp levels",
        command: UiCommand::Page(5),
    },
    CommandEntry {
        title: "Settings",
        terms: "settings api data",
        command: UiCommand::Page(6),
    },
    CommandEntry {
        title: "Appearance",
        terms: "themes glass opacity",
        command: UiCommand::Page(7),
    },
    CommandEntry {
        title: "Toggle HUD overlay",
        terms: "hud overlay floating",
        command: UiCommand::ToggleHud,
    },
    CommandEntry {
        title: "Show keyboard shortcuts",
        terms: "keys help shortcuts",
        command: UiCommand::ShowShortcuts,
    },
    CommandEntry {
        title: "Connect a device",
        terms: "bluetooth device picker carta puffco",
        command: UiCommand::DevicePicker,
    },
];
pub fn filtered_commands(query: &str) -> Vec<CommandEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    COMMANDS
        .iter()
        .copied()
        .filter(|entry| {
            let hay = format!("{} {}", entry.title, entry.terms).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}
impl Navigation {
    pub fn apply_local_command(&mut self, c: UiCommand) {
        self.open(Overlay::None);
        self.query.clear();
        self.selected = 0;
        match c {
            UiCommand::Page(page) if page < 8 => self.page = page,
            UiCommand::Page(_) => {}
            UiCommand::ToggleHud => self.hud_open = !self.hud_open,
            UiCommand::ShowShortcuts => self.open(Overlay::Shortcuts),
            UiCommand::DevicePicker => self.open(Overlay::DevicePicker),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_local_commands_no_hidden_device_ops() {
        let entries = filtered_commands("  glass THEME ");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].command, UiCommand::Page(7));
        assert!(filtered_commands("nothing available xyz").is_empty());
        let mut n = Navigation::default();
        n.open(Overlay::Palette);
        n.apply_local_command(UiCommand::DevicePicker);
        assert_eq!(n.overlay, Overlay::DevicePicker);
        assert_eq!(n.page, 0);
    }

    fn cmd() -> Modifiers {
        Modifiers {
            command: true,
            ..Default::default()
        }
    }
    #[test]
    fn nav_and_palette_focus() {
        let mut n = Navigation::default();
        assert_eq!(n.key(Key::Digit(8), cmd(), false, 0), Outcome::Consumed);
        assert_eq!(n.page, 7);
        n.key(Key::K, cmd(), true, 0);
        assert_eq!(n.overlay, Overlay::Palette);
        assert_eq!(n.key(Key::Digit(2), cmd(), true, 0), Outcome::Pass);
        assert_eq!(n.page, 7);
        n.key(Key::Escape, Modifiers::default(), true, 0);
        assert_eq!(n.overlay, Overlay::None);
    }
    #[test]
    fn exact_selection_no_empty_action() {
        let mut n = Navigation::default();
        n.open(Overlay::Palette);
        for _ in 0..10 {
            n.key(Key::Down, Modifiers::default(), true, 3);
        }
        assert_eq!(
            n.key(Key::Enter, Modifiers::default(), true, 3),
            Outcome::ActivateSelection(2)
        );
        n.set_query("new".into());
        assert_eq!(n.selected, 0);
        assert_eq!(
            n.key(Key::Enter, Modifiers::default(), true, 0),
            Outcome::Consumed
        );
    }
    #[test]
    fn typing_question_is_not_modal() {
        let mut n = Navigation::default();
        assert_eq!(
            n.key(Key::Question, Modifiers::default(), true, 0),
            Outcome::Pass
        );
        assert_eq!(n.overlay, Overlay::None);
        assert_eq!(
            n.key(Key::Question, Modifiers::default(), false, 0),
            Outcome::Consumed
        );
        assert_eq!(n.overlay, Overlay::Shortcuts);
        let m = Modifiers {
            command: true,
            alt: true,
            shift: false,
        };
        assert_eq!(n.key(Key::H, m, false, 0), Outcome::Consumed);
        assert!(n.hud_open);
    }
}
