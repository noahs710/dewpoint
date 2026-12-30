//! Native Rune settings for preview, temporary simulator, and explicit live owners.
use crate::engine_session::SessionMode;
use crate::navigation_model::Overlay;
use crate::palette::Palette;
use crate::settings_view_model::{SettingsView, Toggle, ToggleReceipt};
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, Tx, col, el, row};
fn prose(value: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    label(value, size, weight, color).wrap_anywhere().min_w(0.0)
}
fn card(p: Palette, heading: &'static str) -> El {
    panel(p)
        .padding(16.0)
        .gap(9.0)
        .w_full()
        .min_w(0.)
        .child(label(heading, 11.5, 650.0, MUTED).wrap())
        .child(rule())
}
fn rule() -> El {
    crate::settings_nav::separator()
}
fn action(name: &'static str, p: Palette, enabled: bool) -> El {
    crate::settings_nav::control_surface(
        el().h(32.).px(12.).center()
            .child(label(name, 12., 550., if enabled { TEXT } else { DIM })),
        p, false, enabled,
    ).disabled(!enabled).aria_disabled(!enabled)
}
/// Local navigation only. Opening the picker never scans or pairs a device.
fn picker_button(p: Palette, key: &'static str) -> El {
    action("Open device picker", p, true)
        .key(key)
        .role("button")
        .label("Open device picker")
        .focusable(true)
        .on_press(|s: &mut crate::State| s.overlay(Overlay::DevicePicker))
}
fn history_recovery_notice(result: std::io::Result<()>) -> String {
    match result {
        Ok(()) => "Recovery queued. Restart to merge missing backed-up sessions.".into(),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // Core uses create_new for its restart marker. Another click must
            // not imply an already-queued recovery has failed or overwrite it.
            "A recovery marker already exists. Restart Dewpoint before requesting recovery again.".into()
        }
        Err(e) => format!("Cannot queue recovery: {e}"),
    }
}
fn api_url(model: &SettingsView, reference: bool) -> Option<String> {
    let port = if model.api_running {
        model.api_port
    } else {
        model.confirmed.api_port
    };
    (port != 0).then(|| {
        format!(
            "http://127.0.0.1:{port}{}",
            if reference { "/api/openapi.json" } else { "" }
        )
    })
}
fn copy_api_button(p: Palette, model: &SettingsView, reference: bool) -> El {
    let expected = api_url(model, reference);
    let title = if reference {
        "Copy API reference URL"
    } else {
        "Copy URL"
    };
    let key = if reference {
        "settings-copy-api-reference"
    } else {
        "settings-copy-api-url"
    };
    let enabled = expected.is_some();
    action(title, p, enabled)
        .key(key)
        .role("button")
        .label(title)
        .aria_disabled(!enabled)
        .disabled(!enabled)
        .focusable(enabled)
        .on_press(move |s: &mut crate::State, tx: &mut Tx| {
            let current = SettingsView::from_snapshot(&s.bridge.snapshot());
            let actual = api_url(&current, reference);
            if actual != expected {
                s.action_note =
                    Some("API address changed. Review the current address and copy again.".into());
                return;
            }
            let Some(url) = actual else {
                return;
            };
            tx.copy_then(url, move |s: &mut crate::State, result, _| {
                s.action_note = Some(match result {
                    Ok(()) => {
                        if reference {
                            "API reference URL copied.".into()
                        } else {
                            "Local API URL copied.".into()
                        }
                    }
                    Err(e) => format!("Clipboard copy not confirmed: {e}"),
                });
            });
        })
}
impl crate::State {
    pub(crate) fn settings_toggle_enabled(&self, toggle: Toggle) -> bool {
        toggle != Toggle::ApiEnabled
            && !(matches!(toggle, Toggle::AutoRecord | Toggle::LiveScoring)
                && self.bridge.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta)
            && !self.bridge.is_closed()
            && (self.bridge.owned_mode().is_none()
                || self.bridge.owned_mode() == Some(SessionMode::SimulatorOnly)
                || self.live_launch)
            && !self.service_ui.toggle_feedback.is_pending(toggle)
    }
    pub(crate) fn request_settings_toggle(&mut self, toggle: Toggle, displayed: bool) {
        if !self.settings_toggle_enabled(toggle) {
            return;
        }
        let snapshot = self.bridge.snapshot();
        if matches!(toggle, Toggle::AutoRecord | Toggle::LiveScoring)
            && snapshot.device_family() == dewpoint_core::fields::DeviceFamily::Carta
        {
            self.service_ui.toggle_feedback.denied(toggle, "Setting unavailable for CARTA telemetry.");
            return;
        }
        let model = SettingsView::from_snapshot(&snapshot);
        if model.toggle_value(toggle) != displayed {
            self.service_ui.toggle_feedback.denied(
                toggle,
                "Value changed elsewhere; review the current setting.",
            );
            return;
        }
        let expected = !displayed;
        let Some(op) = model.set_toggle(toggle, expected) else {
            return;
        };
        match self.bridge.dispatch(op) {
            Ok(id) => {
                // Record before refresh: preview can return its receipt synchronously.
                self.service_ui.toggle_feedback.begin(toggle, id, expected);
                self.action_note = None;
                self.last_action = None;
                self.last_tracked = None;
                self.refresh();
            }
            Err(e) => self
                .service_ui
                .toggle_feedback
                .denied(toggle, e.to_string()),
        }
    }
}
fn setting(
    p: Palette,
    glyph: &'static str,
    name: &'static str,
    description: &'static str,
    active: bool,
    action: Option<Toggle>,
    state: &crate::State,
) -> El {
    let receipt = action.and_then(|t| state.service_ui.toggle_feedback.receipt(t));
    let enabled = action.is_some_and(|t| state.settings_toggle_enabled(t));
    let pending = matches!(receipt, Some(ToggleReceipt::Pending { .. }));
    let control = if let Some(t) = action {
        let track = if pending {
            ca(0xfbbf24, 0.44)
        } else if active {
            ca(crate::mix(p.primary, p.base, 0.26), 0.96)
        } else {
            ca(0xffffff, 0.13)
        };
        let thumb = el().key(format!("settings-thumb-{t:?}"))
            .size(16., 16.).radius(8.)
            .fill(ca(0xffffff, 0.99))
            .shadow(1., 2., ca(0x000000, 0.28));
        let rail = row().size(38., 22.).radius(11.).center_y()
            .fill(track)
            .border(1., ca(0xffffff, 0.16))
            .child(el().animated_width(if active { 19. } else { 3. }, rune::Spring::new(0.20, 0.0)))
            .child(thumb);
        let mut switch = el().size(44., 34.).center().radius(10.)
            .key(format!("settings-toggle-{t:?}"))
            .role("switch").label(name).checked(active)
            .aria_disabled(!enabled).disabled(!enabled).focusable(enabled)
            .child(rail);
        if enabled {
            switch = switch.cursor(rune::Cursor::Pointer).press_scale(0.94)
                .hover(ca(p.primary, 0.09))
                .press(ca(p.primary, 0.18))
                .focus_ring(2., 1., ca(p.primary, 0.93))
                .on_press(move |s: &mut crate::State| s.request_settings_toggle(t, active));
        }
        row().center_y().gap(5.)
            .child(label(if active { "On" } else { "Off" }, 11., 500., MUTED).key(format!("settings-switch-value-{t:?}")))
            .child(switch)
    } else {
        label(if active { "Enabled" } else { "Disabled" }, 12., 550., if active { p.primary } else { MUTED })
            .role("status").label(format!("{name} {}", if active { "enabled" } else { "disabled" }))
    };
    let feedback = match receipt {
        Some(ToggleReceipt::Pending { expected, .. }) => Some((
            format!("Saving {}...", if *expected { "On" } else { "Off" }),
            0xfbbf24,
        )),
        Some(ToggleReceipt::Confirmed { expected }) if *expected == active => {
            Some(("Saved".to_owned(), p.primary))
        }
        Some(ToggleReceipt::Confirmed { .. }) => {
            Some(("Changed since confirmation".to_owned(), 0xfbbf24))
        }
        Some(ToggleReceipt::Preview) => Some(("Preview only · unchanged".to_owned(), DIM)),
        Some(ToggleReceipt::Denied(reason)) => Some((format!("Not saved: {reason}"), 0xf87171)),
        Some(ToggleReceipt::Unconfirmed) => Some((
            "Not confirmed · review current setting".to_owned(),
            0xfbbf24,
        )),
        None if action.is_none() => Some(("Read only".to_owned(), DIM)),
        None => None,
    };
    let mut copy = col()
        .gap(2.0)
        .grow(1.0)
        .min_w(0.0)
        .child(label(name, 13.5, 600.0, TEXT).wrap().min_w(0.0))
        .child(label(description, 11.5, 400.0, MUTED).wrap().min_w(0.0));
    if let Some((note, color)) = feedback {
        copy = copy.child(
            prose(note, 10.5, 550.0, color)
                .key(action.map_or_else(
                    || format!("settings-feedback-readonly-{name}"),
                    |t| format!("settings-feedback-{t:?}"),
                ))
                .role("status"),
        );
    }
    row()
        .gap(10.0)
        .center_y()
        .w_full()
        .min_w(0.)
        .py(3.)
        .child(tile(glyph, MUTED, 26.0))
        .child(copy)
        .child(control)
}
// Core DeviceInfo stores some unavailable/failed reads as zero or None. Preserve
// snapshot values without claiming those sentinel values are verified hardware facts.
fn snapshot_device_rows(snap: &Snapshot) -> Vec<(&'static str, String)> {
    let nonempty = |value: &str| {
        if value.trim().is_empty() {
            "Unavailable".into()
        } else {
            value.to_owned()
        }
    };
    if let Some(c) = snap.carta.as_ref() {
        let monitor = if !c.connected {
            "Disconnected"
        } else if c.stale {
            "Status paused"
        } else if c.sample.is_none() {
            "Waiting for status"
        } else {
            "Live · telemetry monitor"
        };
        let mut rows: Vec<(&'static str, String)> = vec![
            ("Device", nonempty(&c.name)),
            ("Advertised model hint", c.model_hint.as_deref().filter(|m| !m.trim().is_empty())
                .map(|m| format!("{m} (not verified)")).unwrap_or_else(|| "Not identified".into())),
            ("Monitor", monitor.into()),
            ("Clock sync", "UTC clock sync attempted on connect; result not reported".into()),
        ];
        let fresh = c.connected && !c.stale;
        if let Some(v) = c.sample.as_ref().filter(|_| fresh) {
            rows.push(("Battery", format!("{} · {}", v.battery_display(), v.charging_label())));
            rows.push(("Reported setting", v.reported_setting_f().map(|f|format!("{f:.0} °F")).unwrap_or_else(||"Unavailable".into())));
            rows.push(("Chamber temperature", v.current_temp_f.filter(|t| t.is_finite())
                .map(|t| format!("{t:.0} °F")).unwrap_or_else(|| "Unavailable".into())));
            rows.push(("Selection", v.preset_label()));
            rows.push(("Remaining", format!("{}:{:02}", v.remaining_s / 60, v.remaining_s % 60)));
            rows.push(("Atomizer", if v.atomizer_present { "Attached" } else { "Absent" }.into()));
            rows.push(("Reading age", format!("{} ms", v.age_ms)));
        } else {
            for name in ["Battery", "Reported setting", "Chamber temperature", "Selection", "Remaining", "Atomizer"] {
                rows.push((name, "Unavailable".into()));
            }
        }
        return rows;
    }
    let family = snap.device_family();
    let Some(dev) = snap.device.as_ref().filter(|_| snap.connection.status == ConnStatus::Connected) else {
        return vec![
            ("Last connected device", family.label().into()),
            ("Status", "Not connected".into()),
        ];
    };
    let counter = |value: u32| {
        if value == 0 {
            "0 / not reported".into()
        } else {
            value.to_string()
        }
    };
    let duration = |value: f64| {
        if !value.is_finite() || value < 0.0 || value >= u64::MAX as f64 {
            return "Unavailable".into();
        }
        // Exact zero is the core default sentinel; this is not computed float equality.
        if value == 0.0 {
            return "0 / not reported".into();
        }
        // Display only: intentionally truncate validated finite seconds to whole seconds.
        let seconds = value as u64;
        let d = seconds / 86_400;
        let h = (seconds % 86_400) / 3_600;
        let m = (seconds % 3_600) / 60;
        let sec = seconds % 60;
        if d > 0 {
            format!("{d}d {h}h {m:02}m {sec:02}s")
        } else if h > 0 {
            format!("{h}h {m:02}m {sec:02}s")
        } else {
            format!("{m}m {sec:02}s")
        }
    };
    let percentage = |value: u8| {
        if value == 0 {
            "0 / not reported".into()
        } else if value <= 100 {
            format!("{value}%")
        } else {
            "Unavailable".into()
        }
    };
    let battery = if snap.live.updated_ms != 0
        && !snap.live.stale
        && snap.live.battery_pct.is_finite()
        && (0.0..=100.0).contains(&snap.live.battery_pct)
    {
        format!("{:.0}%", snap.live.battery_pct)
    } else {
        "Unavailable".into()
    };
    let mut rows = vec![
        ("Device family", dev.family.label().to_string()),
        ("Identity evidence", if dev.is_demo { "Simulator; no physical identity" }
            else { "Protocol family; exact marketed model not verified" }.into()),
        ("Chamber", dev.chamber.label().to_owned()),
        ("Device name", nonempty(&dev.device_name)),
        ("Serial", nonempty(&dev.serial)),
        ("Bluetooth MAC", nonempty(&dev.mac)),
        ("Hardware rev", counter(dev.hardware)),
        (
            "Protocol API",
            if dev.fw_api == 0 {
                "0 / not reported".into()
            } else {
                format!("{} (series {})", dev.fw_api, dev.fw_api >> 16)
            },
        ),
        ("Uptime", duration(dev.uptime_s)),
        ("Lifetime dabs", counter(dev.dabs_total)),
        ("Heat cycles", counter(dev.odom_cycles)),
        ("Odometer time", duration(dev.odom_time_s)),
        ("Battery", battery),
        ("Max charge", percentage(dev.max_soc)),
        ("Low battery warning", percentage(dev.low_batt_warn)),
    ];
    // The shared registry includes a ready-slot leaf for both families,
    // but only Peak Pro ready mode is established in this UI. Do not present
    // Proxy's cached value as a verified functional feature.
    if dev.family == dewpoint_core::fields::Family::Peak {
        rows.push((
            "Ready mode",
            match dev.ready_mode {
                Some(slot @ 0..=3) => format!("Slot {}", slot + 1),
                Some(_) => "Unavailable".into(),
                None => "Off / not reported".into(),
            },
        ));
    }
    rows
}

