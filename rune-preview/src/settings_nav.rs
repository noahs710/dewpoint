use crate::{
    DIM, MUTED, Palette, State, TEXT, c, ca, experience::chip, interactive_feedback, label,
};
use rune::{El, ScrollSpec, TextEdit, TextStyle, Tx, col, el, row};

pub const VOICE: usize = 6;
pub const API: usize = 7;
const APPEARANCE: usize = 8;
pub const DIAGNOSTICS: usize = 9;
pub const SOUNDS: usize = 10;
/// Quiet rules group settings without competing with translucent navigation.
pub(crate) fn separator() -> El { el().h(1.).w_full().fill(ca(0xffffff, 0.10)) }

/// Material face for a single functional control. Uses the shared selected
/// lens without backdrop sampling; ordinary controls have only a modest rim
/// and a top highlight. Never use it on a passive content group.
pub(crate) fn selection_face(node: El, p: Palette, selected: bool) -> El {
    if selected {
        crate::glass_surface_candidate::lens(node, p)
    } else {
        node.fill(ca(0xffffff,0.04))
            .border(1.,ca(0xffffff,0.075))
    }
}

pub(crate) fn color_swatch(color:u32,selected:bool,enabled:bool)->El{
    let mut inner=el().size(25.,25.).center().radius(13.).fill(ca(color,if enabled{1.}else{0.6}));
    if selected {
        inner=inner.child(crate::icon("\u{E182}",16.,crate::palette::accent_foreground(color),false));
    }
    interactive_feedback(el().size(34.,34.).center().radius(17.)
        .border(1.5,ca(color,if selected{1.}else{0.})),color,enabled)
        .role("button").checked(selected).aria_disabled(!enabled).disabled(!enabled).focusable(enabled)
        .child(inner)
}

pub(crate) fn tab_bar(p:Palette)->El{
    row().w_full().min_w(0.).gap(4.).padding(4.).radius(12.).fill(p.inset_surface()).flex_wrap()
}

pub(crate) fn tab(p:Palette,title:impl Into<String>,active:bool)->El{
    let title=title.into();
    let item=el().label(title.clone()).role("button").focusable(true).checked(active)
        .h(34.).grow(1.).flex_basis(0.).min_w(108.).center().radius(8.)
        .child(label(title,13.,if active {650.}else{500.},if active {TEXT}else{MUTED}));
    interactive_feedback(selection_face(item,p,active),p.primary,true)
}

/// A common desktop push-button treatment. Only the principal action is tinted.
pub(crate) fn control_surface(node: El, p: Palette, prominent: bool, enabled: bool) -> El {
    let node=node.radius(8.);
    let surface = if prominent && enabled {
        selection_face(node,p,true)
    } else if enabled {
        let light=p.glass.light();
        node.fill(ca(0xffffff,0.055))
            .linear_gradient(2.35,[(0.,ca(p.pearl(),0.025+0.055*light)),(0.42,ca(0xffffff,0.012)),(1.,ca(0x000000,0.025))])
            .border_linear_gradient(1.,2.2,[(0.,ca(p.pearl(),0.12+0.12*light)),(0.5,ca(0xffffff,0.065)),(1.,ca(p.pearl(),0.10))])
            .box_shadow(crate::glass_surface_candidate::inset_shadow(0.,0.6,1.,ca(0xffffff,0.03+0.04*light)))
    } else {
        node.fill(ca(0xffffff,0.035)).border(1.,ca(0xffffff,0.06))
    };
    interactive_feedback(surface, p.primary, enabled)
}

/// A presentation-only section that keeps optional settings out of the way.
/// It never dispatches, persists, or starts an app service.
pub(crate) fn disclosure(p: Palette, s: &State, key: &'static str, title: &'static str,
    summary: impl Into<String>, details: impl FnOnce() -> El) -> El {
    let open = s.experience.settings_expanded.contains(key);
    let summary = summary.into();
    let mut content = col().w_full().min_w(0.).gap(8.)
        .child(separator());
    let header = row().w_full().min_w(0.).gap(12.).center_y().radius(7.).px(6.).py(7.)
        .key(format!("settings-disclosure-{key}")).role("button")
        .label(format!("{} {title}", if open { "Hide" } else { "Show" }))
        .checked(open).focusable(true)
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(label(title, 13., 650., TEXT).wrap().min_w(0.))
            .child(label(summary, 11.5, 400., MUTED).wrap().min_w(0.)))
        .child(selection_face(el().radius(7.).px(9.).py(5.).center(),p,open)
            .child(label(if open { "Hide  \u{25BE}" } else { "Show  \u{203A}" }, 12., 550., if open{TEXT}else{MUTED})));
    content = content.child(interactive_feedback(header, p.primary, true)
        .on_press(move |s: &mut State| {
            if !s.experience.settings_expanded.remove(key) {
                s.experience.settings_expanded.insert(key);
            }
        }));
    if open { content = content.child(col().w_full().min_w(0.).px(6.).pb(8.).child(details())); }
    content
}

