use crate::app::{backdrop, overlay_gloss, sheet_frame, short, DabApp, Tab};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::engine::Op;
use dewpoint_core::lantern::LanternKind;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Margin, Modifiers, Painter, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};
use egui_phosphor::regular as ph;

// ------------------------------------------------------------------ keycap helpers

pub fn mod_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    }
}

/// Width of a keycap pill for `label` using the shared keycap font.
pub fn keycap_width(p: &Painter, label: &str) -> f32 {
    let g = p.layout_no_wrap(label.to_string(), mono_bold(10.0), TEXT);
    (g.size().x + 14.0).max(22.0)
}

/// Paint a glass keycap: soft face, brighter top edge, darker 2px base edge.
pub fn paint_keycap(p: &Painter, rect: Rect, label: &str, fg: Color32, strength: f32) {
    let cr = CornerRadius::same(7);
    let face = Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.max.y - 2.0));
    p.rect_filled(rect, cr, alpha(Color32::WHITE, 0.05 * strength));
    p.rect_filled(face, cr, alpha(Color32::WHITE, 0.10 * strength));
    p.rect_stroke(face, cr, Stroke::new(1.0, alpha(Color32::WHITE, 0.16 * strength)), StrokeKind::Inside);
    let g = p.layout_no_wrap(label.to_string(), mono_bold(10.0), fg);
    p.galley(face.center() - g.size() / 2.0, g, fg);
}

/// Non-interactive keycap.
pub fn keycap(ui: &mut Ui, label: &str) -> Response {
    let w = keycap_width(ui.painter(), label);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
    paint_keycap(ui.painter(), rect, label, MUTED, 1.0);
    resp
}

/// Clickable keycap-style button (used for the topbar "?" shortcut button).
pub fn keycap_button(ui: &mut Ui, label: &str) -> Response {
    let w = keycap_width(ui.painter(), label).max(24.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("hov"), resp.hovered(), 0.10);
    let p = ui.painter();
    let cr = CornerRadius::same(8);
    let face = Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.max.y - 2.0));
    p.rect_filled(rect, cr, alpha(Color32::WHITE, 0.05 + 0.04 * t));
    p.rect_filled(face, cr, alpha(Color32::WHITE, 0.09 + 0.08 * t));
    p.rect_stroke(face, cr, Stroke::new(1.0, alpha(Color32::WHITE, 0.15 + 0.15 * t)), StrokeKind::Inside);
    let fg = mix(MUTED, Color32::WHITE, t);
    let g = p.layout_no_wrap(label.to_string(), mono_bold(10.0), fg);
    p.galley(face.center() - g.size() / 2.0, g, fg);
    resp
}

// ------------------------------------------------------------------ open / close / keys

pub fn open_palette(app: &mut DabApp) {
    app.palette_open = true;
    app.shortcuts_open = false;
    app.palette_query.clear();
    app.palette_sel = 0;
}

pub fn open_shortcuts(app: &mut DabApp) {
    app.shortcuts_open = true;
    app.palette_open = false;
}

fn close_palette(app: &mut DabApp) {
    app.palette_open = false;
    app.palette_query.clear();
    app.palette_sel = 0;
}

/// Global shortcuts. Call once per frame before panels are drawn so consumed keys never reach text fields.
pub fn handle_keys(app: &mut DabApp, ctx: &egui::Context) {
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::ALT, Key::H)) {
        app.hud_open = !app.hud_open;
        ctx.request_repaint();
    }

    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
        if app.palette_open {
            close_palette(app);
        } else {
            open_palette(app);
        }
        ctx.request_repaint();
    }

    const PAGE_KEYS: [Key; 8] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8];
    for (i, key) in PAGE_KEYS.iter().enumerate() {
        if ctx.input_mut(|inp| inp.consume_key(Modifiers::COMMAND, *key)) && !app.palette_open {
            app.tab = Tab::ALL[i];
            app.shortcuts_open = false;
            ctx.request_repaint();
        }
    }

    // "?" opens the shortcuts sheet, but only when no text field is capturing typing.
    let qmark = ctx.input(|i| i.key_pressed(Key::Questionmark) || (i.modifiers.shift && i.key_pressed(Key::Slash)));
    if qmark && !ctx.egui_wants_keyboard_input() && !app.palette_open {
        app.shortcuts_open = !app.shortcuts_open;
        ctx.request_repaint();
    }

    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        if app.palette_open {
            close_palette(app);
        } else if app.shortcuts_open {
            app.shortcuts_open = false;
        } else if app.show_connect {
            app.show_connect = false;
        } else if app.show_import {
            app.show_import = false;
            app.import_error.clear();
        } else if app.share_popup.is_some() {
            app.share_popup = None;
        }
        ctx.request_repaint();
    }
}

/// Draw the overlays (palette + shortcuts sheet) on top of everything except toasts.
pub fn show(app: &mut DabApp, ctx: &egui::Context) {
    if app.shortcuts_open {
        shortcuts_sheet(app, ctx);
    }
    if app.palette_open {
        palette_ui(app, ctx);
    }
}

