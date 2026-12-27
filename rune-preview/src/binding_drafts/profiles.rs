use crate::palette::Palette;
use crate::profile_view_model::{Denied, ProfileViewModel};
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use crate::{State, core_bridge::BridgeMode};
use dewpoint_core::codec::Rgb;
use dewpoint_core::profile::{Profile, ProfileLighting, ProfileLightingFormat};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, ScrollSpec, col, el, row};

const SWATCHES: [u32; 8] = [
    0xc9f25a, 0x5fe3d8, 0x9c7bff, 0xff6fb5, 0xffd166, 0x58e08f, 0x7aa7ff, 0xf0f4fc,
];
fn track(frac: f32, accent: u32) -> El {
    let frac = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    row()
        .h(6.0)
        .w_full()
        .radius(3.0)
        .fill(ca(TEXT, 0.10))
        .child(
            el().grow(frac.max(0.01))
                .h_full()
                .radius(3.0)
                .fill(ca(accent, 0.68)),
        )
        .child(el().grow((1.0 - frac).max(0.01)))
}

fn field(title: &str, value: String, frac: f32, color: u32) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .center_y()
                .child(label(title, 12.0, 500.0, MUTED))
                .child(el().grow(1.0))
                .child(mono(value, 13.0, color)),
        )
        .child(track(frac, color))
}

fn inactive(title: &str) -> El {
    el().h(32.0)
        .px(10.0)
        .radius(8.0)
        .center()
        .fill(ca(TEXT, 0.025))
        .border(1.0, ca(TEXT, 0.10))
        .child(label(title, 11.0, 600.0, DIM))
}

#[derive(Clone, Copy)]
enum Field {
    Temperature,
    Duration,
    Intensity,
    BoostTemperature,
    BoostTime,
}
fn adjust(p: &mut Profile, field: Field, direction: f64) {
    match field {
        Field::Temperature => p.temp_f = (p.temp_f + direction * 5.0).clamp(400.0, 644.0),
        Field::Duration => p.duration_s = (p.duration_s + direction * 5.0).clamp(15.0, 120.0),
        Field::Intensity => p.intensity = (p.intensity + direction * 0.05).clamp(0.0, 1.0),
        Field::BoostTemperature => p.boost_temp_f = (p.boost_temp_f + direction).clamp(1.0, 36.0),
        Field::BoostTime => p.boost_time_s = (p.boost_time_s + direction).clamp(1.0, 60.0),
    }
}
fn step_button(slot: u8, kind: Field, dir: f64, title: &str, field_name: &str, p: Palette) -> El {
    el().key(format!(
        "profile-{slot}-{}-{}",
        field_name,
        if dir < 0.0 { "minus" } else { "plus" }
    ))
    .size(24.0, 24.0)
    .radius(7.0)
    .center()
    .fill(ca(p.tint, 0.06))
    .border(1.0, ca(p.tint, 0.19))
    .hover(ca(p.primary, 0.16))
    .role("button")
    .label(format!(
        "{} local {}",
        if dir < 0.0 { "Decrease" } else { "Increase" },
        field_name
    ))
    .focusable(true)
    .on_press(move |s: &mut State| {
        let snap = s.bridge.snapshot();
        if s.bridge.mode() == BridgeMode::Preview {
            let _ = s
                .profile_model
                .edit_preview_fields(&snap, slot, |p| adjust(p, kind, dir));
        } else {
            let _ = s.profile_model.edit_fields(slot, |p| adjust(p, kind, dir));
        }
    })
    .child(label(title, 13.0, 650.0, TEXT))
}
fn intensity_preset(slot: u8, value: f64, p: Palette, local: bool) -> El {
    el().key(format!("profile-{}-intensity-preset-{}", slot, (value * 100.0) as u32))
        .h(24.0)
        .px(8.0)
        .radius(7.0)
        .center()
        .fill(ca(p.tint, 0.06))
        .border(1.0, ca(p.tint, 0.19))
        .hover(ca(p.primary, 0.16))
        .role("button")
        .label(format!("Set vapor intensity to {:.0}%", value * 100.0))
        .focusable(local)
        .disabled(!local)
        .on_press(move |s: &mut State| {
            let snap = s.bridge.snapshot();
            if s.bridge.mode() == BridgeMode::Preview {
                let _ = s
                    .profile_model
                    .edit_preview_fields(&snap, slot, |p| p.intensity = value);
            } else {
                let _ = s.profile_model.edit_fields(slot, |p| p.intensity = value);
            }
        })
        .child(label(format!("{:.0}%", value * 100.0), 11.0, 600.0, TEXT))
}