struct Topic {
    title: &'static str,
    key: &'static str,
    section: Option<usize>,
    terms: &'static str,
    group: &'static str,
}
const TOPICS: &[Topic] = &[
    Topic {
        title: "General",
        key: "nav-general",
        section: None,
        group: "ESSENTIALS",
        terms: "device bluetooth scan pairing picker connection reconnect battery firmware mac cycles serial hardware protocol uptime lifetime odometer remember recording auto-record sessions safety live scoring overlay tray minimize close open launch startup start windows achievements celebrate unlocks notifications",
    },
    Topic {
        title: "Hands-Free & AI",
        key: "nav-voice",
        section: Some(VOICE),
        group: "",
        terms: "voice handsfree hands free microphone mic whisper gpu cpu vulkan hardware acceleration recognition quality backend wake word phrase window timeout vocabulary alias recognition words optional required direct start confirm speech local models vision command input practice shortcut custom shortcuts reply replies spoken speaker pocket neural voice output windows transcription transcribe humor style length engine hold text to speech tts record audio uninstall installed files runtime repair downloads downloaded management guide",
    },
    Topic {
        title: "Voice coach & display",
        key: "tools-0",
        section: Some(0),
        group: "",
        terms: "break breaks reminder reminders usage summary awareness voice coach automatic session prompts status warmup warming ready breathing pace frequency text size accessibility contrast motion reduced captions keyboard forecast spoken replies",
    },
    Topic {
        title: "Sounds",
        key: "nav-sounds",
        section: Some(SOUNDS),
        group: "",
        terms: "sound sounds app notification chime chimes tone tones effects audible muted mute volume",
    },
    Topic {
        title: "Appearance",
        key: "experience-expand",
        section: Some(APPEARANCE),
        group: "",
        terms: "customization personalization layout edit hud widget widgets accent hex color colors ambient overlay adaptive size order theme themes temperature score position tint gradient presets floating mini player",
    },
    Topic {
        title: "Session cards",
        key: "tools-1",
        section: Some(1),
        group: "SESSIONS",
        terms: "session cards share export png svg cloud lab temperature thermal tracking historical score tags",
    },
    Topic {
        title: "Device care",
        key: "tools-4",
        section: Some(4),
        group: "DEVICE & DATA",
        terms: "health maintenance chamber battery thermal link connection doctor timeline firmware workspace history events inspection",
    },
    Topic {
        title: "Data & updates",
        key: "tools-5",
        section: Some(5),
        group: "",
        terms: "storage backup backups restore recover recovery export clear delete session sessions history data automatic local routines automation retention clean diagnostics updates update mini player",
    },
    Topic {
        title: "Local API",
        key: "nav-api",
        section: Some(API),
        group: "ADVANCED",
        terms: "rest server websocket port address copy localhost",
    },
    Topic {
        title: "Connection diagnostics",
        key: "nav-diagnostics",
        section: Some(DIAGNOSTICS),
        group: "",
        terms: "bluetooth transport host latency cadence timing read request batch polling stale sample interval diagnostics troubleshooting connection error adapter health",
    },
];

// Match complete words or their prefixes; "ai" must not match "pairing" or
// "maintenance". Ignore connective words so visible labels and plain-language
// searches (for example, "open with Windows") lead to the same section.
fn words(value: &str) -> impl Iterator<Item = &str> {
    value.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

fn topic_matches(topic: &Topic, query: &str) -> bool {
    let mut terms = format!("{} {}", topic.title, topic.terms);
    for option in OPTIONS.iter().filter(|route|route.0==topic.section) {
        terms.push(' ');
        terms.push_str(option.2);
        terms.push(' ');
        terms.push_str(option.5);
    }
    terms.make_ascii_lowercase();
    // Empty search means all sections; a nonempty connective-only utterance
    // is not a valid query and must not silently match everything.
    let mut fragments = words(query)
        .filter(|w| !matches!(*w, "a" | "an" | "and" | "the" | "to" | "with" | "for" | "on" | "in" | "of"))
        .peekable();
    (query.trim().is_empty() || fragments.peek().is_some())
        && fragments.all(|fragment| words(&terms).any(|term| term.starts_with(fragment)))
}

fn includes(query: &str, term: &str) -> bool {
    words(query).any(|word| word == term || (word.len() >= 3 && term.starts_with(word)))
}

fn voice_panel_for_query(query: &str) -> usize {
    let has = |word: &str| includes(query, word);
    if has("vocabulary") || has("alias") || words(query).any(|w| w == "shortcuts") || (has("custom") && has("shortcut"))
        || (has("recognition") && has("words")) || has("timeout") || (has("wake") && has("window"))
    {
        0
    } else if has("guide") {
        3
    } else if has("shortcut") || has("speaker") || has("spoken") || has("humor") || has("pocket")
        || has("tts") || has("style") || has("engine") || has("hold") || (has("windows") && has("voice"))
        || (has("text") && has("speech")) || words(query).any(|w| w.starts_with("repl") || (w.len() >= 3 && "length".starts_with(w)))
    {
        1
    } else if ["gpu", "cpu", "vulkan", "hardware", "acceleration", "recognition", "quality", "backend"].iter().any(|term| has(term))
        || has("ai") || has("installed") || has("files") || has("whisper") || has("repair") || has("model") || has("models") || has("vision") || has("uninstall") || has("runtime") || has("downloads") || has("downloaded") || has("management")
        || has("practice") || has("transcription") || has("transcribe") || has("audio") || has("record")
    {
        2
    } else {
        0
    }
}

pub(crate) fn current_title(s: &State) -> &'static str {
    if s.experience.section == Some(VOICE) {
        return match s.experience.voice_panel {
            1 => "Spoken replies",
            2 => "Local AI",
            3 => "Hands-Free guide",
            _ => "Hands-Free",
        };
    }
    TOPICS.iter().find(|topic| topic.section == s.experience.section)
        .map_or("General", |topic| topic.title)
}