// ------------------------------------------------------------------ palette model

#[derive(Clone)]
enum Action {
    Tab(Tab),
    StartSession,
    Boost,
    StopSession,
    AddTemp(f64),
    AddTime(f64),
    RunCurve(String),
    StopCurve,
    Scan,
    Disconnect,
    LanternOff,
    CycleLedEffect,
    BrightnessUp,
    BrightnessDown,
    ToggleSessionGlow,
    StopLedShow,
    RunLedShow(String),
    OpenPicker,
    ExportData,
    CopyApiUrl,
    DismissResult,
    ToggleShortcuts,
    ToggleHud,
    PairingGuide,
    ToggleLiveScoring,
    ToggleVoiceMute,
    ToggleVoicePower,
}

#[derive(Clone)]
struct Item {
    title: String,
    group: &'static str,
    hint: String,
    keywords: String,
    glyph: &'static str,
    color: Color32,
    enabled: bool,
    note: String,
    action: Action,
}

fn kind_label(kind: LanternKind) -> &'static str {
    match kind {
        LanternKind::Static => "Static",
        LanternKind::Breathing => "Breathing",
        LanternKind::Flicker => "Flicker",
        LanternKind::Campfire => "Campfire",
        LanternKind::NightLight => "Night light",
        LanternKind::Rainbow => "Rainbow",
        LanternKind::Waterfall => "Waterfall",
        LanternKind::Disco => "Disco",
        LanternKind::Aurora => "Aurora",
        LanternKind::Pulse => "Pulse",
        LanternKind::Strobe => "Strobe",
        LanternKind::Fireworks => "Fireworks",
        LanternKind::Meteor => "Meteor",
        LanternKind::Tide => "Tide",
        LanternKind::Glitter => "Glitter",
    }
}

fn kind_glyph(kind: LanternKind) -> &'static str {
    match kind {
        LanternKind::Static => ph::LIGHTBULB,
        LanternKind::Breathing | LanternKind::NightLight => ph::MOON,
        LanternKind::Flicker | LanternKind::Campfire => ph::FIRE,
        LanternKind::Rainbow | LanternKind::Disco | LanternKind::Fireworks | LanternKind::Glitter => ph::SPARKLE,
        LanternKind::Waterfall | LanternKind::Aurora | LanternKind::Tide => ph::WAVE_SINE,
        LanternKind::Pulse => ph::GAUGE,
        LanternKind::Strobe => ph::LIGHTNING,
        LanternKind::Meteor => ph::STAR,
    }
}

