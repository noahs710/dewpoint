//! Exact local preference dispatch for typed voice requests. Only scoped app-settings engine patches; no
//! physical controls, microphone, permission, startup or network side effects.
use crate::{State, experience::Experience};
use dewpoint_voice::local_settings::{SettingId, SettingKind, SettingRequest, SettingValue};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
struct Binding {
    field: &'static str,
    inverted: bool,
    default: u64,
}

fn binding(id: SettingId) -> Option<Binding> {
    use SettingId::*;
    let (field, inverted, default) = match id {
        Coach => ("coach", false, 0),
        CoachStyle => ("coach_style", false, 0),
        CoachPace => ("coach_pace", false, 50),
        Captions => ("a11y_captions", true, 0),
        HighContrast => ("a11y_contrast", false, 0),
        ReducedMotion => ("a11y_motion", false, 0),
        LargeHud => ("a11y_large", false, 0),
        Ambient => ("ambient", false, 0),
        TextSize => ("type_size", false, 0),
        Gradient => ("gradient", false, 0),
        GlassDepth => return None,
        ReplyStyle => ("voice", false, 0),
        ReplyLength => ("length", false, 0),
        AdaptiveHud => ("adaptive", false, 0),
        HudTempSize => ("temp", false, 0),
        HudScoreSize => ("score", false, 0),
        HudOrder => ("hud_order", false, 0),
        HudScoreVisible => ("hide", true, 0),
        HudBreakdownVisible => ("bars", true, 0),
        UsageSummary => ("awareness", false, 0),
        BreakReminder => ("breaks", false, 0),
        Atmosphere => ("atmosphere", false, 100),
        WorkspaceScale => ("scale", false, crate::layout_editor::WORKSPACE_SCALE_DEFAULT),
        Spacing => ("spacing", false, 0),
        ToastStyle => ("toast_style", false, 0),
        BackdropBlur | GlassTint | GlassReflections | HudGlassStyle | HudTint | HudReflection | WindowOpacity | HudOpacity
        | AutoRecord | NotifyUnlocks | LiveScoring | MinimizeToTray => return None,
    };
    Some(Binding { field, inverted, default })
}

fn current(x: &Experience, id: SettingId) -> Option<SettingValue> {
    if id == SettingId::WorkspaceScale {
        return Some(SettingValue::Percent(x.workspace_scale_percent() as u16));
    }
    if id == SettingId::ToastStyle {
        return Some(SettingValue::Choice(x.toast_style() as u8));
    }
    let b = binding(id)?;
    let raw = x.layout_value(b.field);
    let n = if raw.is_null() { b.default } else { raw.as_u64()? };
    let v = match id.kind() {
        SettingKind::Toggle if n <= 1 => SettingValue::Bool((n == 1) ^ b.inverted),
        SettingKind::Choice(options) if n < options.len() as u64 => SettingValue::Choice(n as u8),
        SettingKind::Percent { min, max, .. } if (u64::from(min)..=u64::from(max)).contains(&n) => SettingValue::Percent(n as u16),
        _ => return None,
    };
    Some(v)
}

fn display(id: SettingId, value: SettingValue) -> Option<String> {
    if !id.accepts(value) { return None; }
    match (id.kind(), value) {
        (SettingKind::Toggle, SettingValue::Bool(on)) => Some(if on { "on" } else { "off" }.into()),
        (SettingKind::Choice(names), SettingValue::Choice(idx)) => names.get(idx as usize).map(|x| (*x).to_owned()),
        (SettingKind::Percent { .. }, SettingValue::Percent(n)) => Some(format!("{n}%")),
        _ => None,
    }
}

fn stored(b: Binding, value: SettingValue) -> u64 {
    match value {
        SettingValue::Bool(on) => u64::from(on ^ b.inverted),
        SettingValue::Choice(n) => u64::from(n),
        SettingValue::Percent(n) => u64::from(n),
    }
}

fn valid_scope(x: &Experience, expected_key: &str, id: SettingId) -> bool {
    let key = if id == SettingId::ToastStyle { "default" } else { expected_key };
    x.key == expected_key && (x.prefs.is_null() || x.prefs.is_object())
        && x.prefs.get(key).is_none_or(|v| v.is_null() || v.is_object())
}