pub(crate) fn find_spoken(s: &mut State, query: &str, tx: &mut Tx) -> String {
    if matches!(query, "spoken replies" | "local ai" | "microphone") {
        s.experience.search = Some(TextEdit::new(query));
        open(s, Some(VOICE), tx);
        return format!("Opened {}.", current_title(s));
    }
    let mut matches = TOPICS.iter().filter(|topic| topic_matches(topic, query));
    let Some(topic) = matches.next() else {
        s.experience.search = None;
        return "No matching setting. Try a different topic.".into();
    };
    s.experience.search = Some(TextEdit::new(query));
    if let Some(second) = matches.next() {
        s.experience.settings_menu = true;
        return format!("Several matches, including {} and {}. Say find setting with a more specific name.", topic.title, second.title);
    }
    open(s, topic.section, tx);
    if s.page==7 {"Opened Appearance.".into()} else {format!("Opened {}.", current_title(s))}
}

fn set_voice_tab(s: &mut State, panel: usize) {
    if s.experience.voice_panel == 2 && panel != 2 {
        if let Some(ai) = &mut s.ai {
            ai.cancel_recording();
            ai.discard_hud_caption();
        }
        s.clear_ai_reply();
    }
    s.experience.voice_panel = panel;
}

pub fn voice_tab(s: &mut State, panel: usize, tx: &mut Tx) {
    set_voice_tab(s, panel);
    tx.scroll_to_instant("settings-page", 0., 0.);
}