fn build_items(app: &DabApp) -> Vec<Item> {
    let s = &app.snap;
    let connected = app.connected();
    let curve_run = s.curve_run.is_some();
    let heating = s.live.heating;
    let session_active = s.session.active;
    let session_busy = session_active || heating;
    let no_dev = "Connect a device first";
    let mut items: Vec<Item> = Vec::with_capacity(32);
    let modk = mod_label();

    // Pages
    for (i, tab) in Tab::ALL.iter().copied().enumerate() {
        items.push(Item {
            title: format!("Go to {}", tab.title()),
            group: "Pages",
            hint: format!("{modk} {}", i + 1),
            keywords: format!("page tab navigate open switch {} {}", tab.nav_title(), tab.subtitle()),
            glyph: tab.icon(),
            color: tab.accent(),
            enabled: true,
            note: String::new(),
            action: Action::Tab(tab),
        });
    }

    // Session
    let slot_txt = s
        .active_slot
        .or(Some(0))
        .and_then(|slot| s.profiles.get(slot as usize).map(|p| format!("slot {} {} {:.0}F", slot + 1, p.name, p.temp_f)))
        .unwrap_or_else(|| "active slot".to_string());
    let start_note = if !connected {
        no_dev
    } else if curve_run {
        "Curve run in progress"
    } else if session_busy {
        "Session already active"
    } else {
        ""
    };
    items.push(Item {
        title: "Start session".into(),
        group: "Session",
        hint: String::new(),
        keywords: format!("start heat session dab begin active slot profile {slot_txt}"),
        glyph: ph::PLAY_CIRCLE,
        color: primary(),
        enabled: start_note.is_empty(),
        note: start_note.into(),
        action: Action::StartSession,
    });
    let boost_note = if !connected {
        no_dev
    } else if !heating {
        "Start a session first"
    } else {
        ""
    };
    items.push(Item {
        title: "Boost session".into(),
        group: "Session",
        hint: String::new(),
        keywords: "boost extra temp time heat extend".into(),
        glyph: ph::LIGHTNING,
        color: GOLD,
        enabled: boost_note.is_empty(),
        note: boost_note.into(),
        action: Action::Boost,
    });
    let stop_note = if !connected {
        no_dev
    } else if !session_busy {
        "No active session"
    } else {
        ""
    };
    items.push(Item {
        title: "Stop session".into(),
        group: "Session",
        hint: String::new(),
        keywords: "stop end abort cancel session heat".into(),
        glyph: ph::STOP_CIRCLE,
        color: RED,
        enabled: stop_note.is_empty(),
        note: stop_note.into(),
        action: Action::StopSession,
    });
    items.push(Item {
        title: "Add +10°F".into(),
        group: "Session",
        hint: String::new(),
        keywords: "add temp temperature +10 hotter warmer increase fahrenheit".into(),
        glyph: ph::THERMOMETER_HOT,
        color: PINK,
        enabled: connected,
        note: if connected { "" } else { no_dev }.into(),
        action: Action::AddTemp(10.0),
    });
    items.push(Item {
        title: "Add +10s".into(),
        group: "Session",
        hint: String::new(),
        keywords: "add time +10 seconds longer extend duration timer".into(),
        glyph: ph::TIMER,
        color: secondary(),
        enabled: connected,
        note: if connected { "" } else { no_dev }.into(),
        action: Action::AddTime(10.0),
    });

    // Curves: first five built-in presets + abort
    let curve_note = if !connected {
        no_dev
    } else if curve_run {
        "Curve run in progress"
    } else if session_busy {
        "Stop current session first"
    } else {
        ""
    };
    for c in s.curves.iter().filter(|c| c.builtin).take(5) {
        items.push(Item {
            title: format!("Run curve: {}", c.name),
            group: "Curves",
            hint: String::new(),
            keywords: format!("curve preset run governor heat start profile {}", c.id),
            glyph: ph::CHART_LINE_UP,
            color: iris(),
            enabled: curve_note.is_empty(),
            note: curve_note.into(),
            action: Action::RunCurve(c.id.clone()),
        });
    }
    items.push(Item {
        title: "Abort running curve".into(),
        group: "Curves",
        hint: String::new(),
        keywords: "stop abort curve governor running cancel".into(),
        glyph: ph::STOP,
        color: RED,
        enabled: curve_run,
        note: if curve_run { String::new() } else { "No curve is running".into() },
        action: Action::StopCurve,
    });

    // Device
    items.push(Item {
        title: "Scan for Puffco devices".into(),
        group: "Device",
        hint: String::new(),
        keywords: "scan bluetooth ble discover connect find puffco nearby pairing".into(),
        glyph: ph::MAGNIFYING_GLASS,
        color: secondary(),
        enabled: true,
        note: String::new(),
        action: Action::Scan,
    });
    items.push(Item {
        title: "Disconnect device".into(),
        group: "Device",
        hint: String::new(),
        keywords: "disconnect bluetooth unpair close connection".into(),
        glyph: ph::PLUGS_CONNECTED,
        color: GOLD,
        enabled: connected,
        note: if connected { String::new() } else { "No device connected".into() },
        action: Action::Disconnect,
    });

    // Lantern
    let lantern_on = s.live.lantern_on || s.lantern.active;
    let (lantern_ok, lantern_note) = if !connected {
        (false, no_dev)
    } else if !lantern_on {
        (false, "Lantern is already off")
    } else {
        (true, "")
    };
    items.push(Item {
        title: "Turn lantern off".into(),
        group: "Lantern",
        hint: String::new(),
        keywords: "lantern light lamp mood lights off stop dark".into(),
        glyph: ph::LIGHTBULB,
        color: PINK,
        enabled: lantern_ok,
        note: lantern_note.into(),
        action: Action::LanternOff,
    });

    // LED
    let led = &s.led;
    let current_kind = led.kind.unwrap_or(LanternKind::Static);
    let current_effect = if lantern_on { "on" } else { "off" };
    items.push(Item {
        title: format!("Next LED effect (now: {}, {})", kind_label(current_kind), current_effect),
        group: "LED",
        hint: String::new(),
        keywords: format!(
            "led leds light lights lantern lamp effect effects mode animation cycle next switch change current state {} {} pulse strobe fireworks meteor tide glitter rainbow aurora breathing flicker campfire waterfall disco night light static {}",
            kind_label(current_kind).to_lowercase(),
            current_kind.id(),
            led.params.palette.clone().unwrap_or_default()
        ),
        glyph: kind_glyph(current_kind),
        color: PINK,
        enabled: connected,
        note: if connected { "" } else { no_dev }.into(),
        action: Action::CycleLedEffect,
    });
    let bright_max = led.brightness == u8::MAX;
    let bright_min = led.brightness <= 38;
    items.push(Item {
        title: "LED brightness up".into(),
        group: "LED",
        hint: String::new(),
        keywords: "led light lights lantern brightness brighter sun up increase raise".into(),
        glyph: ph::SUN,
        color: GOLD,
        enabled: connected && !bright_max,
        note: if !connected {
            no_dev
        } else if bright_max {
            "Already at max brightness"
        } else {
            ""
        }
        .into(),
        action: Action::BrightnessUp,
    });
    items.push(Item {
        title: "LED brightness down".into(),
        group: "LED",
        hint: String::new(),
        keywords: "led light lights lantern brightness dimmer dim moon down decrease lower".into(),
        glyph: ph::MOON,
        color: iris(),
        enabled: connected && !bright_min,
        note: if !connected {
            no_dev
        } else if bright_min {
            "Already at min brightness"
        } else {
            ""
        }
        .into(),
        action: Action::BrightnessDown,
    });
    items.push(Item {
        title: if led.auto_session_led { "Turn session glow off".into() } else { "Turn session glow on".into() },
        group: "LED",
        hint: String::new(),
        keywords: format!(
            "led session glow auto automatic lantern lights sparkle on off {}",
            if led.auto_session_led { "enabled on" } else { "disabled off" }
        ),
        glyph: ph::SPARKLE,
        color: PINK,
        enabled: connected,
        note: if connected { "" } else { no_dev }.into(),
        action: Action::ToggleSessionGlow,
    });
    let show_running = led.active_show.is_some();
    let running_name = led
        .active_show
        .as_ref()
        .map(|id| led.shows.iter().find(|sh| &sh.id == id).map(|sh| sh.name.clone()).unwrap_or_else(|| id.clone()));
    items.push(Item {
        title: match &running_name {
            Some(name) => format!("Stop LED show: {name}"),
            None => "Stop LED show".into(),
        },
        group: "LED",
        hint: String::new(),
        keywords: "led show stop end cancel halt running sequence lights animation".into(),
        glyph: ph::STOP,
        color: RED,
        enabled: connected && show_running,
        note: if !connected {
            no_dev
        } else if !show_running {
            "No LED show is running"
        } else {
            ""
        }
        .into(),
        action: Action::StopLedShow,
    });
    for show in led.shows.iter().take(4) {
        let playing = led.active_show.as_deref() == Some(show.id.as_str());
        items.push(Item {
            title: if playing { format!("Run LED show: {} (playing)", show.name) } else { format!("Run LED show: {}", show.name) },
            group: "LED",
            hint: String::new(),
            keywords: format!("led show run start play animation sequence lights party mode {} {}", show.id, show.tags.join(" ")),
            glyph: ph::PLAY,
            color: secondary(),
            enabled: connected && !playing,
            note: if !connected {
                no_dev
            } else if playing {
                "Already playing"
            } else {
                ""
            }
            .into(),
            action: Action::RunLedShow(show.id.clone()),
        });
    }

    // App
    items.push(Item {
        title: "Open device picker".into(),
        group: "App",
        hint: String::new(),
        keywords: "open device picker connect bluetooth scan modal".into(),
        glyph: ph::BLUETOOTH,
        color: BLUE,
        enabled: true,
        note: String::new(),
        action: Action::OpenPicker,
    });
    items.push(Item {
        title: "Export data".into(),
        group: "App",
        hint: String::new(),
        keywords: "export data save backup json store file download".into(),
        glyph: ph::DOWNLOAD_SIMPLE,
        color: GREEN,
        enabled: true,
        note: String::new(),
        action: Action::ExportData,
    });
    items.push(Item {
        title: "Copy API URL".into(),
        group: "App",
        hint: String::new(),
        keywords: "copy api url http rest localhost endpoint link clipboard".into(),
        glyph: ph::COPY,
        color: secondary(),
        enabled: true,
        note: String::new(),
        action: Action::CopyApiUrl,
    });
    let has_result = s.last_result.is_some();
    items.push(Item {
        title: "Dismiss result card".into(),
        group: "App",
        hint: String::new(),
        keywords: "dismiss close result card score summary modal".into(),
        glyph: ph::X_CIRCLE,
        color: GOLD,
        enabled: has_result,
        note: if has_result { String::new() } else { "No result card to dismiss".into() },
        action: Action::DismissResult,
    });
    items.push(Item {
        title: "Show keyboard shortcuts".into(),
        group: "App",
        hint: "?".into(),
        keywords: "shortcuts keys help keyboard sheet overlay".into(),
        glyph: ph::KEYBOARD,
        color: SILVER,
        enabled: true,
        note: String::new(),
        action: Action::ToggleShortcuts,
    });
    items.push(Item {
        title: if app.hud_open { "Close HUD overlay".into() } else { "Open HUD overlay".into() },
        group: "App",
        hint: String::new(),
        keywords: "hud overlay mini floating window compact window controls".into(),
        glyph: ph::PICTURE_IN_PICTURE,
        color: secondary(),
        enabled: true,
        note: String::new(),
        action: Action::ToggleHud,
    });
    items.push(Item {
        title: "Show pairing guide".into(),
        group: "App",
        hint: String::new(),
        keywords: "pairing tutorial help bluetooth first time setup guide connect".into(),
        glyph: ph::QUESTION,
        color: iris(),
        enabled: true,
        note: String::new(),
        action: Action::PairingGuide,
    });
    items.push(Item {
        title: if app.snap.settings.live_scoring { "Hide live scoring overlay".into() } else { "Show live scoring overlay".into() },
        group: "App",
        hint: String::new(),
        keywords: "live score overlay hud scoring metrics prediction toggle".into(),
        glyph: ph::GAUGE,
        color: primary(),
        enabled: true,
        note: String::new(),
        action: Action::ToggleLiveScoring,
    });
    items.push(Item {
        title: if app.voice.as_ref().map(|v| v.is_muted()).unwrap_or(false) { "Unmute voice control".into() } else { "Mute voice control".into() },
        group: "App",
        hint: String::new(),
        keywords: "voice microphone mic speech listen mute unmute commands".into(),
        glyph: ph::MICROPHONE_SLASH,
        color: GREEN,
        enabled: app.voice.is_some(),
        note: if app.voice.is_some() { String::new() } else { "Voice control is off".into() },
        action: Action::ToggleVoiceMute,
    });
    items.push(Item {
        title: if app.voice.is_some() { "Turn voice control off".into() } else { "Turn voice control on".into() },
        group: "App",
        hint: String::new(),
        keywords: "voice microphone mic speech recognition enable disable on off".into(),
        glyph: ph::WAVEFORM,
        color: secondary(),
        enabled: true,
        note: String::new(),
        action: Action::ToggleVoicePower,
    });

    items
}

