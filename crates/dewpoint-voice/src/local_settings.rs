use serde::{Deserialize, Serialize};

/// A deliberately closed catalog of reversible local presentation settings.
/// It contains no device, service, privacy, authority or OS operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingId {
    Coach,
    CoachStyle,
    CoachPace,
    Captions,
    HighContrast,
    ReducedMotion,
    LargeHud,
    Ambient,
    TextSize,
    Gradient,
    GlassDepth,
    ReplyStyle,
    ReplyLength,
    AdaptiveHud,
    HudTempSize,
    HudScoreSize,
    HudOrder,
    HudScoreVisible,
    HudBreakdownVisible,
    UsageSummary,
    BreakReminder,
    Atmosphere,
    WorkspaceScale,
    Spacing,
    ToastStyle,
    BackdropBlur,
    GlassTint,
    GlassReflections,
    HudGlassStyle,
    HudTint,
    HudReflection,
    WindowOpacity,
    HudOpacity,
    AutoRecord,
    NotifyUnlocks,
    LiveScoring,
    MinimizeToTray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    Toggle,
    Choice(&'static [&'static str]),
    Percent { min: u16, max: u16, step: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingValue {
    Bool(bool),
    Choice(u8),
    Percent(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingRequest {
    Read(SettingId),
    Set { id: SettingId, value: SettingValue },
    /// Signed percentage points, not a multiplicative percentage.
    Adjust { id: SettingId, delta: i16 },
}

impl SettingId {
    pub const ALL: &'static [Self] = &[
        Self::Coach, Self::CoachStyle, Self::CoachPace, Self::Captions, Self::HighContrast,
        Self::ReducedMotion, Self::LargeHud, Self::Ambient, Self::TextSize, Self::Gradient,
        Self::GlassDepth, Self::ReplyStyle, Self::ReplyLength, Self::AdaptiveHud,
        Self::HudTempSize, Self::HudScoreSize, Self::HudOrder, Self::HudScoreVisible,
        Self::HudBreakdownVisible, Self::UsageSummary, Self::BreakReminder, Self::Atmosphere,
        Self::WorkspaceScale, Self::Spacing, Self::ToastStyle,
        Self::BackdropBlur, Self::GlassTint, Self::GlassReflections, Self::HudGlassStyle,
        Self::HudTint, Self::HudReflection, Self::WindowOpacity, Self::HudOpacity,
        Self::AutoRecord, Self::NotifyUnlocks, Self::LiveScoring, Self::MinimizeToTray,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Coach => "Voice coach",
            Self::CoachStyle => "Coach style",
            Self::CoachPace => "Coach status update frequency",
            Self::Captions => "Captions",
            Self::HighContrast => "High contrast",
            Self::ReducedMotion => "Reduced motion",
            Self::LargeHud => "Large HUD",
            Self::Ambient => "Ambient particles",
            Self::TextSize => "Text size",
            Self::Gradient => "Glass gradient",
            Self::GlassDepth => "Glass depth",
            Self::ReplyStyle => "Spoken reply style",
            Self::ReplyLength => "Reply length",
            Self::AdaptiveHud => "Adaptive HUD",
            Self::HudTempSize => "HUD temperature widget size",
            Self::HudScoreSize => "HUD score widget size",
            Self::HudOrder => "HUD widget order",
            Self::HudScoreVisible => "HUD score visibility",
            Self::HudBreakdownVisible => "HUD breakdown visibility",
            Self::UsageSummary => "Usage summary",
            Self::BreakReminder => "Break reminder",
            Self::Atmosphere => "Atmosphere intensity",
            Self::WorkspaceScale => "Workspace scale",
            Self::Spacing => "Workspace spacing",
            Self::ToastStyle => "Toast style",
            Self::BackdropBlur => "Backdrop blur",
            Self::GlassTint => "Glass tint",
            Self::GlassReflections => "Glass reflections",
            Self::HudGlassStyle => "HUD glass style",
            Self::HudTint => "HUD tint",
            Self::HudReflection => "HUD reflection",
            Self::WindowOpacity => "Window opacity",
            Self::HudOpacity => "HUD opacity",
            Self::AutoRecord => "Auto-record sessions",
            Self::NotifyUnlocks => "Celebrate unlocks",
            Self::LiveScoring => "Live scoring overlay",
            Self::MinimizeToTray => "Minimize to tray when closed",
        }
    }

    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Coach => &["voice coach", "coach", "automatic prompts", "automatic status prompts"],
            Self::CoachStyle => &["coach style", "coach tone"],
            Self::CoachPace => &["coach status update frequency", "status update frequency", "coach frequency", "coach pace", "coach status frequency", "coach alert frequency"],
            Self::Captions => &["captions", "voice captions", "voice subtitles", "subtitles"],
            Self::HighContrast => &["high contrast", "high contrast mode"],
            Self::ReducedMotion => &["reduced motion", "reduce motion", "reduced motion mode"],
            Self::LargeHud => &["large hud", "large hud mode"],
            Self::Ambient => &["ambient particles", "particles", "ambient", "ambient effects"],
            Self::TextSize => &["text size", "typography", "font size", "text", "font"],
            Self::Gradient => &["glass gradient", "gradient", "live glass gradient"],
            Self::GlassDepth => &["glass depth", "glass density", "glass softness"],
            Self::ReplyStyle => &["spoken reply style", "reply style", "spoken replies", "voice reply style"],
            Self::ReplyLength => &["reply length", "voice reply length", "answer length"],
            Self::AdaptiveHud => &["adaptive hud", "adaptive hud mode", "hud style"],
            Self::HudTempSize => &["hud temperature widget size", "hud temperature size", "temperature widget size"],
            Self::HudScoreSize => &["hud score widget size", "hud score size", "score widget size"],
            Self::HudOrder => &["hud widget order", "hud order", "widget order"],
            Self::HudScoreVisible => &["hud score visibility", "hud score", "hud score widget", "hud score widgets"],
            Self::HudBreakdownVisible => &["hud breakdown visibility", "hud breakdown", "hud score breakdown"],
            Self::UsageSummary => &["usage summary", "usage summaries"],
            Self::BreakReminder => &["break reminder", "break reminders"],
            Self::Atmosphere => &["atmosphere intensity", "atmosphere", "wallpaper intensity"],
            Self::WorkspaceScale => &["workspace scale", "ui scale", "zoom", "app scale", "interface scale", "workspace zoom"],
            Self::Spacing => &["workspace spacing", "spacing", "layout spacing"],
            Self::ToastStyle => &["toast style", "notification style", "action notification style"],
            Self::BackdropBlur => &["backdrop blur", "glass backdrop blur", "background glass blur"],
            Self::GlassTint => &["glass tint", "window glass tint", "glass tint style"],
            Self::GlassReflections => &["glass reflections", "glass reflection", "window glass reflections", "reflection style"],
            Self::HudGlassStyle => &["hud glass style", "hud glass", "floating hud glass", "hud material"],
            Self::HudTint => &["hud tint", "hud glass tint", "floating hud tint"],
            Self::HudReflection => &["hud reflection", "hud reflections", "hud glass reflection", "hud glass reflections"],
            Self::WindowOpacity => &["window opacity", "main window opacity", "app opacity", "main glass opacity"],
            Self::HudOpacity => &["hud opacity", "floating hud opacity", "hud glass opacity"],
            Self::AutoRecord => &["auto-record sessions", "auto record sessions", "automatic session recording", "auto record", "auto-record"],
            Self::NotifyUnlocks => &["celebrate unlocks", "unlock notifications", "achievement notifications", "achievement celebrations"],
            Self::LiveScoring => &["live scoring overlay", "live scoring", "live score overlay"],
            Self::MinimizeToTray => &["minimize to tray when closed", "minimize to tray", "tray on close", "close to tray"],
        }
    }

    pub fn kind(self) -> SettingKind {
        match self {
            Self::CoachStyle => SettingKind::Choice(&["Calm", "Playful"]),
            Self::TextSize => SettingKind::Choice(&["Standard", "Compact", "Large"]),
            Self::Gradient => SettingKind::Choice(&["Theme", "Dusk", "Glacier", "Citrus"]),
            Self::GlassDepth => SettingKind::Choice(&["Theme", "Clear", "Soft", "Deep"]),
            Self::ReplyStyle => SettingKind::Choice(&["Off", "Minimal", "Friendly", "Professional", "Playful"]),
            Self::ReplyLength => SettingKind::Choice(&["Normal", "Short", "Detailed"]),
            Self::HudTempSize | Self::HudScoreSize => SettingKind::Choice(&["Medium", "Small", "Large"]),
            Self::HudOrder => SettingKind::Choice(&["Temp first", "Score first"]),
            Self::BreakReminder => SettingKind::Choice(&["Off", "15 min", "30 min", "60 min"]),
            Self::CoachPace => SettingKind::Percent { min: 0, max: 100, step: 10 },
            Self::Atmosphere => SettingKind::Percent { min: 0, max: 200, step: 10 },
            Self::WorkspaceScale => SettingKind::Percent { min: 25, max: 250, step: 5 },
            Self::Spacing => SettingKind::Choice(&["Classic", "Close", "Balanced"]),
            Self::ToastStyle => SettingKind::Choice(&["Compact", "Clear glass", "Solid"]),
            Self::BackdropBlur => SettingKind::Choice(&["Off", "12 px", "26 px"]),
            Self::GlassTint => SettingKind::Choice(&["Clear", "Smoked", "Dark"]),
            Self::GlassReflections => SettingKind::Choice(&["Matte", "Satin", "Gloss"]),
            Self::HudGlassStyle => SettingKind::Choice(&["Clear liquid", "Mica-like", "Acrylic-like"]),
            Self::HudTint | Self::HudReflection => SettingKind::Percent { min: 0, max: 100, step: 5 },
            Self::WindowOpacity | Self::HudOpacity => SettingKind::Percent { min: 35, max: 100, step: 5 },
            _ => SettingKind::Toggle,
        }
    }

    fn general(self) -> bool {
        matches!(self, Self::AutoRecord | Self::NotifyUnlocks | Self::LiveScoring | Self::MinimizeToTray)
    }

    /// Validate again at dispatch, including deserialized or synthetic requests.
    pub fn accepts(self, value: SettingValue) -> bool {
        match (self.kind(), value) {
            (SettingKind::Toggle, SettingValue::Bool(_)) => true,
            (SettingKind::Choice(options), SettingValue::Choice(n)) => usize::from(n) < options.len(),
            (SettingKind::Percent { min, max, .. }, SettingValue::Percent(n)) => (min..=max).contains(&n),
            _ => false,
        }
    }
}