type Route = (Option<usize>, Option<usize>, &'static str, &'static str, Option<&'static str>, &'static str);
const OPTIONS: &[Route] = &[
    (Some(5), None, "recover recovery", "settings-recover-history", Some("history-management"), "Recover sessions"),
    (Some(5), None, "clear delete", "history-clear", Some("history-management"), "Clear history"),
    (Some(5), None, "export", "export-owned-data", None, "Export data"),
    (Some(5), None, "backup backups restore storage", "flow-backup", None, "Backups"),
    (Some(5), None, "backup retention keep copies", "backup-keep", None, "Backup retention"),
    (Some(5), None, "automatic backup backups schedule daily weekly", "backup-schedule", None, "Backup schedule"),
    (Some(5), None, "routines automation mini player", "flow-routines", Some("data-tools"), "Routines"),
    (Some(5), None, "diagnostics", "diagnostic-preview", Some("data-tools"), "Diagnostic preview"),
    (Some(5), None, "updates update", "flow-updates", None, "Updates"),
    (Some(4), None, "timeline link events", "flow-timeline", Some("device-history"), "Link timeline"),
    (Some(4), None, "workspace history", "flow-workspace", Some("device-history"), "Workspace history"),
    (Some(4), None, "connection doctor", "flow-connection-doctor", Some("device-history"), "Connection doctor"),
    (Some(APPEARANCE), None, "accent hex color colors", "custom-accent", None, "Accent color"),
    (Some(APPEARANCE), None, "tint", "glass-tint-slider", None, "Glass tint"),
    (Some(APPEARANCE), None, "gradient", "experience-gradient", None, "Gradient"),
    (Some(APPEARANCE), None, "score", "widget-score", None, "Score size"),
    (Some(APPEARANCE), None, "order", "experience-hud_order", None, "Widget order"),
    (Some(APPEARANCE), None, "widget widgets temperature size", "widget-temp", None, "Temperature size"),
    (Some(0), None, "pace frequency", "coach-pace-slider", None, "Update frequency"),
    (Some(0), None, "text size", "experience-type_size", None, "Caption text size"),
    (Some(APPEARANCE), None, "adaptive", "experience-adaptive", None, "HUD layout"),
    (Some(APPEARANCE), None, "ambient", "experience-ambient", None, "Ambient effects"),
    (Some(0), None, "accessibility", "flow-accessibility", None, "Accessibility"),
    (Some(VOICE), Some(2), "vision runtime", "settings-disclosure-ai-vision", Some("ai-vision"), "Vision runtime"),
    (Some(VOICE), Some(2), "practice transcription transcribe audio record", "settings-disclosure-ai-practice", Some("ai-practice"), "Voice practice"),
    (Some(VOICE), Some(2), "uninstall installed downloads downloaded management files", "ai-refresh", Some("ai-files"), "Installed files"),
    (Some(VOICE), Some(1), "shortcut hold record", "experience-key", None, "Practice shortcut"),
    (Some(VOICE), Some(1), "replies reply length detailed short normal", "experience-length", None, "Reply length"),
    (Some(VOICE), Some(1), "humor style friendly professional playful minimal", "experience-voice", None, "Reply style"),
    (Some(VOICE), Some(1), "engine speaker pocket tts", "tts-provider-pocket", None, "Pocket TTS"),
    (Some(VOICE), Some(0), "timeout window", "service-voice-window", Some("voice-advanced"), "Wake timeout"),
    (Some(VOICE), Some(0), "vocabulary words", "vocab-input", Some("voice-advanced"), "Vocabulary"),
    (Some(VOICE), Some(0), "shortcut shortcuts alias", "alias-input", Some("voice-advanced"), "Custom shortcuts"),
    (Some(VOICE), Some(0), "wake phrase required optional", "service-voice-wake-required", None, "Wake phrase"),
    (Some(VOICE), Some(0), "microphone mic input", "service-mic-enumerate", None, "Microphone"),
    (Some(API), None, "port", "api-port-value", None, "API port"),
    (None, None, "serial", "settings-device-value-Serial", Some("device-details"), "Serial number"),
    (None, None, "mac", "settings-device-value-Bluetooth MAC", Some("device-details"), "Bluetooth MAC"),
    (None, None, "hardware", "settings-device-value-Hardware rev", Some("device-details"), "Hardware revision"),
    (None, None, "protocol", "settings-device-value-Protocol API", Some("device-details"), "Protocol API"),
    (None, None, "uptime", "settings-device-value-Uptime", Some("device-details"), "Uptime"),
    (None, None, "lifetime", "settings-device-value-Lifetime dabs", Some("device-details"), "Lifetime dabs"),
    (None, None, "cycles", "settings-device-value-Heat cycles", Some("device-details"), "Heat cycles"),
    (None, None, "odometer", "settings-device-value-Odometer time", Some("device-details"), "Odometer"),
    (None, None, "windows startup", "windows-startup-toggle", None, "Windows startup"),
    (None, None, "bluetooth scan reconnect pairing picker", "settings-device-picker", None, "Bluetooth device"),
    (Some(APPEARANCE), None, "toast toasts notification style compact solid clear glass advanced simple diagnostic notification duration opacity preview placement position dynamic island", "appearance-toast-style", None, "Toast style"),
    (Some(APPEARANCE), None, "blur frost frosting glass", "glass-blur-slider", None, "Backdrop blur"),
    (Some(APPEARANCE), None, "refraction bending", "glass-refraction-slider", None, "Refraction"),
    (Some(APPEARANCE), None, "reflection reflections light", "glass-light-slider", None, "Reflections"),
    (Some(APPEARANCE), None, "window transparency opacity", "opacity-window-slider", None, "Window opacity"),
    (Some(APPEARANCE), None, "hud opacity", "opacity-hud-slider", None, "HUD opacity"),
    (Some(APPEARANCE), None, "hud tint", "hud-glass-tint-slider", None, "HUD tint"),
    (Some(APPEARANCE), None, "hud reflections", "hud-glass-reflection-slider", None, "HUD reflections"),
    (Some(APPEARANCE), None, "position coordinates move anchor placement", "hud-position-panel", None, "HUD position"),
    (Some(APPEARANCE), None, "scale zoom interface", "appearance-workspace-scale", None, "Interface scale"),
    (Some(APPEARANCE), None, "theme themes catalogue", "theme-catalogue-heading", None, "Theme catalogue"),
    (Some(APPEARANCE), None, "wallpaper background", "experience-gradient", None, "Background"),
    (Some(APPEARANCE), None, "edit layout", "settings-edit-layout", None, "Edit layout"),
    (Some(APPEARANCE), None, "floating mini player", "experience-mini", None, "Floating HUD"),
    (Some(APPEARANCE), None, "breakdown bars", "experience-bars", None, "Score breakdown"),
    (Some(APPEARANCE), None, "look looks save preset presets", "experience-preset", None, "Saved looks"),
    (Some(APPEARANCE), None, "export import themes presets", "flow-theme-studio", None, "Import or export looks"),
    (Some(APPEARANCE), None, "reset aurora", "reset-theme", None, "Reset theme and glass"),
    (Some(SOUNDS), None, "sound sounds app notification chime chimes tones effects muted mute", "sounds_enabled", None, "Sounds"),
    (Some(SOUNDS), None, "sound sounds volume", "settings-sound-volume", None, "Sound volume"),
    (Some(SOUNDS), None, "sound preview", "settings-sounds-preview", None, "Preview sound"),
    (Some(0), None, "motion reduced", "experience-a11y_motion", None, "Reduced motion"),
    (Some(0), None, "contrast high", "experience-a11y_contrast", None, "High contrast"),
    (Some(0), None, "captions", "experience-a11y_captions", None, "Captions"),
    (Some(0), None, "large hud", "experience-a11y_large", None, "Large HUD"),
    (Some(0), None, "automatic prompts coach", "experience-coach", None, "Automatic prompts"),
    (Some(0), None, "break breaks reminder reminders", "experience-breaks", None, "Break reminder"),
    (None, None, "tray minimize close closed", "settings-toggle-MinimizeToTray", None, "Minimize to tray"),
    (None, None, "celebrate unlocks achievements notifications", "settings-toggle-NotifyUnlocks", None, "Celebrate unlocks"),
    (None, None, "auto record recording sessions", "settings-toggle-AutoRecord", None, "Auto-record sessions"),
    (None, None, "live scoring overlay", "settings-toggle-LiveScoring", None, "Live scoring overlay"),
    (Some(1), None, "session card share export png svg", "flow-cloud-lab", None, "Session cards"),
    (Some(4), None, "maintenance health chamber", "flow-device-care", None, "Device care"),
];

fn matching_options(section: Option<usize>, query: &str) -> Vec<&'static Route> {
    let voice = voice_panel_for_query(query);
    let mut results = Vec::new();
    for route in OPTIONS {
        let (page, panel, terms, _, _, title) = *route;
        if section != page || panel.is_some_and(|expected| expected != voice) { continue; }
        let mut score=0;
        for word in words(query).filter(|w| w.len()>=3 && !matches!(*w,"the"|"and"|"with"|"for")) {
            score+=if words(terms).any(|term|term==word) { 3 }
                else if words(terms).any(|term|term.starts_with(word)) { 2 } else { 0 };
        }
        if title.eq_ignore_ascii_case(query) { score+=10; }
        if score>0 { results.push((score,route)); }
    }
    results.sort_by_key(|r|std::cmp::Reverse(r.0));
    results.into_iter().map(|(_,r)|r).collect()
}