fn matches(item: &Item, query: &str) -> bool {
    let terms: Vec<String> = query.split_whitespace().map(|t| t.to_lowercase()).collect();
    if terms.is_empty() {
        return true;
    }
    let hay = format!("{} {} {} {}", item.title, item.group, item.keywords, item.hint).to_lowercase();
    terms.iter().all(|t| hay.contains(t))
}

fn score(item: &Item, query: &str) -> i32 {
    let title = item.title.to_lowercase();
    let kw = item.keywords.to_lowercase();
    let word_start = |text: &str, t: &str| text.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(t));
    let mut s = 0;
    for term in query.split_whitespace() {
        let t = term.to_lowercase();
        if title.starts_with(&t) {
        } else if word_start(&title, &t) {
            s += 1;
        } else if title.contains(&t) {
            s += 3;
        } else if word_start(&kw, &t) {
            s += 5;
        } else {
            s += 8;
        }
    }
    s
}

fn run_action(app: &mut DabApp, action: Action, ctx: &egui::Context) {
    match action {
        Action::Tab(t) => app.tab = t,
        Action::StartSession => app.cmd(Op::Start { slot: app.snap.active_slot }),
        Action::Boost => app.cmd(Op::Boost),
        Action::StopSession => app.cmd(Op::Stop),
        Action::AddTemp(d) => app.cmd(Op::AddTemp { delta_f: d }),
        Action::AddTime(d) => app.cmd(Op::AddTime { delta_s: d }),
        Action::RunCurve(id) => {
            app.tab = Tab::Curves;
            app.selected_curve = id.clone();
            app.curve_editor = None;
            app.cmd(Op::RunCurve { id });
        }
        Action::StopCurve => app.cmd(Op::StopCurve),
        Action::Scan => {
            app.show_connect = true;
            if !app.snap.scan.scanning {
                app.cmd(Op::Scan);
            }
        }
        Action::Disconnect => app.cmd(Op::Disconnect),
        Action::LanternOff => app.cmd(Op::LanternStop),
        Action::CycleLedEffect => {
            let all = LanternKind::ALL;
            let cur = app.snap.led.kind.unwrap_or(LanternKind::Static);
            let idx = all.iter().position(|k| *k == cur).unwrap_or(0);
            let next = all[(idx + 1) % all.len()];
            let color = app.snap.led.color;
            let params = app.snap.led.params.clone();
            if app.snap.live.lantern_on || app.snap.lantern.active {
                app.cmd(Op::LanternStartWith { kind: next, color, params });
            } else {
                app.cmd(Op::LanternSelect { kind: next, color });
            }
        }
        Action::BrightnessUp => {
            let value = (app.snap.led.brightness as i32 + 20).clamp(38, 255) as u8;
            app.cmd(Op::SetBrightness { value });
        }
        Action::BrightnessDown => {
            let value = (app.snap.led.brightness as i32 - 20).clamp(38, 255) as u8;
            app.cmd(Op::SetBrightness { value });
        }
        Action::ToggleSessionGlow => {
            let on = !app.snap.led.auto_session_led;
            app.cmd(Op::SetAutoSessionLed { on });
        }
        Action::StopLedShow => app.cmd(Op::StopLedShow),
        Action::RunLedShow(id) => app.cmd(Op::RunLedShow { id }),
        Action::OpenPicker => {
            app.show_connect = true;
            if !app.snap.scan.scanning && !app.connected() {
                app.cmd(Op::Scan);
            }
        }
        Action::ExportData => {
            if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).set_file_name("dewpoint-export.json").save_file() {
                match serde_json::to_vec_pretty(&app.engine.store_data()).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                    Ok(()) => app.toast(format!("Exported data to {}", path.display()), GREEN),
                    Err(e) => app.toast(format!("Export failed: {e}"), RED),
                }
            }
        }
        Action::CopyApiUrl => {
            let url = format!("http://127.0.0.1:{}", app.snap.api.port);
            ctx.copy_text(url.clone());
            app.toast(format!("Copied {url}"), GREEN);
        }
        Action::DismissResult => app.cmd(Op::DismissResult),
        Action::ToggleShortcuts => {
            app.shortcuts_open = true;
        }
        Action::ToggleHud => {
            app.hud_open = !app.hud_open;
        }
        Action::PairingGuide => {
            app.cmd(Op::UpdateSettings(Box::new(dewpoint_core::engine::SettingsPatch {
                pairing_experienced: Some(false),
                pairing_tutorial_done: Some(false),
                ..Default::default()
            })));
        }
        Action::ToggleLiveScoring => {
            let next = !app.snap.settings.live_scoring;
            app.cmd(Op::UpdateSettings(Box::new(dewpoint_core::engine::SettingsPatch {
                live_scoring: Some(next),
                ..Default::default()
            })));
        }
        Action::ToggleVoiceMute => {
            if let Some(v) = &app.voice {
                let muted = v.is_muted();
                v.set_muted(!muted);
                app.voice_status = Some(v.status());
            } else {
                app.enable_voice();
            }
        }
        Action::ToggleVoicePower => {
            if app.voice.is_some() {
                app.disable_voice();
            } else {
                app.enable_voice();
            }
        }
    }
}