fn apply(x: &mut Experience, request: SettingRequest, live: bool, expected_key: &str) -> String {
    let id = match request {
        SettingRequest::Read(id) | SettingRequest::Set { id, .. } | SettingRequest::Adjust { id, .. } => id,
    };
    let Some(b) = binding(id) else { return "This appearance setting requires the active app host.".into(); };
    if !valid_scope(x, expected_key, id) {
        return "Local preference scope changed or is unavailable. Nothing was changed.".into();
    }
    let before = current(x, id);
    if let SettingRequest::Read(_) = request {
        let suffix = if x.layout.is_some() && id != SettingId::ToastStyle { " (layout preview)" } else { "" };
        return match before.and_then(|value| display(id, value)) {
            Some(value) => format!("{}: {value}{suffix}.", id.label()),
            None if id == SettingId::Spacing => format!("Workspace spacing {:.0} pixels.", x.gutter()),
            None if id == SettingId::HudTempSize => format!("Temperature size {} pixels.", crate::appearance_controls::PreferenceRange::TEMP.value(x)),
            None if id == SettingId::HudScoreSize => format!("Score size {} percent.", crate::appearance_controls::PreferenceRange::SCORE.value(x)),
            None => format!("{} is unavailable; review the setting in Dewpoint.", id.label()),
        };
    }
    // A pending layout transaction can shadow the same preference values. Avoid
    // changing them behind the editor; an explicit layout Save/Cancel resolves it.
    if x.layout.is_some() || x.inline_preference_drag.is_some() || x.moving_card.is_some() || x.dashboard_drag.is_some() {
        return "Finish or cancel the current layout edit before changing local settings by voice. Nothing was changed.".into();
    }
    let value = match request {
        SettingRequest::Set { value, .. } => value,
        SettingRequest::Adjust { delta, .. } => match (id.kind(), before) {
            (SettingKind::Percent { min, max, .. }, Some(SettingValue::Percent(n))) if delta != 0 && i32::from(delta).abs() <= i32::from(max - min) => {
                SettingValue::Percent((i32::from(n) + i32::from(delta)).clamp(i32::from(min), i32::from(max)) as u16)
            }
            _ => return format!("{} cannot be adjusted by that amount; no setting changed.", id.label()),
        },
        SettingRequest::Read(_) => return "No setting change requested.".into(),
    };
    let Some(label) = display(id, value) else {
        return format!("Invalid value for {}; no setting changed.", id.label());
    };
    if before == Some(value) {
        return format!("{} is already {label}.", id.label());
    }
    // Use the same stored field and save path as the existing UI. Retain the
    // prior profile exactly on a persistence failure rather than report a change.
    let key = if id == SettingId::ToastStyle { "default".to_owned() } else { x.key.clone() };
    let old_profile = x.prefs.get(&key).cloned();
    let was_null = x.prefs.is_null();
    if id == SettingId::ToastStyle {
        // Appearance's toast choice is global; never store a per-device shadow.
        x.prefs["default"][b.field] = json!(stored(b, value));
    } else {
        x.set(b.field, json!(stored(b, value)), false);
    }
    if live {
        if let Err(message) = x.persist() {
            if was_null { x.prefs = Value::Null; }
            else if let Some(root) = x.prefs.as_object_mut() {
                if let Some(old) = old_profile { root.insert(key, old); }
                else { root.remove(&key); }
            }
            x.report_save_error(format!("{message} Previous setting retained."));
            return format!("Could not save {}. The previous local setting was retained.", id.label());
        }
    }
    format!("{} set to {label}{}.", id.label(), if live { "" } else { " (preview only)" })
}

/// Called only after the normal voice authorization/generation checks. Reuse
/// the current Experience scope, never infer a device target from transcript text.
pub(crate) fn dispatch(s: &mut State, request: SettingRequest) -> String {
    let snap = s.bridge.snapshot();
    let key = snap.device.as_ref().filter(|d| !d.is_demo && !d.serial.trim().is_empty())
        .map_or_else(|| "default".to_owned(), |d| format!("device:{}", d.serial));
    let id = request_id(request);
    if let Some(toggle) = general_toggle(id) {
        return general_dispatch(s, request, toggle, &snap, &key);
    }
    if binding(id).is_none() {
        return appearance_dispatch(s, request, &snap, &key);
    }
    apply(&mut s.experience, request, s.live_launch, &key)
}

fn request_id(request: SettingRequest) -> SettingId {
    match request {
        SettingRequest::Read(id) | SettingRequest::Set { id, .. } | SettingRequest::Adjust { id, .. } => id,
    }
}

fn general_toggle(id: SettingId) -> Option<crate::settings_view_model::Toggle> {
    use crate::settings_view_model::Toggle;
    use SettingId::*;
    match id {
        AutoRecord => Some(Toggle::AutoRecord),
        NotifyUnlocks => Some(Toggle::NotifyUnlocks),
        LiveScoring => Some(Toggle::LiveScoring),
        MinimizeToTray => Some(Toggle::MinimizeToTray),
        _ => None,
    }
}