fn setting(input: &str) -> Option<SettingId> {
    let input = input.trim();
    let input = input.strip_prefix("the ").or_else(|| input.strip_prefix("my ")).unwrap_or(input);
    let mut matching = SettingId::ALL.iter().copied().filter(|id| id.aliases().contains(&input));
    let id = matching.next()?;
    matching.next().is_none().then_some(id)
}

fn number(input: &str) -> Option<u16> {
    if !input.is_empty() && input.bytes().all(|c| c.is_ascii_digit()) {
        return input.parse().ok();
    }
    let normalized = input.replace('-', " ");
    if input.starts_with('-') || input.ends_with('-') || input.contains("--") { return None; }
    let input = normalized.as_str();
    const TEENS: [&str; 20] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
        "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
    const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    let under_hundred = |s: &str| -> Option<u16> {
        if let Some(i) = TEENS.iter().position(|v| *v == s) { return Some(i as u16); }
        let (tens, ones) = s.split_once(' ').map_or((s, ""), |v| v);
        let tens = TENS.iter().position(|v| *v == tens).filter(|v| *v >= 2)?;
        let ones = if ones.is_empty() { 0 } else { TEENS.iter().position(|v| *v == ones).filter(|v| (1..=9).contains(v))? };
        Some((tens * 10 + ones) as u16)
    };
    if let Some((hundreds, rest)) = input.split_once(" hundred") {
        let hundreds = match hundreds { "one" | "a" => 100, "two" => 200, _ => return None };
        let rest = rest.trim();
        let rest = rest.strip_prefix("and ").unwrap_or(rest);
        return if rest.is_empty() { Some(hundreds) } else { Some(hundreds + under_hundred(rest)?) };
    }
    under_hundred(input)
}