fn editable_field(
    title: &str,
    value: String,
    frac: f32,
    color: u32,
    p: Palette,
    slot: u8,
    kind: Field,
    local: bool,
) -> El {
    let mut header = row()
        .gap(5.0)
        .center_y()
        .child(label(title, 12.0, 500.0, MUTED))
        .child(el().grow(1.0))
        .child(mono(value, 13.0, color));
    if local {
        header = header
            .child(step_button(slot, kind, -1.0, "-", title, p))
            .child(step_button(slot, kind, 1.0, "+", title, p));
    }
    col()
        .w_full()
        .gap(6.0)
        .child(header)
        .child(track(frac, color))
}
fn rgb24(c: dewpoint_core::codec::Rgb) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}
fn connected(snap: &Snapshot) -> bool {
    snap.connection.status == ConnStatus::Connected && snap.device.is_some()
}
fn denied_text(denied: Denied) -> &'static str {
    match denied {
        Denied::SlotUnavailable => "Authoritative slot unavailable or changed",
        Denied::ConnectionUnverified => "Connection identity not verified",
        Denied::SessionLocked => "Locked during active session or curve",
        Denied::SavePending => "A flash save is pending",
        Denied::InvalidLighting => "Lighting format or effect not supported",
        Denied::InvalidColorInput => "Enter six hexadecimal color digits",
        Denied::InvalidProfile => "Draft contains invalid profile fields",
        Denied::Unchanged => "No changes to save",
        Denied::AlreadySelected => "Already selected",
        Denied::ReceiptExhausted => "Save receipt unavailable",
    }
}
fn profile_card(p: Palette, index: usize, snap: &Snapshot, model: &ProfileViewModel) -> El {
    let slot = index as u8;
    let is_connected = connected(snap);
    let saved = model.saved(slot);
    if is_connected && (saved.is_none() || model.draft(slot).is_none()) {
        return panel(p)
            .grow(1.0)
            .padding(16.0)
            .gap(12.0)
            .child(label(format!("SLOT {}", index + 1), 10.0, 600.0, DIM))
            .child(label("Slot readback unavailable", 18.0, 650.0, TEXT))
            .child(label(
                "No existing device settings are assumed. Explicit controls are unavailable.",
                12.0,
                400.0,
                MUTED,
            ))
            .child(inactive("Select saved"))
            .child(inactive("Save to flash"));
    }
    let fallback = Profile::default_slot(slot);
    let draft = model.draft(slot).unwrap_or(&fallback);
    let name = draft.name.as_str();
    let temperature = draft.temp_f;
    let duration = draft.duration_s;
    let color = rgb24(draft.color);
    let preview_allowed =
        snap.connection.status == ConnStatus::Disconnected && snap.device.is_none();
    let local = preview_allowed || is_connected;
    let focused = model.focused_slot() == Some(slot);
    let format = saved
        .map(|q| q.lighting_format)
        .unwrap_or(ProfileLightingFormat::Unknown);
    let (format_badge, format_note) = match format {
        ProfileLightingFormat::Unknown => (
            "FORMAT UNKNOWN",
            "Lighting will be preserved until format is verified.",
        ),
        ProfileLightingFormat::Opaque => (
            "OPAQUE FORMAT",
            "Unrecognized lighting; only preservation is allowed.",
        ),
        ProfileLightingFormat::Compact => (
            "COMPACT COLOR",
            "Observed compact color slot; no flash mood support.",
        ),
        ProfileLightingFormat::CborColor => (
            "CBOR COLOR",
            "Observed color record; native mood depends on device capability.",
        ),
        ProfileLightingFormat::CborMood => (
            "NATIVE MOOD",
            "Saved native mood; exact effect not decoded.",
        ),
    };
    let mode = match &draft.lighting {
        ProfileLighting::Legacy | ProfileLighting::Preserve => "Keep saved".to_string(),
        ProfileLighting::Color => "Solid color".to_string(),
        ProfileLighting::Mood { kind, .. } => format!("Native mood: {}", kind.name()),
    };
    let active = is_connected && snap.active_slot == Some(slot);
    let dirty = model.is_dirty(slot) && (is_connected || model.preview_active());
    let saving = model.saving_slot() == Some(slot);
    let state = if !is_connected {
        if model.preview_active() && dirty {
            "Local-only draft"
        } else {
            "Offline defaults"
        }
    } else if saving {
        "Save pending"
    } else if dirty {
        "Unsaved draft"
    } else if active {
        "Active saved"
    } else {
        "Saved slot"
    };
    let save_note = if model.preview_active() && !is_connected {
        "Local preview only; never saved to a device"
    } else {
        match model.save_availability(snap, slot) {
            Ok(()) => "Changes ready; action routing not enabled",
            Err(d) => denied_text(d),
        }
    };
    let mut swatches = row().center_y().gap(7.0).w_full();
    for swatch in SWATCHES {
        let mut chip = el()
            .size(20.0, 20.0)
            .radius(10.0)
            .fill(ca(swatch, 0.66))
            .border(
                if swatch == color { 2.0 } else { 1.0 },
                ca(TEXT, if swatch == color { 0.9 } else { 0.25 }),
            );
        let explicit_color = matches!(
            draft.lighting,
            ProfileLighting::Color | ProfileLighting::Mood { .. }
        );
        if preview_allowed || is_connected && explicit_color && !saving {
            chip = chip
                .role("button")
                .label(format!("Local color #{swatch:06X} for slot {}", slot + 1))
                .focusable(true)
                .hover(ca(swatch, 0.95))
                .on_press(move |s: &mut State| {
                    let rgb = Rgb::steady((swatch >> 16) as u8, (swatch >> 8) as u8, swatch as u8);
                    let snap = s.bridge.snapshot();
                    if s.bridge.mode() == BridgeMode::Preview {
                        let _ = s.profile_model.set_preview_color(&snap, slot, rgb);
                    } else {
                        let _ = s.profile_model.set_color(slot, rgb);
                    }
                });
        }
        swatches = swatches.child(chip);
    }
    panel(p)
        .grow(1.0)
        .padding(16.0)
        .gap(12.0)
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(
                    tile(&(index + 1).to_string(), color, 42.0)
                        .key(format!("profile-focus-{slot}"))
                        .role("button")
                        .label(format!("Focus local draft slot {}", slot + 1))
                        .checked(focused)
                        .focusable(true)
                        .on_press(move |s: &mut State| {
                            let snap = s.bridge.snapshot();
                            let _ = s.profile_model.focus_draft(&snap, slot);
                        }),
                )
                .child(
                    col()
                        .gap(3.0)
                        .child(label(format!("SLOT {}", index + 1), 10.0, 600.0, DIM))
                        .child(label(name, 18.0, 650.0, TEXT)),
                )
                .child(el().grow(1.0))
                .child(
                    el().size(27.0, 27.0)
                        .radius(14.0)
                        .fill(ca(color, 0.16))
                        .center()
                        .child(el().size(15.0, 15.0).radius(8.0).fill(crate::c(color))),
                ),
        )
        .child(editable_field(
            "Temperature",
            format!("{temperature:.0} F"),
            (temperature as f32 - 400.0) / 244.0,
            p.primary,
            p,
            slot,
            Field::Temperature,
            local,
        ))
        .child(editable_field(
            "Duration",
            format!("{duration:.0} s"),
            (duration as f32 - 15.0) / 105.0,
            p.secondary,
            p,
            slot,
            Field::Duration,
            local,
        ))
        .child(col().gap(6.0)
            .child(editable_field(
                "Vapor intensity",
                format!("{:.0}%", draft.intensity * 100.0),
                draft.intensity as f32,
                p.iris,
                p,
                slot,
                Field::Intensity,
                local,
            ))
            .child(row().gap(6.0).center_y().child(label("Presets", 10.5, 500.0, MUTED))
                .child(intensity_preset(slot, 0.25, p, local))
                .child(intensity_preset(slot, 0.5, p, local))
                .child(intensity_preset(slot, 0.75, p, local))
                .child(intensity_preset(slot, 1.0, p, local)))
            .child(label("Preset shortcuts; hardware supports finer control.", 10.0, 400.0, DIM)))
        .child(
            col()
                .radius(10.0)
                .padding(11.0)
                .fill(ca(TEXT, 0.025))
                .gap(8.0)
                .child(label("BOOST", 10.0, 600.0, DIM))
                .child(
                    row()
                        .gap(14.0)
                        .child(col().grow(1.0).child(editable_field(
                            "Temp",
                            format!("+{:.0} F", draft.boost_temp_f),
                            (draft.boost_temp_f as f32 - 1.0) / 35.0,
                            p.primary,
                            p,
                            slot,
                            Field::BoostTemperature,
                            local,
                        )))
                        .child(col().grow(1.0).child(editable_field(
                            "Time",
                            format!("+{:.0} s", draft.boost_time_s),
                            (draft.boost_time_s as f32 - 1.0) / 59.0,
                            p.secondary,
                            p,
                            slot,
                            Field::BoostTime,
                            local,
                        ))),
                ),
        )
        .child(
            col()
                .radius(10.0)
                .padding(11.0)
                .fill(ca(TEXT, 0.025))
                .gap(8.0)
                .child(
                    row()
                        .center_y()
                        .child(label("FLASH LIGHTING", 10.0, 600.0, DIM))
                        .child(el().grow(1.0))
                        .child(pill(format_badge, p.iris)),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(pill(mode, p.secondary))
                        .child(inactive("Solid color"))
                        .child(inactive("Native mood")),
                )
                .child(swatches)
                .child(mono(
                    model
                        .hex_text(slot)
                        .unwrap_or_else(|| format!("#{color:06X}")),
                    12.0,
                    TEXT,
                ))
                .child(label(format_note, 11.0, 400.0, MUTED)),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(pill(
                    state,
                    if dirty || saving {
                        p.iris
                    } else if active {
                        p.primary
                    } else {
                        p.secondary
                    },
                ))
                .child(el().grow(1.0))
                .child(if local {
                    el().h(32.0)
                        .px(8.0)
                        .radius(8.0)
                        .center()
                        .fill(ca(p.tint, 0.06))
                        .role("button")
                        .label(format!("Reset local draft slot {}", slot + 1))
                        .focusable(true)
                        .on_press(move |s: &mut State| {
                            let snap = s.bridge.snapshot();
                            if s.bridge.mode() == BridgeMode::Preview {
                                let _ = s.profile_model.reset_preview(&snap, slot);
                            } else {
                                let _ = s.profile_model.revert(slot);
                            }
                        })
                        .child(label("Revert draft", 11.0, 600.0, TEXT))
                } else {
                    inactive("Revert draft")
                })
                .child(inactive("Select saved"))
                .child(inactive("Save to flash")),
        )
        .child(label(save_note, 11.0, 400.0, DIM))
}