fn general_dispatch(
    s: &mut State,
    request: SettingRequest,
    toggle: crate::settings_view_model::Toggle,
    snapshot: &dewpoint_core::snapshot::Snapshot,
    expected_key: &str,
) -> String {
    use crate::settings_view_model::{SettingsView, Toggle, ToggleReceipt};
    let id = request_id(request);
    if s.experience.key != expected_key || s.update_handoff || s.bridge.is_closed() {
        return "App settings scope changed or is unavailable. Nothing was changed.".into();
    }
    let carta = snapshot.device_family() == dewpoint_core::fields::DeviceFamily::Carta
        && matches!(toggle, Toggle::AutoRecord | Toggle::LiveScoring);
    let displayed = SettingsView::from_snapshot(snapshot).toggle_value(toggle);
    let current = if displayed { "on" } else { "off" };
    let feedback = &s.service_ui.toggle_feedback;
    if matches!(request, SettingRequest::Read(_)) {
        let suffix = if carta { " (stored preference; not applied to CARTA telemetry)" }
            else if feedback.is_pending(toggle) || s.bridge.pending_count() != 0 { " (confirmed setting; action pending)" }
            else { " (confirmed setting)" };
        return format!("{}: {current}{suffix}.", id.label());
    }
    let SettingRequest::Set { value: SettingValue::Bool(desired), .. } = request else {
        return format!("{} requires an explicit on or off value. Nothing was changed.", id.label());
    };
    if carta {
        return format!("{} is unavailable for CARTA telemetry. Nothing was changed.", id.label());
    }
    if feedback.is_pending(toggle) || s.bridge.pending_count() != 0 {
        return "Wait for the pending app action before changing settings. Nothing was changed.".into();
    }
    if !s.settings_toggle_enabled(toggle) {
        return format!("{} is not available in this app mode. Nothing was changed.", id.label());
    }
    let label = if desired { "on" } else { "off" };
    if displayed == desired {
        return format!("{} confirmed setting is already {label}.", id.label());
    }
    s.request_settings_toggle(toggle, displayed);
    match s.service_ui.toggle_feedback.receipt(toggle) {
        Some(ToggleReceipt::Pending { expected, .. }) if *expected == desired =>
            format!("{} {label} requested, awaiting confirmation.", id.label()),
        Some(ToggleReceipt::Confirmed { expected }) if *expected == desired
            && SettingsView::from_snapshot(&s.bridge.snapshot()).toggle_value(toggle) == desired =>
            format!("{} confirmed {label} in the running app.", id.label()),
        Some(ToggleReceipt::Preview) =>
            format!("Preview only: {} {label} request recorded. Nothing was changed.", id.label()),
        Some(ToggleReceipt::Denied(reason)) =>
            format!("{} denied: {reason}.", id.label()),
        Some(ToggleReceipt::Unconfirmed) =>
            format!("{} request was accepted but the new setting is not confirmed.", id.label()),
        _ => format!("{} not confirmed. Review the current setting.", id.label()),
    }
}

fn glass_axis(id: SettingId) -> Option<usize> {
    use SettingId::*;
    match id { BackdropBlur => Some(0), GlassTint | GlassDepth => Some(1), GlassReflections => Some(2), _ => None }
}

fn opacity_window(id: SettingId) -> Option<bool> {
    use SettingId::*;
    match id { WindowOpacity => Some(true), HudOpacity => Some(false), _ => None }
}

fn opacity_percent(snapshot: &dewpoint_core::snapshot::Snapshot, window: bool) -> Option<u16> {
    let n = if window { snapshot.settings.window_opacity } else { snapshot.settings.hud_opacity };
    (n.is_finite() && (dewpoint_core::store::MIN_OPACITY..=1.0).contains(&n)).then(|| (n * 100.).round() as u16)
}

fn appearance_value(s: &State, id: SettingId, snap: &dewpoint_core::snapshot::Snapshot) -> Option<SettingValue> {
    use crate::glass_surface_candidate::HudGlass;
    use SettingId::*;
    if let Some(axis) = glass_axis(id) { return s.glass.level(axis).map(|v|SettingValue::Choice(if id==GlassDepth {v+1} else {v})); }
    if let Some(window) = opacity_window(id) { return opacity_percent(snap, window).map(SettingValue::Percent); }
    match id {
        HudGlassStyle => HudGlass::PRESETS.iter().position(|(_, preset)| s.hud_glass.same_style(*preset)).map(|n| SettingValue::Choice(n as u8)),
        HudTint => Some(SettingValue::Percent(u16::from(s.hud_glass.tint))),
        HudReflection => Some(SettingValue::Percent(u16::from(s.hud_glass.reflection))),
        _ => None,
    }
}