fn percent(input: &str) -> Option<u16> {
    let input = input.trim();
    let digits = input.strip_suffix(" percent").or_else(|| input.strip_suffix(" percentage points"))
        .or_else(|| input.strip_suffix('%')).unwrap_or(input).trim();
    number(digits)
}

fn value(id: SettingId, input: &str) -> Option<SettingValue> {
    let input = input.trim();
    let parsed = match id.kind() {
        SettingKind::Toggle => SettingValue::Bool(match input {
            "on" | "enabled" if id.general() => true,
            "off" | "disabled" if id.general() => false,
            _ if id.general() => return None,
            "on" | "enabled" | "visible" | "yes" | "true" => true,
            "off" | "disabled" | "hidden" | "no" | "false" => false,
            "adaptive" if id == SettingId::AdaptiveHud => true,
            "standard" if id == SettingId::AdaptiveHud => false,
            _ => return None,
        }),
        SettingKind::Choice(options) => {
            let index = options.iter().position(|option| option.eq_ignore_ascii_case(input))
                .or_else(|| match (id, input) {
                    (SettingId::TextSize, "small" | "smaller") => Some(1),
                    (SettingId::TextSize, "bigger" | "larger" | "big") => Some(2),
                    (SettingId::TextSize, "normal") => Some(0),
                    (SettingId::Spacing, "compact" | "tight" | "closer") => Some(1),
                    (SettingId::Spacing, "spacious" | "wide" | "roomy") => Some(0),
                    (SettingId::ToastStyle, "glass" | "clear") => Some(1),
                    (SettingId::GlassTint, "smoke" | "smoky") => Some(1),
                    (SettingId::GlassReflections, "glossy") => Some(2),
                    (SettingId::HudGlassStyle, "clear" | "liquid" | "liquid glass" | "clear liquid glass") => Some(0),
                    (SettingId::HudGlassStyle, "mica" | "mica like") => Some(1),
                    (SettingId::HudGlassStyle, "acrylic" | "acrylic like") => Some(2),
                    (SettingId::BackdropBlur, "none" | "no blur") => Some(0),
                    (SettingId::BackdropBlur, raw) => {
                        let pixels = raw.strip_suffix(" pixels").or_else(|| raw.strip_suffix(" pixel"))
                            .or_else(|| raw.strip_suffix(" px")).or_else(|| raw.strip_suffix("px")).unwrap_or(raw);
                        match number(pixels) { Some(0) => Some(0), Some(12) => Some(1), Some(26) => Some(2), _ => None }
                    }
                    (SettingId::HudOrder, "temperature first") => Some(0),
                    (SettingId::BreakReminder, raw) => {
                        let minutes = raw.strip_suffix(" minutes").or_else(|| raw.strip_suffix(" minute"))
                            .or_else(|| raw.strip_suffix(" mins")).or_else(|| raw.strip_suffix(" min")).unwrap_or(raw);
                        match number(minutes) { Some(15) => Some(1), Some(30) => Some(2), Some(60) => Some(3), _ => None }
                    }
                    _ => None,
                })?;
            SettingValue::Choice(u8::try_from(index).ok()?)
        }
        SettingKind::Percent { .. } => SettingValue::Percent(percent(input)?),
    };
    id.accepts(parsed).then_some(parsed)
}