// ------------------------------------------------------------------ palette UI

fn palette_ui(app: &mut DabApp, ctx: &egui::Context) {
    if backdrop(ctx, "palette_dim", 132, 178, true) {
        close_palette(app);
        return;
    }
    let mut exec: Option<Action> = None;
    egui::Area::new(Id::unique("palette_panel"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, [0.0, 92.0])
        .show(ctx, |ui| {
            let out = sheet_frame(18).show(ui, |ui| {
                ui.set_width(584.0);
                let _block = ui.interact(ui.max_rect(), Id::unique("palette_block"), Sense::click());

                // Search field
                let mut changed = false;
                let field = Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 10))
                    .stroke(Stroke::new(1.0, alpha(Color32::WHITE, 0.11)))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                            let (ir, _) = ui.allocate_exact_size(Vec2::new(20.0, 28.0), Sense::hover());
                            ui.painter().text(ir.center(), Align2::CENTER_CENTER, ph::MAGNIFYING_GLASS, icon(18.0), MUTED);
                            let esc_w = keycap_width(ui.painter(), "Esc");
                            let avail = ui.available_width();
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut app.palette_query)
                                    .frame(Frame::NONE)
                                    .desired_width((avail - esc_w - 12.0).max(120.0))
                                    .font(inter_med(16.0))
                                    .text_color(TEXT)
                                    .hint_text("Search commands...")
                                    .margin(Margin::symmetric(2, 5)),
                            );
                            if !resp.has_focus() {
                                resp.request_focus();
                            }
                            changed = resp.changed();
                            let (kr, _) = ui.allocate_exact_size(Vec2::new(esc_w, 22.0), Sense::hover());
                            paint_keycap(ui.painter(), kr, "Esc", MUTED, 0.95);
                        });
                    });
                let frect = field.response.rect;
                ui.painter().rect_stroke(frect, CornerRadius::same(16), Stroke::new(1.0, alpha(Color32::WHITE, 0.05)), StrokeKind::Outside);

                if changed {
                    app.palette_sel = 0;
                }
                ui.add_space(10.0);

                let items = build_items(app);
                let query = app.palette_query.clone();
                let mut filtered: Vec<usize> = (0..items.len()).filter(|&i| matches(&items[i], &query)).collect();
                if !query.trim().is_empty() {
                    filtered.sort_by_key(|&i| score(&items[i], &query));
                }

                let mut sel = app.palette_sel;
                if filtered.is_empty() {
                    sel = 0;
                } else {
                    if changed || sel >= filtered.len() {
                        sel = 0;
                    }
                    if !items[filtered[sel]].enabled {
                        if let Some(p) = (sel..filtered.len()).chain(0..sel).find(|&p| items[filtered[p]].enabled) {
                            sel = p;
                        }
                    }
                }

                // Keyboard navigation (events not consumed by the text field above).
                let mut delta = 0i32;
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                    delta = 1;
                }
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                    delta = -1;
                }
                let enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                let mut kb_moved = false;
                if delta != 0 && !filtered.is_empty() {
                    let enabled: Vec<usize> = (0..filtered.len()).filter(|&p| items[filtered[p]].enabled).collect();
                    if !enabled.is_empty() {
                        let cur = enabled.iter().position(|&p| p == sel).unwrap_or(0) as i32;
                        let next = (cur + delta).rem_euclid(enabled.len() as i32) as usize;
                        sel = enabled[next];
                        kb_moved = true;
                    }
                }
                if enter && !filtered.is_empty() && items[filtered[sel]].enabled {
                    exec = Some(items[filtered[sel]].action.clone());
                }
                app.palette_sel = sel;

                // Result list
                let pointer_moved = ctx.input(|i| i.pointer.delta() != Vec2::ZERO);
                ScrollArea::vertical()
                    .max_height(404.0)
                    .id_salt("palette_scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                        if filtered.is_empty() {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 150.0), Sense::hover());
                            let p = ui.painter();
                            p.text(egui::pos2(r.center().x, r.top() + 38.0), Align2::CENTER_CENTER, ph::MAGNIFYING_GLASS, icon(30.0), alpha(DIM, 0.85));
                            p.text(egui::pos2(r.center().x, r.top() + 76.0), Align2::CENTER_CENTER, format!("No commands match \"{}\"", short(query.trim(), 30)), inter_med(14.0), TEXT);
                            p.text(egui::pos2(r.center().x, r.top() + 100.0), Align2::CENTER_CENTER, "Try 'curve', 'scan', 'export' or 'settings'", inter(12.0), DIM);
                        } else {
                            for (pos, &idx) in filtered.iter().enumerate() {
                                let item = &items[idx];
                                let selected = pos == sel;
                                let resp = command_row(ui, item, selected);
                                if resp.hovered() && pointer_moved && item.enabled && sel != pos {
                                    app.palette_sel = pos;
                                    sel = pos;
                                }
                                if kb_moved && selected {
                                    resp.scroll_to_me(Some(Align::Center));
                                }
                                if resp.clicked() && item.enabled {
                                    exec = Some(item.action.clone());
                                }
                            }
                        }
                    });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    keycap(ui, "Up");
                    keycap(ui, "Down");
                    ui.label(RichText::new("navigate").font(inter(11.0)).color(DIM));
                    ui.add_space(6.0);
                    keycap(ui, "Enter");
                    ui.label(RichText::new("run").font(inter(11.0)).color(DIM));
                    ui.add_space(6.0);
                    keycap(ui, "Esc");
                    ui.label(RichText::new("close").font(inter(11.0)).color(DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let avail_n = filtered.iter().filter(|&&i| items[i].enabled).count();
                        let total = filtered.len();
                        let txt = if total == avail_n { format!("{total} commands") } else { format!("{avail_n} of {total} commands") };
                        ui.label(RichText::new(txt).font(mono(10.0)).color(DIM));
                    });
                });
            });
            overlay_gloss(ui.painter(), out.response.rect, 28);
        });

    if let Some(action) = exec {
        close_palette(app);
        run_action(app, action, ctx);
        ctx.request_repaint();
    }
}