pub(crate) fn show_appearance(s:&mut State,key:&str,tx:&mut Tx) {
    s.experience.search=None;
    s.experience.settings_menu=false;
    s.experience.search_pending=None;
    s.experience.appearance_tab=crate::appearance_controls::Tab::for_control(key);
    s.page(7);
    tx.instant();
    tx.scroll_center_in_instant("appearance-page",key);
}

fn submit_search(s:&mut State,tx:&mut Tx) {
    let q=s.experience.search.as_ref().map(|v|v.text.trim().to_lowercase()).unwrap_or_default();
    if q.is_empty() {return;}
    if let Some(topic)=TOPICS.iter().filter(|t|topic_matches(t,&q))
        .min_by_key(|t|matching_options(t.section,&q).is_empty()) {
        open(s,topic.section,tx);
    }
}

pub(crate) fn poll_search(s:&mut State,tx:&mut Tx,now:std::time::Instant)->bool {
    use std::time::Duration;
    let q=s.experience.search.as_ref().map(|v|v.text.trim().to_lowercase()).unwrap_or_default();
    if s.page!=6 || q.len()<3 || s.navigation.overlay!=crate::navigation_model::Overlay::None {
        s.experience.search_pending=None;
        return false;
    }
    let delay=Duration::from_millis(420);
    if let Some((last,at))=&s.experience.search_pending && last==&q {
        let elapsed=now.saturating_duration_since(*at);
        if elapsed<delay { tx.wake_after(delay-elapsed); return false; }
        let mut topics=TOPICS.iter().filter(|t|topic_matches(t,&q));
        if let Some(topic)=topics.next() && topics.next().is_none() {
            let hits=matching_options(topic.section,&q);
            if let Some(route)=hits.first() && (route.5.eq_ignore_ascii_case(&q)
                || (hits.len()==1 && words(&q).all(|w|words(route.2).any(|term|term==w)))) {
                open(s,topic.section,tx);
                return true;
            }
        }
    } else {
        s.experience.search_pending=Some((q,now));
        tx.wake_after(delay);
    }
    false
}

pub fn open(s: &mut State, section: Option<usize>, tx: &mut Tx) {
    // Retired tabs must not be resurrected by stale navigation/history requests.
    let section = if TOPICS.iter().any(|topic| topic.section == section) { section } else { None };
    if s.experience.section == Some(VOICE) && section != Some(VOICE) {
        if let Some(ai) = &mut s.ai {
            ai.cancel_recording();
            ai.discard_hud_caption();
        }
        s.clear_ai_reply();
    }
    let query = s.experience.search.as_ref()
        .map(|v| v.text.to_lowercase()).unwrap_or_default();
    if section == Some(VOICE) {
        set_voice_tab(s, voice_panel_for_query(&query));
    }
    let mut target = None;
    if let Some(route) = matching_options(section,&query).first() {
        if let Some(key) = route.4 { s.experience.settings_expanded.insert(key); }
        target=Some(route.3);
    } else if section.is_none() && includes(&query,"device") {
        target=Some("settings-device-picker");
    }
    s.experience.search_pending=None;
    if section==Some(APPEARANCE) {
        show_appearance(s,target.unwrap_or("personalization"),tx);
        return;
    }
    s.experience.section = section;
    s.experience.search = None;
    s.experience.settings_menu = false;
    if let Some(key) = target {
        tx.instant();
        tx.scroll_center_in_instant("settings-page", key);
    } else {
        tx.scroll_to_instant("settings-page", 0., 0.);
    }
}

/// Keep reading and control travel comfortable on ultrawide desktops while
/// reusing all available room at smaller sizes. General alone benefits from
/// two adjacent form groups; other topics are deliberately one reading column.
pub(crate) fn content_width(width: f32, section: Option<usize>, stacked: bool) -> f32 {
    let available = if width < 760. { width } else { width - 228. };
    let cap = if section.is_none() && !stacked && width >= 1160. { 1040. } else { 800. };
    available.max(1.).min(cap)
}

