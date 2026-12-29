//! Exact local preference dispatch for typed voice requests. No engine operations,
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

fn binding(id: SettingId) -> Binding {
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
        GlassDepth => ("density", false, 0),
        ReplyStyle => ("voice", false, 0),
        ReplyLength => ("length", false, 0),
        AdaptiveHud => ("adaptive", false, 0),
        HudTempSize => ("temp", false, 0),
        HudScoreSize => ("score", false, 0),
        HudOrder => ("order", false, 0),
        HudScoreVisible => ("hide", true, 0),
        HudBreakdownVisible => ("bars", true, 0),
        UsageSummary => ("awareness", false, 0),
        BreakReminder => ("breaks", false, 0),
        Atmosphere => ("atmosphere", false, 100),
        WorkspaceScale => ("scale", false, crate::layout_editor::WORKSPACE_SCALE_DEFAULT),
        Spacing => ("spacing", false, 0),
        ToastStyle => ("toast_style", false, 0),
    };
    Binding { field, inverted, default }
}

fn current(x: &Experience, id: SettingId) -> Option<SettingValue> {
    if id == SettingId::WorkspaceScale {
        return Some(SettingValue::Percent(x.workspace_scale_percent() as u16));
    }
    if id == SettingId::ToastStyle {
        return Some(SettingValue::Choice(x.toast_style() as u8));
    }
    let b = binding(id);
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

fn stored(id: SettingId, value: SettingValue) -> u64 {
    match value {
        SettingValue::Bool(on) => u64::from(on ^ binding(id).inverted),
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
    if !valid_scope(x, expected_key, id) {
        return "Local preference scope changed or is unavailable. Nothing was changed.".into();
    }
    let before = current(x, id);
    if let SettingRequest::Read(_) = request {
        let suffix = if x.layout.is_some() && id != SettingId::ToastStyle { " (layout preview)" } else { "" };
        return match before.and_then(|value| display(id, value)) {
            Some(value) => format!("{}: {value}{suffix}.", id.label()),
            None => format!("{} is unavailable; review the setting in Dewpoint.", id.label()),
        };
    }
    // A pending layout transaction can shadow the same preference values. Avoid
    // changing them behind the editor; an explicit layout Save/Cancel resolves it.
    if x.layout.is_some() || x.atmosphere_drag_start.is_some() || x.moving_card.is_some() || x.dashboard_drag.is_some() {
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
        x.prefs["default"][binding(id).field] = json!(stored(id, value));
    } else {
        x.set(binding(id).field, json!(stored(id, value)), false);
    }
    if live {
        if let Err(message) = x.persist() {
            if was_null { x.prefs = Value::Null; }
            else if let Some(root) = x.prefs.as_object_mut() {
                if let Some(old) = old_profile { root.insert(key, old); }
                else { root.remove(&key); }
            }
            x.note = format!("{message} Previous setting retained.");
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
    apply(&mut s.experience, request, s.live_launch, &key)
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
            let value = match id.kind() {
                SettingKind::Toggle => SettingValue::Bool(!matches!(id, Captions | HudScoreVisible | HudBreakdownVisible)),
                SettingKind::Choice(choices) => SettingValue::Choice((choices.len() - 1) as u8),
                SettingKind::Percent { max, .. } => SettingValue::Percent(max),
            };
            assert!(apply(&mut x, set(id, value), false, "default").contains("preview only"), "{:?}", id);
            assert_eq!(current(&x, id), Some(value));
            assert_eq!(x.setting(binding(id).field), stored(id, value));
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
        assert_eq!(x.gutter(), 12.);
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
        x.begin_layout();
        x.preview_layout("atmosphere", json!(125));
        assert!(apply(&mut x, SettingRequest::Read(Atmosphere), false, "default").contains("125% (layout preview)"));
        assert!(apply(&mut x, request, false, "default").contains("layout edit"));
        assert_eq!(x.prefs, old);
    }
}