fn command_row(ui: &mut Ui, item: &Item, selected: bool) -> Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 42.0), Sense::click());
    let resp = if item.enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let hovered = resp.hovered() && item.enabled;
    let active = selected && item.enabled;
    let p = ui.painter();
    let cr = CornerRadius::same(13);
    if active {
        p.rect_filled(rect, cr, alpha(Color32::WHITE, 0.085));
        p.rect_filled(rect, cr, alpha(item.color, 0.10));
        p.rect_stroke(rect, cr, Stroke::new(1.0, alpha(Color32::WHITE, 0.17)), StrokeKind::Inside);
        let bar = Rect::from_center_size(egui::pos2(rect.left() + 2.0, rect.center().y), Vec2::new(3.0, 18.0));
        p.rect_filled(bar, CornerRadius::same(2), item.color);
    } else if hovered {
        p.rect_filled(rect, cr, alpha(Color32::WHITE, 0.05));
    }
    let strength = if item.enabled { 1.0 } else { 0.42 };

    // Icon tile
    let ic = Rect::from_min_size(egui::pos2(rect.left() + 12.0, rect.center().y - 14.0), Vec2::new(28.0, 28.0));
    p.rect_filled(ic, CornerRadius::same(9), alpha(item.color, if active { 0.26 } else { 0.15 } * strength));
    p.rect_stroke(ic, CornerRadius::same(9), Stroke::new(1.0, alpha(item.color, 0.30 * strength)), StrokeKind::Inside);
    let icon_col = if item.enabled { mix(item.color, Color32::WHITE, if active { 0.18 } else { 0.0 }) } else { alpha(item.color, 0.55) };
    p.text(ic.center(), Align2::CENTER_CENTER, item.glyph, icon(16.0), icon_col);

    // Right side: group tag, then keycap hint or disabled reason
    let gg = p.layout_no_wrap(item.group.to_uppercase(), inter_med(9.5), DIM);
    let mut rx = rect.right() - 14.0;
    let gx = rx - gg.size().x;
    p.galley(egui::pos2(gx, rect.center().y - gg.size().y / 2.0), gg, alpha(DIM, 0.9 * strength.max(0.7)));
    rx = gx - 10.0;
    if !item.enabled {
        if !item.note.is_empty() {
            let ng = p.layout_no_wrap(item.note.clone(), inter(11.0), DIM);
            let nx = rx - ng.size().x;
            p.galley(egui::pos2(nx, rect.center().y - ng.size().y / 2.0), ng, alpha(DIM, 0.95));
            rx = nx - 10.0;
        }
    } else if !item.hint.is_empty() {
        let hw = keycap_width(p, &item.hint);
        let kr = Rect::from_min_size(egui::pos2(rx - hw, rect.center().y - 11.0), Vec2::new(hw, 22.0));
        paint_keycap(p, kr, &item.hint, MUTED, 0.95);
        rx -= hw + 10.0;
    }

    // Title (clipped so it never runs under the right-hand labels)
    let title_x = ic.right() + 10.0;
    let fg = if !item.enabled {
        alpha(MUTED, 0.60)
    } else if active {
        TEXT
    } else {
        mix(MUTED, TEXT, if hovered { 0.9 } else { 0.5 })
    };
    let g = p.layout_no_wrap(item.title.clone(), inter_med(13.5), fg);
    let clip = p.with_clip_rect(Rect::from_min_max(egui::pos2(title_x, rect.top()), egui::pos2(rx.max(title_x + 1.0), rect.bottom())));
    clip.galley(egui::pos2(title_x, rect.center().y - g.size().y / 2.0), g, fg);
    resp
}