fn device_details(snap: &Snapshot, advanced: bool) -> Option<El> {
    // Keep safety/status facts visible. Hardware identifiers and lifetime
    // counters are still accessible on demand without crowding General.
    let rows: Vec<_> = snapshot_device_rows(snap).into_iter()
        .filter(|(name, _)| {
            let technical = matches!(*name, "Serial" | "Bluetooth MAC" | "Hardware rev" |
                "Protocol API" | "Uptime" | "Lifetime dabs" | "Heat cycles" | "Odometer time");
            technical == advanced
        }).collect();
    if rows.is_empty() {
        return None;
    }
    let mut details = col()
        .key(if advanced { "settings-device-technical" } else { "settings-device-information" })
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .child(rule())
        .help("Uses the most recent device readings.");
    for (name, value) in rows {
        details = details.child(
            row()
                .gap(8.0)
                .w_full()
                .min_w(0.0)
                .center_y()
                .child(label(name, 11.5, 400.0, MUTED).grow(1.0).min_w(0.0).wrap())
                .child(
                    mono(value, 11.0, TEXT)
                        .key(format!("settings-device-value-{name}"))
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    Some(details)
}

pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &SettingsView,
    owned_storage: bool,
    can_delete: bool,
    state: &crate::State,
    width: f32,
) -> El {
    use crate::{
        experience::{chip, choice},
        settings_nav::{self, API, DIAGNOSTICS, HUD, VOICE},
    };
    let x = &state.experience;
    let form_width = settings_nav::content_width(width, x.section, p.arrangement == 1);
    let mut page = col().w_full().min_w(0.).gap(12.);
    if let Some(warning) = snap.activity.iter().find(|e| e.kind == "storage") {
        page = page.child(
            prose(&warning.message, 12., 550., 0xffbd71)
                .key("settings-storage-warning")
                .role("status"),
        );
    }
    if !x.note.is_empty() {
        page = page.child(prose(&x.note, 12., 500., p.secondary).role("status"));
    }
    let shell = |body| settings_nav::shell(p, state, width, page.child(body));
    match x.section {
        Some(HUD) => return shell(crate::experience::personalize(p, state, snap)),
        Some(3) => return shell(col().w_full().min_w(0.).gap(12.)
            .child(card(p, "PERSONAL PREFERENCES").key("settings-tool-3")
                .child(crate::intelligence::preferences(p, x)))
            .child(col().w_full().min_w(0.).key("flow-progress-v2")
                .child(crate::bound_pages::progress::view(p, state, snap, form_width, true)))),
        Some(0..=2) | Some(4) => {
            let mut tools = card(
                p,
                [
                    "SESSION COACH & DISPLAY",
                    "SESSION CARDS & RATINGS",
                    "PROFILES & THEMES",
                    "PROGRESS",
                    "DEVICE CARE",
                ][x.section.unwrap_or(0)],
            );
            match x.section {
                Some(0) => {
                    tools = tools.child(choice(p, x, "coach", "Voice coach (automatic prompts)", &["Off", "On"]))
                }
                Some(4) => tools = tools.child(crate::experience::health_panel(p, x, snap)),
                _ => {}
            }
            return shell(
                tools
                    .key(format!("settings-tool-{}", x.section.unwrap_or_default()))
                    .child(crate::flow::flow_panel(p, state)),
            );
        }
        _ => {}
    }
    let live = state.live_launch
        && state.bridge.owned_mode() == Some(SessionMode::CallerOwnedStore)
        && !state.bridge.is_closed();
    let simulated =
        state.bridge.owned_mode() == Some(SessionMode::SimulatorOnly) && !state.bridge.is_closed();
    if x.section == Some(DIAGNOSTICS) {
        return shell(crate::connect_diagnostics::view(p, snap, &state.connect_diagnostics, live));
    }
    let (status, status_color) = match snap.connection.status {
        ConnStatus::Disconnected => ("Disconnected", DIM),
        ConnStatus::Connecting => ("Connecting", p.primary),
        ConnStatus::Connected => ("Connected", p.primary),
        ConnStatus::Error => ("Error", 0xf87171),
    };
    let family = snap.device_family();
    let carta_family = family == dewpoint_core::fields::DeviceFamily::Carta;
    if x.section.is_none() {
        let (device_title, detail): (String, String) = if let Some(c) = &snap.carta {
            (
                if c.name.trim().is_empty() {
                    "CARTA".into()
                } else {
                    c.name.clone()
                },
                match (c.connected, c.stale, c.sample.is_some()) {
                    (false, _, _) => "CARTA · monitor disconnected",
                    (_, true, _) => "CARTA · monitor only · status paused",
                    (_, _, false) => "CARTA · monitor only · waiting for status",
                    _ => "CARTA · Bluetooth LE · monitor only",
                }
                .into(),
            )
        } else if let Some(d) = snap.device.as_ref().filter(|_| snap.connection.status==ConnStatus::Connected) {
            (
                if d.name.trim().is_empty() {
                    d.family.label().into()
                } else {
                    d.name.clone()
                },
                format!("{} · {} · firmware {}", d.family.label(),
                    if live && !d.is_demo { "Lorax family verified" }
                    else if d.is_demo || simulated { "Simulator" } else { "Preview" },
                    if d.fw.trim().is_empty() { "not reported" } else { &d.fw }),
            )
        } else if family == dewpoint_core::fields::DeviceFamily::Carta {
            (
                "CARTA not connected".into(),
                if live {
                    "Last connected: CARTA · open the device picker and choose Monitor.".into()
                } else {
                    "Last connected: CARTA · telemetry monitor.".into()
                },
            )
        } else if family == dewpoint_core::fields::DeviceFamily::Proxy {
            (
                "No Proxy connected".into(),
                if live {
                    "Select Open device picker, then Scan to find your Proxy.".into()
                } else if simulated {
                    "Open the device picker to choose an in-memory simulator.".into()
                } else {
                    "Preview: Proxy settings and wording · no hardware.".into()
                },
            )
        } else {
            (
                "No Peak Pro connected".into(),
                if live {
                    "Select Open device picker, then Scan to find your Peak Pro.".into()
                } else if simulated {
                    "Open the device picker to choose an in-memory simulator.".into()
                } else {
                    "Preview: open the device picker to inspect available controls.".into()
                },
            )
        };
        let mut device = card(p, "BLUETOOTH & DEVICES")
            .child(
                row()
                    .gap(10.0)
                    .center_y()
                    .child(tile("◉", p.primary, 40.0))
                    .child(
                        col()
                            .grow(1.0)
                            .gap(3.0)
                            .min_w(0.0)
                            .child(label(device_title, 15.0, 600.0, TEXT).wrap().min_w(0.0))
                            .child(label(detail, 12.0, 400.0, MUTED).wrap().min_w(0.0)),
                    )
                    .child(pill(
                        if live || simulated {
                            status.to_owned()
                        } else {
                            format!("Snapshot: {status}")
                        },
                        status_color,
                    )),
            )
            .child(picker_button(p, "settings-device-picker"))
            .child(setting(p,"\u{E0DA}","Remember device","Reconnect on startup.",
                model.confirmed.startup_device.is_some(),None,state));
        if let Some(details) = device_details(snap, false) {
            device = device.child(details);
        }
        if let Some(technical) = device_details(snap, true) {
            device = device.child(settings_nav::disclosure(p, state, "device-details",
                "Technical device information",
                "Serial number, protocol, hardware and lifetime counters", || technical));
        }
        let mut safety = if carta_family {
            card(p, "MONITOR & APP")
            .child(prose("CARTA exposes telemetry-only controls. BLE subscription and the UTC clock-sync handshake may send transport setup writes; Dewpoint does not control heating, change profiles or device settings, provide a thermal cutoff or governor, record CARTA sessions, or calculate live scores.", 11.0, 400.0, DIM))
        } else {
            card(p, "SESSION & APP PREFERENCES")
                .child(prose(
                    "Supervise every session. Use Stop if a reading looks wrong.",
                    11.0,
                    400.0,
                    DIM,
                ))
                .child(setting(
                    p,
                    "\u{E1A0}",
                    "Auto-record sessions",
                    "Save temperature traces and scores to History.",
                    model.toggle_value(Toggle::AutoRecord),
                    Some(Toggle::AutoRecord),
                    state,
                ))
                .child(rule())
                .child(setting(
                    p,
                    "\u{E156}",
                    "Live scoring overlay",
                    "Show how the score changes during a session.",
                    model.toggle_value(Toggle::LiveScoring),
                    Some(Toggle::LiveScoring),
                    state,
                ))
                .child(rule())
        };
        // Notifications and tray behavior are application preferences, not
        // device controls; retain them regardless of the active device family.
        safety = safety
        .child(setting(
            p, "\u{E67E}", "Celebrate unlocks",
            if carta_family { "Global app preference; CARTA monitoring does not generate session achievements." } else { "Show results and new achievements." },
            model.toggle_value(Toggle::NotifyUnlocks), Some(Toggle::NotifyUnlocks), state,
        ))
        .child(rule())
        .child(setting(
            p, "\u{E64C}", "Minimize to tray when closed", "Keep Dewpoint connected in the background.",
            model.toggle_value(Toggle::MinimizeToTray), Some(Toggle::MinimizeToTray), state,
        ));
        let startup = {
            use dewpoint_rune_preview::windows_startup::Status;
            let (detail, button, enabled, target) = match &state.windows_startup {
                Some(Ok(Status::Enabled)) => (
                    "Registered for this Windows user".to_owned(),
                    "On",
                    true,
                    false,
                ),
                Some(Ok(Status::Disabled)) => (
                    "Not registered for this Windows user".to_owned(),
                    "Off",
                    true,
                    true,
                ),
                Some(Ok(Status::OtherCommand)) => (
                    "A different Dewpoint installation is registered.".to_owned(),
                    "Use this copy",
                    true,
                    true,
                ),
                Some(Ok(Status::Isolated)) => ("Windows startup is unavailable in isolated or custom-data launches. Use your normal installation.".to_owned(), "Unavailable", false, false),
                Some(Err(error)) => (error.clone(), "Retry status", true, false),
                None => (
                    "Available in the live Windows application.".to_owned(),
                    "Unavailable",
                    false,
                    false,
                ),
            };
            let retry = matches!(state.windows_startup, Some(Err(_)));
            card(p, "APPLICATION")
            .child(row().w_full().min_w(0.).center_y().gap(12.)
                .child(col().grow(1.).min_w(0.).gap(3.)
                    .child(prose("Open with Windows", 13., 600., TEXT))
                    .child(prose(detail, 12., 400., MUTED)))
                .child(action(button, p, enabled)
                .key("windows-startup-toggle")
                .role("button")
                .focusable(enabled)
                .on_press(move |s: &mut crate::State| {
                    if retry { s.refresh_windows_startup(); }
                    else if enabled { s.set_windows_startup(target); }
                })))
            .child(prose("Registers this copy of Dewpoint. Windows Startup Apps may separately disable it.", 11.0, 400.0, DIM))
        };
        let body = if width >= 1160. && p.arrangement != 1 {
            let w = (form_width - 12.) / 2.;
            row()
                .gap(12.)
                .w_full()
                .child(col().w(w).gap(12.).child(safety).child(startup))
                .child(col().w(w).gap(12.).child(device))
        } else {
            col()
                .w_full()
                .gap(12.)
                .child(safety)
                .child(startup)
                .child(device)
        };
        return shell(body);
    }
    if x.section == Some(5) {
        let storage = card(p, "DATA & STORAGE")
        .child(prose(
            if carta_family { "Local app data and history saved from supported recording devices; CARTA is telemetry only." } else { "Local session history, settings and stored profiles" },
            12.5,
            400.0,
            MUTED,
        ))
        .child(
            row()
                .gap(6.0)
                .flex_wrap()
                .child(
                    action("Export data", p, owned_storage)
                        .key("export-owned-data")
                        .role("button")
                        .disabled(!owned_storage)
                        .focusable(owned_storage)
                        .on_press(|s: &mut crate::State, tx: &mut rune::Tx| {
                            s.request_history_export(tx)
                        }),
                )
                .child(
                    action("Clear session history", p, can_delete)
                        .key("history-clear")
                        .role("button")
                        .disabled(!can_delete)
                        .focusable(can_delete)
                        .on_press(|s: &mut crate::State| s.request_history_confirmation(true)),
                ),
        );
        let recover = action("Recover sessions on restart", p, live)
            .key("settings-recover-history")
            .role("button")
            .label("Recover sessions on restart")
            .focusable(live)
            .on_press(|s: &mut crate::State| {
                if s.live_launch && s.can_curve_persist() {
                    s.experience.note = history_recovery_notice(
                        dewpoint_core::store::Store::request_history_recovery(
                            &dewpoint_core::store::default_store_path(),
                        ),
                    );
                }
            });
        return shell(
            storage
                .child(recover)
                .child(prose(
                    "Recovery merges missing sessions from the previous history file.",
                    12.,
                    400.,
                    MUTED,
                ))
                .child(crate::flow::flow_panel(p, state)),
        );
    }
    if x.section == Some(API) {
        let api = card(p, "REST API SERVER")
            .child(pill(
                if model.api_running && live {
                    "Running"
                } else if model.api_running {
                    "Snapshot reports running"
                } else {
                    "Offline"
                },
                if model.api_running { p.primary } else { DIM },
            ))
            .child(mono(
                api_url(model, false).unwrap_or_else(|| "No valid local API URL".into()),
                13.0,
                MUTED,
            ))
            .child(rule())
            .child(setting(
                p,
                "◉",
                "Saved API preference",
                "Saved choice does not start the service automatically.",
                model.toggle_value(Toggle::ApiEnabled),
                None,
                state,
            ))
            .child(crate::service_controls::api_controls(p, state))
            .child(crate::service_controls::api_port_editor(p, state, snap))
            .child(
                row()
                    .gap(6.0)
                    .child(copy_api_button(p, model, false))
                    .child(copy_api_button(p, model, true)),
            );
        let api = api.child(prose(if model.api_running {"Copying an address never opens a browser or calls the service. The reference is the local OpenAPI JSON endpoint."}else{"Configured address only; the API must be explicitly started before it serves the reference."},11.0,400.0,DIM));
        return shell(api.key("section-api"));
    }
    debug_assert_eq!(x.section, Some(VOICE));
    let mut tabs=row().gap(2.).flex_wrap().w_full().min_w(0.).padding(3.).radius(10.).fill(ca(0x000000,0.22));
    for (i,key,title) in [(0,"input","Hands-Free"),(3,"guide","Guide"),(1,"replies","Spoken replies"),(2,"ai","Local AI")]{
        let active=x.voice_panel==i;
        tabs=tabs.child(chip(p,title).key(format!("voice-tab-{key}")).checked(active)
            .fill(ca(if active{0xffffff}else{p.tint},if active{0.15}else{0.}))
            .border(1.,ca(0xffffff,if active{0.20}else{0.}))
            .on_press(move |s:&mut crate::State,tx:&mut rune::Tx|crate::settings_nav::voice_tab(s,i,tx)));
    }
    let content=match x.voice_panel{
        1=>crate::experience::speech_preferences(p,state).key("voice-replies"),
        2=>crate::ai_controls::view(p,state),
        3=>crate::service_controls::hands_free::guide(p,state),
        _=>crate::service_controls::voice_controls(p,state)
    };
    let voice=panel(p).w_full().min_w(0.).padding(16.).gap(12.).child(tabs).child(rule()).child(content);
    shell(voice.key("section-voice"))
}

#[cfg(test)]
mod interaction_tests {
    use crate::core_bridge::ActionOutcome;
    use crate::{State, view};
    use rune::Runtime;
    #[test]
    fn device_information_represents_snapshot_and_unknown_values_read_only() {
        use dewpoint_core::snapshot::{ConnStatus, DeviceInfo, Snapshot};
        let mut snap = Snapshot::default();
        let offline = super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(offline["Last connected device"], "Peak Pro");
        assert_eq!(offline["Status"], "Not connected");
        snap.connection.status = ConnStatus::Connected;
        snap.device = Some(DeviceInfo {
            serial: "SyntheticSerial".into(),
            mac: "SyntheticMAC".into(),
            device_name: "SyntheticName".into(),
            hardware: 7,
            fw_api: 0x10003,
            uptime_s: 86_461.0,
            dabs_total: 24,
            odom_cycles: 30,
            odom_time_s: 61.0,
            max_soc: 95,
            low_batt_warn: 15,
            ready_mode: Some(2),
            ..Default::default()
        });
        snap.live.updated_ms = 1;
        snap.live.battery_pct = 42.0;
        let rows = super::snapshot_device_rows(&snap)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(rows["Serial"], "SyntheticSerial");
        assert_eq!(rows["Bluetooth MAC"], "SyntheticMAC");
        assert_eq!(rows["Device family"], "Peak Pro");
        assert!(rows["Identity evidence"].contains("exact marketed model not verified"));
        assert_eq!(rows["Device name"], "SyntheticName");
        assert_eq!(rows["Hardware rev"], "7");
        assert_eq!(rows["Protocol API"], "65539 (series 1)");
        assert_eq!(rows["Uptime"], "1d 0h 01m 01s");
        assert_eq!(rows["Odometer time"], "1m 01s");
        assert_eq!(rows["Lifetime dabs"], "24");
        assert_eq!(rows["Heat cycles"], "30");
        assert_eq!(rows["Battery"], "42%");
        assert_eq!(rows["Max charge"], "95%");
        assert_eq!(rows["Low battery warning"], "15%");
        assert_eq!(rows["Ready mode"], "Slot 3");

        let before = snap.clone();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(6);
        let mut rt = Runtime::new(state, view, (1440., 1400.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.find("settings-device-information").is_some());
        assert!(rt.find("settings-device-value-Serial").is_none());
        rt.click("settings-disclosure-device-details");
        rt.frame(0.);
        assert!(rt.find("settings-device-value-Serial").is_some());
        assert_eq!(*rt.state.bridge.snapshot(), before);
        assert_eq!(rt.state.bridge.pending_count(), 0);

        let dev = snap.device.as_mut().unwrap();
        dev.serial.clear();
        dev.hardware = 0;
        dev.uptime_s = f64::NAN;
        dev.odom_time_s = f64::MAX;
        dev.max_soc = 255;
        dev.ready_mode = None;
        snap.live.stale = true;
        let rows = super::snapshot_device_rows(&snap)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(rows["Serial"], "Unavailable");
        assert_eq!(rows["Hardware rev"], "0 / not reported");
        assert_eq!(rows["Uptime"], "Unavailable");
        assert_eq!(rows["Odometer time"], "Unavailable");
        assert_eq!(rows["Battery"], "Unavailable");
        assert_eq!(rows["Max charge"], "Unavailable");
        assert_eq!(rows["Ready mode"], "Off / not reported");
        snap.carta = Some(dewpoint_core::snapshot::CartaPreviewInfo {
            name: "Synthetic CARTA".into(),
            model_hint: None,
            connected: true,
            stale: false,
            sample: None,
        });
        let carta_rows = super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(carta_rows["Device"], "Synthetic CARTA");
        assert_eq!(carta_rows["Advertised model hint"], "Not identified");
        assert_eq!(carta_rows["Monitor"], "Waiting for status");
        assert_eq!(carta_rows["Reported setting"], "Unavailable");
        assert!(carta_rows["Clock sync"].contains("result not reported"));
        snap.carta.as_mut().unwrap().model_hint=Some("S3BL".into());
        let hinted=super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_,_>>();
        assert_eq!(hinted["Advertised model hint"],"S3BL (not verified)");
        let fixture = crate::synthetic_fixture();
        snap.carta = fixture.carta;
        for (level, expected) in [(Some(0), "0%"), (Some(100), "100%"), (None, "Unavailable"), (Some(101), "Unavailable"), (Some(255), "Unavailable")] {
            snap.carta.as_mut().unwrap().sample.as_mut().unwrap().battery_percent = level;
            let rows = super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_, _>>();
            assert!(rows["Battery"].starts_with(expected));
            assert_eq!(rows["Selection"], "Preset 1");
        }
        let v=snap.carta.as_mut().unwrap().sample.as_mut().unwrap();
        v.charging=None;v.reported_setting_f=None;v.selection=dewpoint_core::snapshot::CartaSelection::Standby;v.preset=None;
        let rows=super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_,_>>();
        assert!(rows["Battery"].contains("Charge status unavailable"));
        assert_eq!(rows["Reported setting"],"Unavailable");
        assert_eq!(rows["Selection"],"Standby");
        snap.carta = None;
        snap.connection.status = ConnStatus::Disconnected;
        let offline = super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(offline["Last connected device"], "Peak Pro");
        assert_eq!(offline.len(), 2);

        // Proxy connected: family row is Proxy and the Peak-only Ready mode row is absent.
        snap.device.as_mut().unwrap().family = dewpoint_core::fields::Family::Proxy;
        snap.connection.status = ConnStatus::Connected;
        let proxy_rows = super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(proxy_rows["Device family"], "Proxy");
        assert!(!proxy_rows.contains_key("Ready mode"));
        // Disconnected uses the remembered family label for each family.
        snap.device = None;
        snap.connection.status = ConnStatus::Disconnected;
        for (family, expected) in [
            (dewpoint_core::fields::DeviceFamily::Peak, "Peak Pro"),
            (dewpoint_core::fields::DeviceFamily::Proxy, "Proxy"),
            (dewpoint_core::fields::DeviceFamily::Carta, "CARTA"),
        ] {
            snap.settings.last_device_family = family;
            let rows = super::snapshot_device_rows(&snap).into_iter().collect::<std::collections::BTreeMap<_, _>>();
            assert_eq!(rows["Last connected device"], expected);
            assert_eq!(rows["Status"], "Not connected");
        }
    }
    #[test]
    fn settings_picker_buttons_open_local_overlay_without_scan() {
        use crate::navigation_model::Overlay;
        let mut state = State::default();
        state.page(6);
        let before = state.bridge.snapshot();
        let mut rt = Runtime::new(state, view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.click("settings-device-picker");
        assert_eq!(rt.state.navigation.overlay, Overlay::DevicePicker);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
        rt.update(|s, _| s.overlay(Overlay::None));
        rt.frame(0.0);
        assert!(rt.find("settings-bluetooth-picker").is_none());
        rt.click("open-device-picker");
        assert_eq!(rt.state.navigation.overlay, Overlay::DevicePicker);
        assert_eq!(*rt.state.bridge.snapshot(), *before);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
    }
    #[test]
    fn settings_copy_urls_use_local_toolkit_receipt_without_network() {
        let mut state = State::default();
        state.page(6);
        let before = state.bridge.snapshot();
        let configured = before.settings.api_port;
        let mut rt = Runtime::new(state, view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.click("nav-api");
        rt.click("settings-copy-api-url");
        let write = rt.take_copy_request().expect("local clipboard request");
        assert_eq!(&*write, format!("http://127.0.0.1:{configured}"));
        assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
        rt.frame(0.0);
        assert_eq!(
            rt.state.action_note.as_deref(),
            Some("Local API URL copied.")
        );
        rt.click("settings-copy-api-reference");
        let write = rt.take_copy_request().expect("reference clipboard request");
        assert_eq!(
            &*write,
            format!("http://127.0.0.1:{configured}/api/openapi.json")
        );
        assert!(rt.complete_copy(write.id().unwrap(), Ok(())));
        rt.frame(0.0);
        assert_eq!(
            rt.state.action_note.as_deref(),
            Some("API reference URL copied.")
        );
        assert_eq!(*rt.state.bridge.snapshot(), *before);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
        assert!(rt.state.service_ui.status.is_none());
        rt.click("nav-voice");
        rt.click("service-mic-enumerate");
        assert!(rt.state.service_ui.status.is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.take_copy_request().is_none());
    }
    #[test]
    fn url_presentation_uses_running_or_configured_port_and_rejects_zero() {
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        snap.settings.api_port = 8170;
        snap.api.port = 8199;
        snap.api.running = false;
        let m = crate::settings_view_model::SettingsView::from_snapshot(&snap);
        assert_eq!(
            super::api_url(&m, false).as_deref(),
            Some("http://127.0.0.1:8170")
        );
        snap.api.running = true;
        let m = crate::settings_view_model::SettingsView::from_snapshot(&snap);
        assert_eq!(
            super::api_url(&m, true).as_deref(),
            Some("http://127.0.0.1:8199/api/openapi.json")
        );
        snap.api.port = 0;
        assert!(
            super::api_url(
                &crate::settings_view_model::SettingsView::from_snapshot(&snap),
                false
            )
            .is_none()
        );
    }
    #[test]
    fn actual_rune_settings_switch_confirms_owned_roundtrip_and_rejects_stale_click() {
        use crate::settings_view_model::{Toggle, ToggleReceipt};
        use std::time::{Duration, Instant};
        let session =
            crate::engine_session::EngineSession::temporary_in_memory().expect("isolated engine");
        let (mut state, owner) = State::from_owned_session(session);
        state.page(6);
        let initial = state.bridge.snapshot().settings.auto_record;
        let mut rt = Runtime::new(state, view, (1440., 1100.), rune::Env::new(true, 1.));
        for expected in [!initial, initial] {
            rt.frame(0.0);
            rt.click("settings-toggle-AutoRecord");
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                rt.update(|s, _| {
                    s.refresh();
                });
                rt.frame(0.0);
                if rt
                    .state
                    .service_ui
                    .toggle_feedback
                    .receipt(Toggle::AutoRecord)
                    == Some(&ToggleReceipt::Confirmed { expected })
                {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "toggle receipt {:?}",
                    rt.state
                        .service_ui
                        .toggle_feedback
                        .receipt(Toggle::AutoRecord)
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(rt.state.bridge.snapshot().settings.auto_record, expected);
            assert!(rt.find("settings-feedback-AutoRecord").is_some());
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
        rt.update(|s, _| s.request_settings_toggle(Toggle::AutoRecord, !initial));
        rt.frame(0.0);
        assert!(matches!(
            rt.state
                .service_ui
                .toggle_feedback
                .receipt(Toggle::AutoRecord),
            Some(ToggleReceipt::Denied(_))
        ));
        assert_eq!(rt.state.bridge.snapshot().settings.auto_record, initial);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(!rt.state.bridge.snapshot().api.running);
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        assert!(rt.state.bridge.snapshot().device.is_none());
        drop(rt);
        let _ = owner
            .shutdown(Duration::from_secs(3))
            .expect("isolated owner shutdown");
    }
    #[test]
    fn general_switches_show_explicit_values_beside_compact_targets() {
        for size in [(720.,650.),(1440.,900.)] {
            let mut state=State::default();state.page(6);
            let active=state.bridge.snapshot().settings.notify_unlocks;
            let mut rt=Runtime::new(state,view,size,rune::Env::new(true,1.));rt.frame(0.);
            let e=rt.elements();
            let value=e.iter().find(|e|e.key.as_deref()==Some("settings-switch-value-NotifyUnlocks")).unwrap();
            let toggle=e.iter().find(|e|e.key.as_deref()==Some("settings-toggle-NotifyUnlocks")).unwrap();
            assert_eq!(value.text.as_deref(),Some(if active {"On"}else{"Off"}));
            assert!(value.rect[0]+value.rect[2]<=toggle.rect[0]+1.);
            assert!(toggle.rect[2]>=44. && toggle.rect[3]>=32.);
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn actual_rune_switch_records_preview_without_optimistic_state_mutation() {
        let mut state = State::default();
        state.page(6);
        let before = state.bridge.snapshot().settings.notify_unlocks;
        let mut rt = Runtime::new(state, view, (1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        let (x, y) = rt
            .find("settings-toggle-NotifyUnlocks")
            .expect("visible settings toggle");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.bridge.snapshot().settings.notify_unlocks, before);
        assert_eq!(
            rt.state
                .service_ui
                .toggle_feedback
                .receipt(crate::settings_view_model::Toggle::NotifyUnlocks),
            Some(&crate::settings_view_model::ToggleReceipt::Preview)
        );
        assert!(rt.find("settings-feedback-NotifyUnlocks").is_some());
        assert_eq!(
            rt.state.last_action.as_ref().map(|r| r.outcome.clone()),
            Some(Ok(ActionOutcome::PreviewRecorded))
        );
    }
}

#[cfg(test)]
mod family_language_tests {
    use super::*;
    use crate::{State, view};
    use dewpoint_core::fields::DeviceFamily;
    use rune::Runtime;

    fn render(snap: Snapshot) -> (Runtime<State>, String) {
        let mut state = State::from_preview_snapshot(snap);
        state.page(6);
        let mut rt = Runtime::new(state, view, (1440., 1500.), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        let t = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" | ");
        (rt, t)
    }

    #[test]
    fn settings_page_follows_connected_or_remembered_family() {
        // CARTA: only CARTA rows, no Puffco wording or controls.
        let (rt, t) = render(crate::synthetic_fixture());
        let low = t.to_ascii_lowercase();
        assert!(t.contains("Reported setting") && t.contains("480 °F"), "{t}");
        assert!(t.contains("Clock sync") && t.contains("Preset 1"), "{t}");
        assert!(t.contains("Battery") && t.contains("73% · Not charging"), "{t}");
        assert!(rt.find("settings-device-value-Reported setting").is_some());
        assert!(rt.find("settings-device-value-Clock sync").is_some());
        assert!(!low.contains("puffco"), "{t}");
        assert!(!t.contains("Ready mode") && !t.contains("Peak Pro") && !t.contains("Proxy"), "{t}");
        assert!(t.contains("MONITOR & APP") && t.contains("does not control heating"), "{t}");
        assert!(!t.contains("Auto-record sessions") && !t.contains("Live scoring overlay"), "{t}");
        assert!(t.contains("Celebrate unlocks") && t.contains("Minimize to tray"), "{t}");

        // Disconnected remembered family: each family keeps its own language and rows.
        for (family, title, expect_row) in [
            (DeviceFamily::Peak, "No Peak Pro connected", "Peak Pro"),
            (DeviceFamily::Proxy, "No Proxy connected", "Proxy"),
            (DeviceFamily::Carta, "CARTA not connected", "CARTA"),
        ] {
            let mut snap = Snapshot::default();
            snap.settings.last_device_family = family;
            let (rt, t) = render(snap);
            assert!(t.contains(title), "{family:?}: {t}");
            assert!(t.contains("Last connected device") && rt.find("settings-device-value-Last connected device").is_some(), "{family:?}: {t}");
            let rows = super::snapshot_device_rows(&rt.state.bridge.snapshot());
            assert!(rows.iter().any(|(_, v)| v == expect_row), "{family:?}: {rows:?}");
            match family {
                DeviceFamily::Carta => {
                    assert!(!t.to_ascii_lowercase().contains("puffco"), "{t}");
                    assert!(!t.contains("Auto-record sessions") && !t.contains("Live scoring overlay"), "{t}");
                    assert!(t.contains("MONITOR & APP"), "{t}");
                }
                _ => {
                    assert!(!t.to_ascii_lowercase().contains("carta"), "{t}");
                    assert!(t.contains("Auto-record sessions") && t.contains("Live scoring overlay"), "{t}");
                }
            }
        }
    }
    #[test]
    fn persistent_storage_warning_is_visible_on_header_and_settings() {
        let mut snap = Snapshot::default();
        snap.activity.push(dewpoint_core::snapshot::ActivityEntry {
            kind: "storage".into(),
            message: "Storage could not be read. Saving disabled to preserve history.".into(),
            ..Default::default()
        });
        let mut state = crate::State::from_preview_snapshot(snap);
        state.page(6);
        let mut rt = rune::Runtime::new(state, crate::view, (1440., 1400.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.find("storage-warning-header").is_some());
        assert!(rt.find("settings-storage-warning").is_some());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }

}


#[cfg(test)]
mod recovery_feedback_tests {
    use super::history_recovery_notice;
    use std::io::{Error, ErrorKind};

    #[test]
    fn queued_recovery_is_idempotent_in_feedback() {
        assert!(history_recovery_notice(Ok(())).starts_with("Recovery queued."));
        assert!(history_recovery_notice(Err(Error::from(ErrorKind::AlreadyExists)))
            .starts_with("A recovery marker already exists."));
        for kind in [ErrorKind::PermissionDenied, ErrorKind::NotFound, ErrorKind::InvalidData] {
            assert!(history_recovery_notice(Err(Error::from(kind)))
                .starts_with("Cannot queue recovery:"));
        }
    }
}