fn set(id: SettingId, value: SettingValue) -> Option<SettingRequest> {
    id.accepts(value).then_some(SettingRequest::Set { id, value })
}

fn set_text(id: SettingId, input: &str) -> Option<SettingRequest> {
    set(id, value(id, input)?)
}

fn toggle(id: SettingId, on: bool) -> Option<SettingRequest> {
    match id {
        SettingId::BreakReminder if !on => set(id, SettingValue::Choice(0)),
        SettingId::ReplyStyle if !on => set(id, SettingValue::Choice(0)),
        SettingId::BackdropBlur if !on => set(id, SettingValue::Choice(0)),
        _ => set(id, SettingValue::Bool(on)),
    }
}

fn adjustment(id: SettingId, positive: bool, amount: Option<&str>) -> Option<SettingRequest> {
    let SettingKind::Percent { min, max, step } = id.kind() else { return None; };
    let amount = match amount { Some(amount) => percent(amount)?, None => step };
    if amount == 0 || amount > max - min { return None; }
    let delta = i16::try_from(amount).ok()?;
    Some(SettingRequest::Adjust { id, delta: if positive { delta } else { -delta } })
}

/// Parse one complete, already addressed local setting request. Do not treat
/// arbitrary recognized speech as UI automation. Exact catalog names and
/// complete value phrases prevent cross-setting or incidental matches.
pub fn parse_local_setting(phrase: &str) -> Option<SettingRequest> {
    if phrase.len() > 120 || !phrase.is_ascii() { return None; }
    let normalized = phrase.to_ascii_lowercase();
    let normalized = normalized.trim().trim_end_matches(['.', '?', '!']).trim();
    let normalized = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = normalized.as_str();
    for prefix in ["please ", "could you ", "can you ", "would you "] {
        if let Some(rest) = text.strip_prefix(prefix) { text = rest; break; }
    }
    if let Some(rest) = text.strip_suffix(" please") { text = rest; }
    if text.split_whitespace().any(|w| matches!(w, "not" | "don't" | "dont" | "never" | "then" | "or" | "except")) {
        return None;
    }

    // Read forms cannot contain a value or imperative, only a complete ID.
    for prefix in ["what is ", "what's ", "what s ", "what are ", "read ", "tell me ", "check ", "is ", "are "] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let rest = rest.strip_prefix("my ").unwrap_or(rest);
            let rest = rest.strip_suffix(" set to").or_else(|| rest.strip_suffix(" on"))
                .or_else(|| rest.strip_suffix(" enabled")).or_else(|| rest.strip_suffix(" status")).or_else(|| rest.strip_suffix(" setting")).unwrap_or(rest);
            return Some(SettingRequest::Read(setting(rest)?));
        }
    }
    for (prefix, on) in [("turn on ", true), ("turn off ", false), ("enable ", true), ("disable ", false),
        ("show ", true), ("hide ", false)] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let id = setting(rest)?;
            if id.general() && matches!(prefix, "show " | "hide ") { return None; }
            return toggle(id, on);
        }
    }
    if let Some(rest) = text.strip_prefix("turn ") {
        for (suffix, on) in [(" on", true), (" off", false)] {
            if let Some(id) = rest.strip_suffix(suffix).and_then(setting) { return toggle(id, on); }
        }
    }
    // A few natural, explicitly presentation-only aliases.
    // Explicitly glass-local phrases only. A generic 'make HUD clearer'
    // can mean text size, tint, opacity or contrast and is not a command.
    if matches!(text, "make the hud glass clearer" | "make hud glass clearer" | "make the hud tint clearer" | "make hud tint clearer") {
        return adjustment(SettingId::HudTint, false, None);
    }
    if matches!(text, "make the hud glass darker" | "make hud glass darker" | "make the hud tint darker" | "make hud tint darker") {
        return adjustment(SettingId::HudTint, true, None);
    }
    if let Some(zoom) = text.strip_prefix("zoom to ") {
        return set_text(SettingId::WorkspaceScale, zoom);
    }
    if text == "zoom in" || text == "enlarge interface" {
        return adjustment(SettingId::WorkspaceScale, true, None);
    }
    if text == "zoom out" || text == "shrink interface" {
        return adjustment(SettingId::WorkspaceScale, false, None);
    }
    if text == "reset zoom" || text == "reset workspace scale" {
        return set(SettingId::WorkspaceScale, SettingValue::Percent(100));
    }
    if text == "more coach alerts" || text == "more status updates" {
        return adjustment(SettingId::CoachPace, true, None);
    }
    if text == "fewer coach alerts" || text == "fewer status updates" {
        return adjustment(SettingId::CoachPace, false, None);
    }
    for (prefix, positive) in [("increase ", true), ("raise ", true), ("more ", true), ("decrease ", false),
        ("lower ", false), ("reduce ", false), ("less ", false), ("fewer ", false)] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let (name, amount) = rest.split_once(" by ").map_or((rest, None), |(n, a)| (n, Some(a)));
            return adjustment(setting(name)?, positive, amount);
        }
    }
    for prefix in ["set ", "change ", "switch ", "make "] {
        if let Some(rest) = text.strip_prefix(prefix) {
            if let Some((name, input)) = rest.rsplit_once(" to ") {
                return set_text(setting(name)?, input);
            }
            // "Make text size compact" etc. Split only at an exact catalog
            // alias, never choose a partial or substring match.
            let mut request = None;
            for id in SettingId::ALL.iter().copied() {
                for alias in id.aliases() {
                    let rest = rest.strip_prefix("the ").or_else(|| rest.strip_prefix("my ")).unwrap_or(rest);
                    let Some(input) = rest.strip_prefix(alias).and_then(|r| r.strip_prefix(' ')) else { continue; };
                    if let Some(candidate) = set_text(id, input) {
                        if request.is_some_and(|previous| previous != candidate) { return None; }
                        request = Some(candidate);
                    }
                }
            }
            return request;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use SettingId::*;

    #[test]
    fn natural_local_set_and_read_forms_are_typed() {
        let cases = [
            ("Please turn the captions off.", SettingRequest::Set { id: Captions, value: SettingValue::Bool(false) }),
            ("could you change the glass gradient to Glacier", SettingRequest::Set { id: Gradient, value: SettingValue::Choice(2) }),
            ("switch my HUD widget order to score first", SettingRequest::Set { id:HudOrder, value:SettingValue::Choice(1) }),
            ("are my HUD score widgets enabled", SettingRequest::Read(HudScoreVisible)),
            ("tell me the minimize to tray setting", SettingRequest::Read(MinimizeToTray)),
            ("set minimize to tray to enabled", SettingRequest::Set { id:MinimizeToTray, value:SettingValue::Bool(true) }),
            ("make text compact please", SettingRequest::Set { id: TextSize, value: SettingValue::Choice(1) }),
            ("set hud widget order to temperature first", SettingRequest::Set { id: HudOrder, value: SettingValue::Choice(0) }),
            ("set break reminder to thirty minutes", SettingRequest::Set { id: BreakReminder, value: SettingValue::Choice(2) }),
            ("set atmosphere intensity to one hundred and fifty percent", SettingRequest::Set { id: Atmosphere, value: SettingValue::Percent(150) }),
            ("set coach pace to 5%", SettingRequest::Set { id: CoachPace, value: SettingValue::Percent(5) }),
            ("what is my coach pace set to?", SettingRequest::Read(CoachPace)),
            ("are captions enabled", SettingRequest::Read(Captions)),
            ("hide hud score breakdown", SettingRequest::Set { id: HudBreakdownVisible, value: SettingValue::Bool(false) }),
            ("set HUD style to adaptive", SettingRequest::Set { id: AdaptiveHud, value: SettingValue::Bool(true) }),
            ("set coach style to playful", SettingRequest::Set { id: CoachStyle, value: SettingValue::Choice(1) }),
            ("disable spoken replies", SettingRequest::Set { id: ReplyStyle, value: SettingValue::Choice(0) }),
        ];
        for (phrase, expected) in cases { assert_eq!(parse_local_setting(phrase), Some(expected), "{phrase}"); }
    }

    #[test]
    fn percentages_are_bounded_and_relative_units_are_explicit() {
        for (phrase, id, delta) in [("raise atmosphere by twenty percentage points", Atmosphere, 20),
            ("lower coach pace by ten percent", CoachPace, -10), ("increase atmosphere", Atmosphere, 10), ("raise atmosphere by twenty-five", Atmosphere, 25),
            ("fewer coach alerts", CoachPace, -10)] {
            assert_eq!(parse_local_setting(phrase), Some(SettingRequest::Adjust { id, delta }), "{phrase}");
        }
        assert!(Atmosphere.accepts(SettingValue::Percent(200)));
        assert!(!Atmosphere.accepts(SettingValue::Percent(201)));
        assert!(!ReplyLength.accepts(SettingValue::Choice(3)));
        assert!(!Captions.accepts(SettingValue::Choice(0)));
    }

    #[test]
    fn negated_conflicting_out_of_range_and_sensitive_requests_do_not_match() {
        for phrase in [
            "don't turn on captions", "set captions to off or on", "turn on captions then start session",
            "set atmosphere to -5", "set atmosphere to 201 percent", "raise coach pace by 300 percent",
            "set coach pace to 25.5", "set coach pace to hundred", "set coach pace to one hundred and one",
            "increase glass depth", "what is coach pace off", "maybe turn on captions", "enable captions start heating",
            "set temperature to 550", "set heat duration to sixty", "start dab", "enable api writes",
            "turn off wake word", "start microphone", "set default microphone to headset", "clear session history",
            "enable auto heat", "enable windows startup", "enable local ai", "set cutoff to 400",
            "set hud to large", "set score to high", "show hud", "turn off lighting", "turn on lantern",
            "set break reminder to 5 minutes", "disable",
        ] {
            assert_eq!(parse_local_setting(phrase), None, "{phrase}");
        }
    }

    #[test]
    fn workspace_scale_spacing_and_toast_style_match_visible_settings() {
        for (phrase, id, expected) in [
            ("set workspace scale to two hundred and fifty percent", WorkspaceScale, SettingValue::Percent(250)),
            ("zoom to 25%", WorkspaceScale, SettingValue::Percent(25)),
            ("reset zoom", WorkspaceScale, SettingValue::Percent(100)),
            ("set layout spacing to close", Spacing, SettingValue::Choice(1)),
            ("make spacing compact", Spacing, SettingValue::Choice(1)),
            ("set spacing to spacious", Spacing, SettingValue::Choice(0)),
            ("set spacing balanced", Spacing, SettingValue::Choice(2)),
            ("set toast style to clear glass", ToastStyle, SettingValue::Choice(1)),
            ("make notification style solid", ToastStyle, SettingValue::Choice(2)),
            ("make text larger", TextSize, SettingValue::Choice(2)),
            ("make font smaller", TextSize, SettingValue::Choice(1)),
        ] {
            assert_eq!(parse_local_setting(phrase), Some(SettingRequest::Set { id, value: expected }), "{phrase}");
        }
        assert_eq!(parse_local_setting("zoom in"), Some(SettingRequest::Adjust { id: WorkspaceScale, delta: 5 }));
        assert_eq!(parse_local_setting("zoom out"), Some(SettingRequest::Adjust { id: WorkspaceScale, delta: -5 }));
        for phrase in ["zoom to 24 percent", "zoom to two hundred fifty one percent", "set spacing to invisible",
            "set toast style off", "increase spacing by twenty percent", "zoom into device"] {
            assert_eq!(parse_local_setting(phrase), None, "{phrase}");
        }
    }

    #[test]
    fn appearance_controls_use_precise_authored_values_and_bounds() {
        for (phrase, id, expected) in [
            ("turn off backdrop blur", BackdropBlur, SettingValue::Choice(0)),
            ("set backdrop blur to twelve pixels", BackdropBlur, SettingValue::Choice(1)),
            ("change glass backdrop blur to 26px", BackdropBlur, SettingValue::Choice(2)),
            ("make glass tint smoky", GlassTint, SettingValue::Choice(1)),
            ("set glass reflection to glossy", GlassReflections, SettingValue::Choice(2)),
            ("change hud glass style to mica like", HudGlassStyle, SettingValue::Choice(1)),
            ("set floating hud glass to acrylic", HudGlassStyle, SettingValue::Choice(2)),
            ("make hud glass clear liquid", HudGlassStyle, SettingValue::Choice(0)),
            ("set hud glass tint to 0 percent", HudTint, SettingValue::Percent(0)),
            ("set hud reflections to one hundred percent", HudReflection, SettingValue::Percent(100)),
            ("set main window opacity to thirty-five percent", WindowOpacity, SettingValue::Percent(35)),
            ("set floating hud opacity to 100%", HudOpacity, SettingValue::Percent(100)),
        ] {
            assert_eq!(parse_local_setting(phrase), Some(SettingRequest::Set { id, value: expected }), "{phrase}");
        }
        assert_eq!(parse_local_setting("make the hud glass clearer"), Some(SettingRequest::Adjust { id: HudTint, delta: -5 }));
        assert_eq!(parse_local_setting("increase hud reflection by ten percent"), Some(SettingRequest::Adjust { id: HudReflection, delta: 10 }));
        assert_eq!(parse_local_setting("lower app opacity"), Some(SettingRequest::Adjust { id: WindowOpacity, delta: -5 }));
        assert_eq!(parse_local_setting("what is hud glass opacity"), Some(SettingRequest::Read(HudOpacity)));
        for phrase in ["set hud opacity to 34%", "set window opacity to zero", "set window opacity to 101",
            "set backdrop blur to 20 pixels", "enable backdrop blur", "set hud tint to 105 percent",
            "set hud opacity to 100 and hud tint 50", "make the hud clearer", "enable desktop blur",
            "enable native blur", "set desktop acrylic to on", "turn off native glass", "set blur to on",
            "set opacity to 80 percent", "set hud reflection to glossy"] {
            assert_eq!(parse_local_setting(phrase), None, "{phrase}");
        }
    }

    #[test]
    fn general_settings_require_explicit_read_or_on_off() {
        for (phrase, id, expected) in [
            ("enable automatic session recording", AutoRecord, true),
            ("turn auto-record sessions off", AutoRecord, false),
            ("turn on celebrate unlocks", NotifyUnlocks, true),
            ("disable achievement notifications", NotifyUnlocks, false),
            ("set live scoring overlay to on", LiveScoring, true),
            ("turn off minimize to tray when closed", MinimizeToTray, false),
            ("enable close to tray", MinimizeToTray, true),
        ] {
            assert_eq!(parse_local_setting(phrase), Some(SettingRequest::Set { id, value: SettingValue::Bool(expected) }), "{phrase}");
        }
        assert_eq!(parse_local_setting("is auto record enabled"), Some(SettingRequest::Read(AutoRecord)));
        assert_eq!(parse_local_setting("what is live scoring overlay"), Some(SettingRequest::Read(LiveScoring)));
        for phrase in ["toggle auto record", "show auto record", "set auto-record sessions visible",
            "enable auto record then start session", "enable auto start", "turn on heating",
            "enable api writes", "enable windows startup", "turn off wake word", "start microphone", "clear history"] {
            assert_eq!(parse_local_setting(phrase), None, "{phrase}");
        }
    }

    #[test]
    fn all_catalog_fields_have_distinct_aliases_and_roundtrip() {
        let mut seen = std::collections::HashSet::new();
        for id in SettingId::ALL.iter().copied() {
            for alias in id.aliases() {
                assert!(seen.insert(*alias), "duplicate alias {alias}");
                let request = SettingRequest::Read(id);
                assert_eq!(parse_local_setting(&format!("what is {alias}")), Some(request));
                let back: SettingRequest = serde_json::from_str(&serde_json::to_string(&request).unwrap()).unwrap();
                assert_eq!(back, request);
            }
        }
    }
}