// ------------------------------------------------------------------ shortcuts sheet

fn shortcuts_sheet(app: &mut DabApp, ctx: &egui::Context) {
    let mut close = backdrop(ctx, "shortcuts_dim", 150, 196, true);
    egui::Area::new(Id::unique("shortcuts_panel"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let out = sheet_frame(24).show(ui, |ui| {
                ui.set_width(560.0);
                let _block = ui.interact(ui.max_rect(), Id::unique("shortcuts_block"), Sense::click());
                ui.horizontal(|ui| {
                    icon_tile(ui, ph::KEYBOARD, alpha(primary(), 0.14), primary(), 42.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                        ui.label(RichText::new("Keyboard shortcuts").font(inter_semi(20.0)).color(TEXT));
                        ui.label(RichText::new("Move around Dewpoint without leaving the keyboard.").font(inter(12.5)).color(MUTED));
                    });
                    ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                        if button_sized(ui, ph::X, Btn::Ghost, 34.0, 32.0).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(14.0);
                let modk = mod_label();
                shortcut_group(
                    ui,
                    "Navigation",
                    &[
                        ("Command palette", &[modk, "K"], primary()),
                        ("Switch pages", &[modk, "1-8"], secondary()),
                        ("HUD overlay", &[modk, "Alt", "H"], PINK),
                        ("Shortcuts sheet", &["?"], iris()),
                        ("Close overlay", &["Esc"], SILVER),
                    ],
                );
                ui.add_space(10.0);
                shortcut_group(
                    ui,
                    "Command palette",
                    &[
                        ("Run selected command", &["Enter"], primary()),
                        ("Move selection", &["Up", "Down"], secondary()),
                        ("Dismiss palette", &["Esc"], SILVER),
                    ],
                );
                ui.add_space(10.0);
                ui.label(RichText::new("On macOS use Cmd instead of Ctrl. Shortcuts pause while you are typing in a text field.").font(inter(11.0)).color(DIM));
            });
            overlay_gloss(ui.painter(), out.response.rect, 28);
        });
    if close {
        app.shortcuts_open = false;
    }
}

fn shortcut_group(ui: &mut Ui, title: &str, rows: &[(&str, &[&str], Color32)]) {
    let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
    ui.painter().text(egui::pos2(head.left() + 4.0, head.center().y), Align2::LEFT_CENTER, title.to_uppercase(), inter_med(10.0), DIM);
    ui.add_space(2.0);
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 8))
        .stroke(Stroke::new(1.0, alpha(Color32::WHITE, 0.08)))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
            for (label, keys, accent) in rows {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
                let p = ui.painter();
                if resp.hovered() {
                    p.rect_filled(rect.expand2(Vec2::new(8.0, 0.0)), CornerRadius::same(10), alpha(Color32::WHITE, 0.045));
                }
                p.circle_filled(egui::pos2(rect.left() + 6.0, rect.center().y), 3.0, *accent);
                p.text(egui::pos2(rect.left() + 18.0, rect.center().y), Align2::LEFT_CENTER, *label, inter_med(13.5), TEXT);
                let mut x = rect.right() - 2.0;
                for key in keys.iter().rev() {
                    let w = keycap_width(p, key);
                    let kr = Rect::from_min_size(egui::pos2(x - w, rect.center().y - 11.0), Vec2::new(w, 22.0));
                    paint_keycap(p, kr, key, TEXT, 1.0);
                    x -= w + 5.0;
                }
            }
        });
}