pub fn view(p: Palette, snap: &Snapshot, model: &ProfileViewModel) -> El {
    let is_connected = connected(snap);
    col().key("profiles-page").grow(1.0).w_full().gap(12.0)
        .scroll(ScrollSpec::default())
        .child(panel(p).w_full().padding(16.0).gap(9.0)
            .child(row().center_y().gap(12.0).child(tile("i",p.secondary,40.0))
                .child(col().gap(4.0)
                    .child(label(if is_connected {"Flash slot readback"} else {"Local profile examples"},18.0,650.0,TEXT))
                    .child(label(if is_connected {"Showing snapshot-backed slots and local draft values; device actions are disabled."} else {"Local editable examples. Nothing is connected or written to flash."},12.0,400.0,MUTED)))
                .child(el().grow(1.0)).child(pill("4 FLASH SLOTS",p.secondary)))
            .child(label("Only local draft edits are enabled. Select saved and Save to flash remain disabled.",12.0,400.0,DIM)))
        .child(row().w_full().gap(12.0).child(profile_card(p,0,snap,model)).child(profile_card(p,1,snap,model)))
        .child(row().w_full().gap(12.0).child(profile_card(p,2,snap,model)).child(profile_card(p,3,snap,model)))
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use rune::Runtime;
    #[test]
    fn profile_pointer_focus_and_adjustment_stay_local() {
        let snap = Snapshot::default();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(2);
        let mut rt = Runtime::new(
            state,
            crate::view,
            (1440.0, 900.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        for key in ["profile-focus-0", "profile-0-Temperature-plus"] {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        assert_eq!(rt.state.profile_model.focused_slot(), Some(0));
        assert_eq!(
            rt.state.profile_model.draft(0).unwrap().temp_f,
            snap.profiles[0].temp_f + 5.0
        );
        assert!(rt.state.profile_model.preview_active());
        assert_eq!(*rt.state.bridge.snapshot(), snap);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
    }
}