pub fn shell(p: Palette, s: &State, width: f32, body: El) -> El {
    let x = &s.experience;
    let compact = width < 760.;
    let form_width = content_width(width, x.section, p.arrangement == 1);
    let empty = TextEdit::new("");
    let search = x.search.as_ref().unwrap_or(&empty);
    let q = search.text.trim().to_lowercase();
    let current = TOPICS
        .iter()
        .find(|v| v.section == x.section)
        .unwrap_or(&TOPICS[0]);
    let mut head = row().gap(8.).center_y().w_full().min_w(0.).key("settings-search-bar");
    if compact {
        head = head.child(
            control_surface(row().role("button").focusable(true).h(34.).px(10.).gap(8.).center_y().radius(9.)
                .child(label("Sections",12.5,600.,TEXT))
                .child(el().size(22.,22.).radius(6.).center().fill(ca(p.secondary,0.14))
                    .child(crate::icon(if x.settings_menu {"\u{E13C}"} else {"\u{E136}"},14.,p.secondary,false))),
                p,x.settings_menu,true)
            .key("settings-menu")
            .label(if x.settings_menu {"Close sections menu"} else {"Open sections menu"})
            .checked(x.settings_menu)
            .on_press(|s: &mut State| {
                s.experience.settings_menu = !s.experience.settings_menu;
                s.experience.search = None;
            }),
        );
    }
    head = head.child(
        crate::text_fields::single_line(search, TextStyle::new(13., 500.))
            .key("settings-search")
            .label("Find a setting")
            .max_len(80)
            .grow(1.)
            .min_w(0.)
            .h(34.)
            .py(6.)
            .px(10.)
            .focus_ring(2., 1., ca(p.secondary, 0.8))
            .radius(9.)
            .fill(ca(0xffffff, 0.06))
            .border(1.,ca(0xffffff,0.14))
            .color(c(TEXT))
            .placeholder("Search settings", c(MUTED))
            .on_submit(submit_search)
            .on_edit_opt(|s: &mut State| {
                Some(s.experience.search.get_or_insert_with(|| TextEdit::new("")))
            }),
    );
    if !search.text.is_empty() {
        head = head.child(
            chip(p, "Clear")
                .key("settings-clear")
                .on_press(|s: &mut State| s.experience.search = None),
        );
    }
    let mut list = if compact {
        row().key("settings-sections").flex_wrap().gap(6.)
    } else {
        col()
            .gap(4.)
            .scroll(ScrollSpec::default())
            .min_h(0.)
            .grow(1.)
    };
    let mut count = 0;
    for topic in TOPICS {
        if (q.is_empty() && topic.section == Some(APPEARANCE)) || !topic_matches(topic, &q) {
            continue;
        }
        let section = topic.section;
        let on = section == x.section;
        let preserve_current = on && q.is_empty();
        let key = if q.is_empty() {
            topic.key.to_owned()
        } else {
            match section {
                Some(VOICE) => "search-section-voice".into(),
                Some(APPEARANCE) => "search-personalization".into(),
                _ => format!("search-{}", topic.key),
            }
        };
        if !compact && !topic.group.is_empty() && q.is_empty() {
            list = list.child(label(topic.group, 10.5, 650., MUTED).mt(10.).ml(10.));
        }
        let hits=matching_options(section,&q);
        let result=hits.first().map_or(topic.title,|route|route.5);
        let mut btn = row()
            .key(key)
            .role("button")
            .label(result)
            .focusable(true)
            .checked(on)
            .h(34.)
            .center_y()
            .px(10.)
            .gap(8.)
            .radius(8.);
        btn = if on || compact { selection_face(btn,p,on) } else { btn };
        if !compact {
            // A checked row has a geometric selection marker, not just color.
            btn = btn.w_full().child(el().w(3.).h(17.).radius(1.5)
                .fill(ca(p.primary, if on { 0.95 } else { 0. })));
        }
        list = list.child(
            interactive_feedback(
                btn.child(label(
                    result,
                    12.5,
                    if on { 650. } else { 500. },
                    TEXT,
                )),
                p.primary,
                true,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if preserve_current && s.experience.section == section {
                    // Closing the compact section picker or re-clicking the
                    // selected section is not navigation. Keep its active
                    // sub-tab/scroll/AI practice context intact.
                    s.experience.settings_menu = false;
                } else {
                    open(s, section, tx);
                }
            }),
        );
        count += 1;
    }
    if count == 0 {
        list = list.child(label("No matching settings", 12., 500., MUTED).wrap());
    }
    let page = col()
        .key("settings-page")
        .grow(1.)
        .min_h(0.)
        .min_w(0.)
        .gap(10.)
        .scroll(ScrollSpec::default())
        .py(4.).items_start()
        .child(
            col()
                .w_full().max_w(form_width)
                .key(format!(
                    "settings-content-{:?}-{}",
                    x.section, x.voice_panel
                ))
                .gap(12.)
                .child(col().key("settings-section-heading").w_full().min_w(0.).gap(4.).px(8.).pt(4.).pb(6.)
                    .child(label(current.title, 22., 650., TEXT).wrap().min_w(0.)))
                .child(body)
                .mount_whole()
                .transition(rune::Transition::none()),
        );
    if compact {
        let mut header = crate::glass_surface_candidate::chrome(p).key("settings-navigation-chrome").w_full().padding(10.).gap(8.).child(head);
        if x.settings_menu || !q.is_empty() {
            header = header.child(list.w_full().max_h(150.).scroll(ScrollSpec::default()));
        }
        col()
            .grow(1.)
            .min_h(0.)
            .w_full()
            .gap(8.)
            .child(header)
            .child(page.w_full())
    } else {
        let mut nav = crate::glass_surface_candidate::chrome(p)
            .key("settings-navigation-chrome")
            .w(216.)
            .padding(12.)
            .gap(8.)
            .h_full()
            .child(head)
            .child(list.w_full());
        nav = nav.child(
            label(
                if x.key.starts_with("device:") {
                    "Device preferences"
                } else {
                    "Default preferences"
                },
                11.,
                500.,
                DIM,
            )
            .ml(6.),
        );
        row()
            .grow(1.)
            .w_full()
            .min_h(0.)
            .gap(12.)
            .child(nav)
            .child(page.w((width - 228.).max(1.)))
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn sounds_section_search_opens_muted_without_writes() {
        for size in [(720.,520.),(1280.,800.)] {
            let mut state=State::default();
            state.page(6);
            let before=state.experience.prefs.clone();
            let mut rt=Runtime::new(state,crate::view,size,Env::new(true,1.));
            rt.frame(0.);
            rt.click("settings-search");
            rt.ime(rune::Ime::Commit("Sounds".into()));
            rt.frame(0.05);
            let now=std::time::Instant::now();
            rt.update(|s,tx|{poll_search(s,tx,now);});
            rt.frame(0.1);
            rt.update(|s,tx|{poll_search(s,tx,now+std::time::Duration::from_millis(500));});
            rt.frame(0.7);
            assert_eq!(rt.state.experience.section,Some(SOUNDS));
            assert!(rt.find("sounds_enabled-toggle").is_some());
            assert_eq!(rt.state.experience.prefs,before);
            assert!(!rt.state.experience.sound_prefs().enabled);
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }

    #[test]
    fn preference_rows_select_a_specific_value_and_keep_it_selected() {
        for size in [(720., 520.), (1280., 800.)] {
            let mut state = State::default();
            state.page(6);
            state.experience.section = Some(0);
            let mut rt = Runtime::new(state, crate::view, size, Env::new(true, 1.));
            rt.frame(0.);
            for (index, expected) in [(3, 3), (3, 3), (0, 0)] {
                let key = format!("experience-breaks-{index}");
                let option = rt.elements().into_iter().find(|e| e.key.as_ref() == Some(&key)).expect("direct reminder choice");
                assert!(option.visible[2] + 1. >= option.rect[2] && option.visible[3] + 1. >= option.rect[3]);
                rt.click(&key);
                rt.frame(0.2);
                assert_eq!(rt.state.experience.setting("breaks"), expected);
            }
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
    }

    #[test]
    fn preference_rows_search_reveals_the_right_controls_without_writes() {
        for (query, key, result) in [
            ("recover", "search-tools-5", "settings-recover-history"),
            ("reco", "search-tools-5", "settings-recover-history"),
            ("timeline", "search-tools-4", "flow-timeline"),
            ("accent", "search-personalization", "custom-accent"),
            ("tint", "search-personalization", "glass-tint-slider"),
            ("score", "search-personalization", "widget-score"),
            ("replies", "search-section-voice", "experience-length-2"),
            ("length", "search-section-voice", "experience-length-2"),
            ("practice shortcut", "search-section-voice", "experience-key-0"),
            ("custom shortcut", "search-section-voice", "alias-input"),
            ("wake window", "search-section-voice", "service-voice-window"),
            ("port", "search-nav-api", "api-port-value"),
        ] {
            let mut state = State::default();
            state.page(6);
            let before = state.experience.prefs.clone();
            let mut rt = Runtime::new(state, crate::view, (720., 520.), Env::new(true, 1.));
            rt.frame(0.);
            rt.click("settings-search");
            rt.ime(rune::Ime::Commit(query.into()));
            rt.frame(0.1);
            rt.click(key);
            rt.frame(0.4);
            let el = rt.elements().into_iter().find(|e| !e.exiting && e.key.as_deref() == Some(result)).expect(result);
            assert!(el.visible[3] >= el.rect[3] - 1., "{query}: {:?} / {:?}", el.visible, el.rect);
            assert_eq!(rt.state.experience.prefs, before);
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
    }

    #[test]
    fn glass_navigation_has_separate_content_heading_and_preserves_state() {
        for size in [(720., 650.), (1440., 900.), (3440., 1440.)] {
            let mut state=State::default();
            state.page(6);
            let mut rt=Runtime::new(state,crate::view,size,Env::new(true,1.));
            rt.frame(0.);
            let rect=|rt:&Runtime<State>, key:&str| rt.elements().into_iter()
                .find(|e|!e.exiting && e.key.as_deref()==Some(key)).expect(key).rect;
            let nav=rect(&rt,"settings-navigation-chrome");
            let heading=rect(&rt,"settings-section-heading");
            assert!(heading[2]<=1041.,"General form width {} at {size:?}",heading[2]);
            if size.0==720. { assert!(heading[1]+1.>=nav[1]+nav[3]); }
            else { assert!(heading[0]+1.>=nav[0]+nav[2]); }
            let before=rt.state.experience.prefs.clone();
            let snapshot=rt.state.bridge.snapshot();
            if size.0==720. {
                rt.click("settings-menu");rt.frame(0.1);
            }
            rt.click("nav-voice");rt.frame(0.25);
            assert_eq!(rt.state.experience.section,Some(VOICE));
            assert!(rect(&rt,"settings-section-heading")[2]<=801.,"Voice form exceeds readable width at {size:?}");
            assert!(rt.find("voice-tab-input").is_some());
            assert!(rt.find("voice-tab-replies").is_some());
            assert!(rt.find("settings-disclosure-voice-advanced").is_some());
            assert_eq!(rt.state.bridge.snapshot(),snapshot);
            assert_eq!(rt.state.experience.prefs,before);
            assert_eq!(rt.state.bridge.pending_count(),0);
            assert!(!rt.state.bridge.service_pending());
        }
    }

    #[test]
    fn settings_search_matches_labels_without_substring_false_positives() {
        let sections = |q: &str| TOPICS.iter()
            .filter(|topic| topic_matches(topic, q))
            .map(|topic| topic.section)
            .collect::<Vec<_>>();
        assert_eq!(sections("ai"), vec![Some(VOICE)]);
        assert_eq!(sections("open with windows"), vec![None]);
        assert_eq!(sections("clear session history"), vec![Some(5)]);
        assert_eq!(sections("wake microphone"), vec![Some(VOICE)]);
        assert_eq!(sections("auto-record"), vec![None]);
        assert_eq!(sections("host latency"), vec![Some(DIAGNOSTICS)]);
        assert!(sections("unrecognized-settings-token").is_empty());
        assert_eq!(sections("session cards"), vec![Some(1)]);
        assert_eq!(sections("share cards"), vec![Some(1)]);
        assert!(sections("journal").is_empty());
        assert!(sections("profile recipes").is_empty());
        assert!(sections("progress").is_empty());
        assert!(TOPICS.iter().all(|topic| !matches!(topic.section, Some(2 | 3))));
        assert!(OPTIONS.iter().all(|route| !matches!(route.0, Some(2 | 3))));
        assert!(sections("session notes").is_empty());
        assert_eq!(voice_panel_for_query("practice shortcut"), 1);
        assert_eq!(voice_panel_for_query("windows voice"), 1);
        assert_eq!(voice_panel_for_query("spoken replies"), 1);
        assert_eq!(voice_panel_for_query("local ai model"), 2);
        assert_eq!(voice_panel_for_query("wake microphone"), 0);
        assert_eq!(voice_panel_for_query("recognition words"), 0);
        assert_eq!(voice_panel_for_query("length"), 1);
        assert_eq!(voice_panel_for_query("len"), 1);
        assert_eq!(voice_panel_for_query("guide"), 3);
        assert_eq!(voice_panel_for_query("uninstall models"), 2);
    }

    #[test]
    fn search_opens_the_relevant_disclosure_without_changing_preferences() {
        for (query, panel, disclosure) in [
            ("recognition words", 0, "voice-advanced"),
            ("vocabulary", 0, "voice-advanced"),
            ("custom shortcuts", 0, "voice-advanced"),
            ("wake window", 0, "voice-advanced"),
            ("vision runtime", 2, "ai-vision"),
            ("practice transcription", 2, "ai-practice"),
            ("uninstall models", 2, "ai-files"),
        ] {
            let mut state = State::default();
            state.page(6);
            state.experience.search = Some(TextEdit::new(query));
            let mut rt = Runtime::new(state, crate::view, (1440., 900.), Env::new(true, 1.));
            let before = rt.state.bridge.snapshot();
            let prefs = rt.state.experience.prefs.clone();
            rt.frame(0.);
            rt.click("search-section-voice");
            rt.frame(0.);
            assert_eq!(rt.state.experience.section, Some(VOICE), "{query}");
            assert_eq!(rt.state.experience.voice_panel, panel, "{query}");
            assert!(rt.state.experience.settings_expanded.contains(disclosure), "{query}");
            assert_eq!(*rt.state.bridge.snapshot(), *before, "{query}");
            assert_eq!(rt.state.experience.prefs, prefs, "{query}");
            assert!(!rt.state.bridge.service_pending(), "{query}");
        }
    }

    #[test]
    fn hardware_search_opens_local_ai_without_starting_services() {
        for query in ["GPU", "cpu", "Vulkan", "speech acceleration", "voice hardware", "whisper gpu"] {
            let mut state = State::default();
            state.page(6);
            state.experience.search = Some(TextEdit::new(query));
            let mut rt = Runtime::new(state, crate::view, (720., 520.), Env::new(true, 1.));
            rt.frame(0.);
            assert!(rt.find("search-section-voice").is_some(), "{query}");
            rt.click("search-section-voice");
            rt.frame(0.);
            assert_eq!(rt.state.experience.section, Some(VOICE), "{query}");
            assert_eq!(rt.state.experience.voice_panel, 2, "{query}");
            assert_eq!(rt.state.bridge.pending_count(), 0);
            assert!(rt.state.ai.is_none());
        }
    }

    #[test]
    fn diagnostics_search_opens_read_only_preview_panel() {
        let mut state = State::default();
        state.page(6);
        state.experience.search = Some(TextEdit::new("host latency"));
        let mut rt = rune::Runtime::new(state, crate::view, (1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.);
        rt.click("search-nav-diagnostics");
        rt.frame(0.);
        assert_eq!(rt.state.experience.section, Some(DIAGNOSTICS));
        assert!(rt.find("connect-diagnostics").is_some());
        assert!(rt.find("diagnostic-health").is_some());
        let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" | ");
        assert!(text.contains("Device-free mode"), "{text}");
        assert!(text.contains("Connect a device in the live app"), "{text}");
        assert!(!text.contains("Command response time") && !text.contains("Temperature request time"));
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(!rt.state.bridge.snapshot().scan.scanning);
    }

    #[test]
    fn selected_voice_section_keeps_subtab_but_search_opens_matching_tab() {
        let mut state = State::default();
        state.page(6);
        let mut rt = Runtime::new(state, crate::view, (1440., 900.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("nav-voice");
        rt.frame(0.);
        rt.click("voice-tab-replies");
        rt.frame(0.);
        assert!(rt.find("voice-replies").is_some());
        rt.click("nav-voice");
        rt.frame(0.);
        assert!(rt.find("voice-replies").is_some());
        rt.update(|state, _| state.experience.search = Some(TextEdit::new("wake microphone")));
        rt.frame(0.);
        rt.click("search-section-voice");
        rt.frame(0.);
        assert!(rt.find("service-mic-enumerate").is_some());
        // Rune may reacquire an empty TextEdit after the search is cleared.
        // What matters is that no query still filters the section list.
        assert!(rt.state.experience.search.as_ref().is_none_or(|edit| edit.text.is_empty()));
        assert!(rt.find("search-section-voice").is_none());
        assert!(rt.find("nav-voice").is_some());
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(!rt.state.bridge.service_pending());
    }
}