fn appearance_desired(id: SettingId, request: SettingRequest, before: Option<SettingValue>) -> Option<SettingValue> {
    let value = match request {
        SettingRequest::Set { value, .. } => value,
        SettingRequest::Adjust { delta, .. } => match (id.kind(), before) {
            (SettingKind::Percent { min, max, .. }, Some(SettingValue::Percent(n))) if delta != 0 && i32::from(delta).abs() <= i32::from(max - min) => {
                SettingValue::Percent((i32::from(n) + i32::from(delta)).clamp(i32::from(min), i32::from(max)) as u16)
            }
            _ => return None,
        },
        SettingRequest::Read(_) => return None,
    };
    id.accepts(value).then_some(value)
}

fn appearance_drag_active(s: &State) -> bool {
    let x = &s.experience;
    x.layout.is_some() || x.inline_preference_drag.is_some() || x.moving_card.is_some() || x.dashboard_drag.is_some()
        || s.glass_drag_start.is_some() || s.hud_glass_drag_start.is_some() || s.opacity_model.is_dragging(true) || s.opacity_model.is_dragging(false)
}

fn appearance_dispatch(s: &mut State, request: SettingRequest, snap: &dewpoint_core::snapshot::Snapshot, expected_key: &str) -> String {
    use crate::glass_surface_candidate::HudGlass;
    use SettingId::*;
    let id = request_id(request);
    if s.experience.key != expected_key || s.update_handoff {
        return "Local appearance scope changed or is unavailable. Nothing was changed.".into();
    }
    let before = appearance_value(s, id, snap);
    if matches!(request, SettingRequest::Read(_)) {
        let status = if let Some(value) = before.and_then(|v| display(id, v)) { value }
            else if let Some(axis) = glass_axis(id) { format!("{}{}", s.glass.value(axis), if axis == 0 {" px"} else {"%"}) }
            else if id == HudGlassStyle { "custom".into() }
            else { return format!("{} confirmed value unavailable.", id.label()); };
        let suffix = if opacity_window(id).is_some() {
            if s.bridge.pending_count() > 0 { " (confirmed setting; action pending)" } else { " (confirmed setting)" }
        } else if s.glass_drag_start.is_some() || s.hud_glass_drag_start.is_some() { " (appearance preview)" } else { "" };
        return format!("{}: {status}{suffix}.", id.label());
    }
    if appearance_drag_active(s) {
        return "Finish or cancel the current appearance or layout edit. Nothing was changed.".into();
    }
    let Some(value) = appearance_desired(id, request, before) else {
        return format!("Invalid value or adjustment for {}; no setting changed.", id.label());
    };
    let Some(label) = display(id, value) else { return "Appearance value unavailable. Nothing was changed.".into(); };
    if let Some(window) = opacity_window(id) {
        if s.bridge.pending_count() != 0 { return "Wait for the pending action before changing opacity. Nothing was changed.".into(); }
        if s.bridge.is_closed() || s.bridge.owned_mode().is_none() {
            return "Opacity needs an attached app host. Preview only; no opacity changed.".into();
        }
        let Some(observed) = opacity_percent(snap, window) else {
            return "Confirmed opacity unavailable; no setting changed.".into();
        };
        let SettingValue::Percent(n) = value else { return "Invalid opacity value. Nothing changed.".into(); };
        if observed == n { return format!("{} confirmed setting is already {label}.", id.label()); }
        let model = crate::settings_view_model::SettingsView::from_snapshot(snap);
        let Some(op) = model.set_opacity(window, f32::from(n) / 100.) else {
            return "No opacity change requested.".into();
        };
        return match s.submit_preview_or_attached(op) {
            Ok(_) => format!("{} {label} requested, awaiting confirmation.", id.label()),
            Err(e) => format!("{} not admitted: {e}. Nothing was changed.", id.label()),
        };
    }
    if before == Some(value) { return format!("{} is already {label}.", id.label()); }
    if let Some(axis) = glass_axis(id) {
        let SettingValue::Choice(n) = value else { return "Invalid glass choice. Nothing changed.".into(); };
        let level=if id==GlassDepth {n.checked_sub(1).unwrap_or(1)} else {n};
        let next = s.glass.with_level(axis,level);
        if s.live_launch {
            let saved = s.glass_file.as_ref().is_some_and(|p| next.save(p).is_ok());
            if !saved { s.experience.note = "Could not save glass preferences. Previous appearance retained.".into(); return format!("Could not save {}. Previous appearance retained.", id.label()); }
        }
        s.glass = next;
        s.glass_save_failed = false;
    } else {
        let old = s.hud_glass;
        let next = match (id, value) {
            (HudGlassStyle, SettingValue::Choice(n)) => old.with_style(HudGlass::PRESETS[n as usize].1),
            (HudTint, SettingValue::Percent(n)) => HudGlass { tint: n as u8, ..old },
            (HudReflection, SettingValue::Percent(n)) => HudGlass { reflection: n as u8, ..old },
            _ => return "Invalid HUD appearance value. Nothing changed.".into(),
        };
        if s.live_launch {
            let saved = s.hud_glass_file.as_ref().is_some_and(|p| next.save(p).is_ok());
            if !saved { s.experience.note = "Could not save HUD glass preferences. Previous appearance retained.".into(); return format!("Could not save {}. Previous appearance retained.", id.label()); }
        }
        s.hud_glass = next;
        s.hud_glass_save_failed = false;
    }
    format!("{} set to {label}{}.", id.label(), if s.live_launch { "" } else { " (preview only)" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use SettingId::*;

    fn fixture() -> Experience {
        let mut x = Experience::default();
        x.key = "default".into();
        x.prefs = json!({"default":{},"device:other":{"coach":1},"unknown":{"keep":true}});
        x
    }
    fn set(id: SettingId, value: SettingValue) -> SettingRequest { SettingRequest::Set { id, value } }

    #[test]
    fn general_voice_settings_preview_is_inert_and_carta_gates_match_ui() {
        use crate::settings_view_model::{SettingsView,Toggle,ToggleReceipt};
        use dewpoint_core::snapshot::Snapshot;
        let mut s=State::default();
        s.experience=fixture();
        let before=s.bridge.snapshot();
        let current=SettingsView::from_snapshot(&before).toggle_value(Toggle::NotifyUnlocks);
        assert!(dispatch(&mut s,SettingRequest::Read(NotifyUnlocks)).contains("confirmed setting"));
        assert!(dispatch(&mut s,set(NotifyUnlocks,SettingValue::Choice(1))).contains("explicit on or off"));
        assert!(dispatch(&mut s,set(NotifyUnlocks,SettingValue::Bool(!current))).contains("Preview only"));
        assert_eq!(s.service_ui.toggle_feedback.receipt(Toggle::NotifyUnlocks), Some(&ToggleReceipt::Preview));
        assert_eq!(s.bridge.snapshot().settings,before.settings);
        assert_eq!(s.bridge.pending_count(),0);
        let mut carta=Snapshot::default();
        carta.carta=Some(dewpoint_core::snapshot::CartaPreviewInfo { name:"Synthetic CARTA".into(), model_hint:None, connected:true, stale:false, sample:None });
        let mut s=State::from_preview_snapshot(carta);
        s.experience=fixture();
        for (id,toggle) in [(AutoRecord,Toggle::AutoRecord),(LiveScoring,Toggle::LiveScoring)] {
            assert!(!s.settings_toggle_enabled(toggle));
            assert!(dispatch(&mut s,SettingRequest::Read(id)).contains("not applied to CARTA"));
            assert!(dispatch(&mut s,set(id,SettingValue::Bool(false))).contains("unavailable for CARTA"));
            assert!(s.service_ui.toggle_feedback.receipt(toggle).is_none());
        }
        assert!(s.settings_toggle_enabled(Toggle::MinimizeToTray));
        assert_eq!(s.bridge.pending_count(),0);
    }

    #[test]
    fn general_voice_settings_use_owned_receipt_and_deny_pending_or_stale() {
        use crate::settings_view_model::{SettingsView,Toggle,ToggleReceipt};
        use std::time::{Duration,Instant};
        let (mut s,owner)=State::from_owned_session(crate::engine_session::EngineSession::temporary_in_memory().unwrap());
        s.experience=fixture();
        let fields=[(AutoRecord,Toggle::AutoRecord),(NotifyUnlocks,Toggle::NotifyUnlocks),
            (LiveScoring,Toggle::LiveScoring),(MinimizeToTray,Toggle::MinimizeToTray)];
        for (id,toggle) in fields {
            let before=SettingsView::from_snapshot(&s.bridge.snapshot()).toggle_value(toggle);
            let reply=dispatch(&mut s,set(id,SettingValue::Bool(!before)));
            assert!(reply.contains("awaiting confirmation") || reply.contains("confirmed"), "{reply}");
            let until=Instant::now()+Duration::from_secs(3);
            loop {
                s.refresh();
                if s.service_ui.toggle_feedback.receipt(toggle)==Some(&ToggleReceipt::Confirmed{expected:!before}) { break; }
                assert!(Instant::now()<until,"toggle {toggle:?} did not confirm");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(SettingsView::from_snapshot(&s.bridge.snapshot()).toggle_value(toggle),!before);
            assert!(dispatch(&mut s,set(id,SettingValue::Bool(!before))).contains("already"));
            assert_eq!(s.bridge.pending_count(),0);
        }
        s.experience.key="device:stale".into();
        assert!(dispatch(&mut s,set(AutoRecord,SettingValue::Bool(true))).contains("scope changed"));
        s.experience.key="default".into();
        s.service_ui.toggle_feedback.begin(Toggle::AutoRecord,crate::core_bridge::ActionId(u64::MAX),true);
        assert!(dispatch(&mut s,set(AutoRecord,SettingValue::Bool(true))).contains("pending app action"));
        assert_eq!(s.bridge.pending_count(),0);
        assert!(!s.bridge.snapshot().api.running);
        assert!(s.bridge.snapshot().device.is_none());
        drop(s);
        let _=owner.shutdown(Duration::from_secs(3));
    }

    #[test]
    fn appearance_voice_choices_use_existing_ui_and_no_native_permission_changes() {
        use crate::glass_surface_candidate::{Glass,HudGlass};
        let mut s = State::default();
        s.experience = fixture();
        assert_eq!(s.glass, Glass::DEFAULT);
        s.hud_glass.native_blur_requested = true;
        for (id, value, label) in [
            (BackdropBlur, SettingValue::Choice(2), "26 px"),
            (GlassTint, SettingValue::Choice(2), "Dark"),
            (GlassReflections, SettingValue::Choice(0), "Matte"),
            (HudGlassStyle, SettingValue::Choice(1), "Mica-like"),
            (HudTint, SettingValue::Percent(0), "0%"),
            (HudReflection, SettingValue::Percent(100), "100%"),
        ] {
            let result = dispatch(&mut s, set(id,value));
            assert!(result.contains(label) && result.contains("preview only"), "{result}");
            assert!(dispatch(&mut s, SettingRequest::Read(id)).contains(label));
        }
        assert_eq!(s.glass,Glass::from_levels([2,2,0]));
        assert_eq!(s.hud_glass, HudGlass { tint:0, reflection:100, native_blur_requested:true });
        assert!(dispatch(&mut s, SettingRequest::Read(HudGlassStyle)).contains("custom"));
        assert!(dispatch(&mut s, SettingRequest::Adjust { id: HudTint, delta: 5 }).contains("5%"));
        assert!(s.hud_glass.native_blur_requested);
        assert!(!dispatch(&mut s,set(HudTint,SettingValue::Percent(101))).contains("set to"));
        assert_eq!(s.hud_glass.tint,5);
        assert_eq!(s.bridge.pending_count(),0);
    }

    #[test]
    fn appearance_voice_failed_save_and_active_drag_retain_previous_style() {
        let mut s = State::default();
        s.experience = fixture();
        s.live_launch = true;
        let old = (s.glass,s.hud_glass);
        let path = std::env::temp_dir().join(format!("dewpoint-voice-appearance-parent-{}-{}", std::process::id(), chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()));
        let file = std::fs::File::options().write(true).create_new(true).open(&path).unwrap();
        drop(file);
        // A regular file cannot be the parent directory of either preference file.
        s.glass_file = Some(path.join("glass.json"));
        s.hud_glass_file = Some(path.join("hud-glass.json"));
        assert!(dispatch(&mut s,set(GlassTint,SettingValue::Choice(2))).contains("Previous appearance retained"));
        assert!(dispatch(&mut s,set(HudTint,SettingValue::Percent(50))).contains("Previous appearance retained"));
        assert_eq!((s.glass,s.hud_glass),old);
        assert!(!s.glass_save_failed && !s.hud_glass_save_failed, "no unsaved session-only change occurred");
        std::fs::remove_file(path).unwrap();
        s.live_launch=false;
        s.hud_glass_drag_start=Some(s.hud_glass);
        assert!(dispatch(&mut s,set(HudGlassStyle,SettingValue::Choice(2))).contains("current appearance or layout edit"));
        assert_eq!((s.glass,s.hud_glass),old);
        s.hud_glass_drag_start=None;
        s.glass_drag_start=Some((1,s.glass));
        s.glass=s.glass.with_level(1,0);
        assert!(dispatch(&mut s,SettingRequest::Read(GlassTint)).contains("appearance preview"));
        assert!(dispatch(&mut s,set(BackdropBlur,SettingValue::Choice(2))).contains("current appearance or layout edit"));
        assert_eq!(s.glass.level(1),Some(0));
        s.glass=s.glass_drag_start.take().unwrap().1;
        assert_eq!((s.glass,s.hud_glass),old);
        s.experience.key="device:wrong".into();
        assert!(dispatch(&mut s,set(BackdropBlur,SettingValue::Choice(2))).contains("scope changed"));
    }

    #[test]
    fn opacity_voice_reads_confirmed_values_and_requests_only_owned_patch() {
        use std::time::{Duration,Instant};
        let mut s=State::default();
        s.experience=fixture();
        assert!(dispatch(&mut s, SettingRequest::Read(WindowOpacity)).contains("100% (confirmed setting)"));
        assert!(dispatch(&mut s,set(WindowOpacity,SettingValue::Percent(34))).contains("Invalid value"));
        assert!(dispatch(&mut s,set(WindowOpacity,SettingValue::Percent(55))).contains("Preview only; no opacity changed"));
        assert_eq!(s.bridge.pending_count(),0);
        assert_eq!(s.bridge.snapshot().settings.window_opacity,1.);
        let (mut s,owner)=State::from_owned_session(crate::engine_session::EngineSession::temporary_in_memory().unwrap());
        s.experience=fixture();
        s.opacity_model.begin(true);
        assert!(dispatch(&mut s,set(WindowOpacity,SettingValue::Percent(55))).contains("current appearance or layout edit"));
        assert_eq!(s.bridge.pending_count(),0);
        let _=s.opacity_model.end(true,true);
        assert!(dispatch(&mut s,set(WindowOpacity,SettingValue::Percent(55))).contains("requested, awaiting confirmation"));
        let until=Instant::now()+Duration::from_secs(2);
        loop {
            s.refresh();
            if s.bridge.pending_count()==0 && (s.bridge.snapshot().settings.window_opacity-0.55).abs()<0.0001 { break; }
            assert!(Instant::now()<until,"opacity patch did not confirm");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.bridge.snapshot().settings.hud_opacity,1.);
        assert!(dispatch(&mut s,SettingRequest::Read(WindowOpacity)).contains("55% (confirmed setting)"));
        assert!(dispatch(&mut s, SettingRequest::Adjust { id: HudOpacity, delta: -65 }).contains("requested, awaiting confirmation"));
        let until=Instant::now()+Duration::from_secs(2);
        loop {
            s.refresh();
            if s.bridge.pending_count()==0 && (s.bridge.snapshot().settings.hud_opacity-0.35).abs()<0.0001 { break; }
            assert!(Instant::now()<until,"HUD opacity patch did not confirm");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!((s.bridge.snapshot().settings.window_opacity-0.55).abs()<0.0001);
        assert!(dispatch(&mut s,SettingRequest::Read(HudOpacity)).contains("35% (confirmed setting)"));
        assert!(dispatch(&mut s, SettingRequest::Adjust { id: HudOpacity, delta: -5 }).contains("already 35%"));
        drop(s);
        let _=owner.shutdown(Duration::from_secs(2));
    }

    #[test]
    fn registry_bindings_match_ui_defaults_and_validate_roundtrip() {
        let mut x = fixture();
        assert_eq!(current(&x, Captions), Some(SettingValue::Bool(true)));
        assert_eq!(current(&x, HudScoreVisible), Some(SettingValue::Bool(true)));
        assert_eq!(current(&x, HudBreakdownVisible), Some(SettingValue::Bool(true)));
        assert_eq!(current(&x, CoachPace), Some(SettingValue::Percent(50)));
        assert_eq!(current(&x, Atmosphere), Some(SettingValue::Percent(100)));
        assert_eq!(current(&x, WorkspaceScale), Some(SettingValue::Percent(100)));
        assert_eq!(current(&x, Spacing), Some(SettingValue::Choice(0)));
        assert_eq!(current(&x, ToastStyle), Some(SettingValue::Choice(0)));
        for &id in SettingId::ALL {
            let Some(b) = binding(id) else { continue; };
            let value = match id.kind() {
                SettingKind::Toggle => SettingValue::Bool(!matches!(id, Captions | HudScoreVisible | HudBreakdownVisible)),
                SettingKind::Choice(choices) => SettingValue::Choice((choices.len() - 1) as u8),
                SettingKind::Percent { max, .. } => SettingValue::Percent(max),
            };
            assert!(apply(&mut x, set(id, value), false, "default").contains("preview only"), "{:?}", id);
            assert_eq!(current(&x, id), Some(value));
            assert_eq!(x.setting(b.field), stored(b, value));
        }
        assert_eq!(x.prefs["device:other"]["coach"], 1);
        assert_eq!(x.prefs["unknown"]["keep"], true);
    }

    #[test]
    fn adjustments_are_bounded_noop_and_invalid_type_never_mutates() {
        let mut x = fixture();
        let adjust = |id, delta| SettingRequest::Adjust { id, delta };
        assert!(apply(&mut x, adjust(CoachPace, 10), false, "default").contains("60%"));
        assert!(apply(&mut x, adjust(CoachPace, 100), false, "default").contains("100%"));
        assert!(apply(&mut x, adjust(CoachPace, 10), false, "default").contains("already"));
        let old = x.prefs.clone();
        for req in [adjust(CoachPace, i16::MIN), adjust(ReplyStyle, 10), adjust(Atmosphere, 0), set(Atmosphere, SettingValue::Percent(201)), set(ReplyLength, SettingValue::Choice(9)), set(Coach, SettingValue::Percent(1))] {
            assert!(!apply(&mut x, req, false, "default").contains("set to"));
            assert_eq!(x.prefs, old);
        }
    }

    #[test]
    fn layout_scale_spacing_and_global_toast_follow_actual_ui_scope() {
        let mut x = fixture();
        x.key = "device:other".into();
        x.prefs["device:other"]["toast_style"] = json!(2);
        x.prefs["default"]["scale"] = json!(125);
        assert_eq!(current(&x, ToastStyle), Some(SettingValue::Choice(0)), "ignore legacy device shadow");
        assert_eq!(x.workspace_scale_percent(), 100);
        assert!(apply(&mut x, SettingRequest::Adjust { id: WorkspaceScale, delta: 5 }, false, "device:other").contains("105%"));
        assert!(apply(&mut x, set(Spacing, SettingValue::Choice(1)), false, "device:other").contains("Close"));
        assert_eq!(x.gutter(), 8.);
        assert!(apply(&mut x, set(ToastStyle, SettingValue::Choice(1)), false, "device:other").contains("Clear glass"));
        assert_eq!(x.toast_style(), 1);
        assert_eq!(x.prefs["default"]["scale"], 125);
        assert_eq!(x.prefs["device:other"]["toast_style"], 2);
        let old = x.prefs.clone();
        assert!(apply(&mut x, set(ToastStyle, SettingValue::Choice(2)), true, "device:other").contains("previous local setting was retained"));
        assert_eq!(x.prefs, old);
        assert!(!apply(&mut x, set(WorkspaceScale, SettingValue::Percent(251)), false, "device:other").contains("set to"));
        x.begin_layout();
        x.preview_layout("scale", json!(150));
        assert!(apply(&mut x, SettingRequest::Read(WorkspaceScale), false, "device:other").contains("150% (layout preview)"));
        assert!(apply(&mut x, set(WorkspaceScale, SettingValue::Percent(200)), false, "device:other").contains("layout edit"));
        assert_eq!(x.prefs, old);
    }

    #[test]
    fn live_readonly_failure_layout_and_scope_preserve_preferences() {
        let mut x = fixture();
        let old = x.prefs.clone();
        let request = set(Coach, SettingValue::Bool(true));
        assert!(apply(&mut x, request, true, "default").contains("previous local setting was retained"));
        assert_eq!(x.prefs, old);
        assert!(apply(&mut x, request, false, "device:other").contains("scope changed"));
        assert_eq!(x.prefs, old);
        for (field, value) in [("coach_pace",json!(20)),("temp",json!(2))] {
            x.inline_preference_gesture(field,rune::Phase::Down,false,Some(value.clone()),false);
            assert_eq!(x.layout_value(field),&value);
            assert!(apply(&mut x, request, false, "default").contains("layout edit"));
            assert_eq!(x.prefs,old);
            x.inline_preference_gesture(field,rune::Phase::Up,true,None,false);
            assert_eq!(x.prefs,old);
        }
        assert_eq!(x.prefs, old);
        x.begin_layout();
        x.preview_layout("atmosphere", json!(125));
        assert!(apply(&mut x, SettingRequest::Read(Atmosphere), false, "default").contains("125% (layout preview)"));
        assert!(apply(&mut x, request, false, "default").contains("layout edit"));
        assert_eq!(x.prefs, old);
    }
}
