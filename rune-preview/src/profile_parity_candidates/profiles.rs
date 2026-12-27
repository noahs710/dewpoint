use crate::engine_session::SessionMode;
use crate::palette::Palette;
use crate::profile_text_input_candidate::{ProfileField, ProfileTextEditor};
use crate::profile_view_model::{Denied, ProfileViewModel};
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use crate::{State, core_bridge::BridgeMode};
use dewpoint_core::codec::Rgb;
use dewpoint_core::profile::{Profile, ProfileLighting, ProfileLightingFormat};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use dewpoint_core::{
    fields::Family,
    lantern::{self, LanternKind, LedParams},
};
use rune::{El, ScrollSpec, TextStyle, col, el, row, text_input};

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
fn simulator_action(p: Palette, slot: u8, save: bool, enabled: bool) -> El {
    let caption = if save {
        "Save simulator slot"
    } else {
        "Select simulator slot"
    };
    if !enabled {
        return inactive(caption);
    }
    el().key(format!(
        "profile-{}-{slot}",
        if save { "save" } else { "select" }
    ))
    .h(32.0)
    .px(8.0)
    .radius(8.0)
    .center()
    .fill(ca(if save { p.primary } else { p.secondary }, 0.12))
    .border(1.0, ca(if save { p.primary } else { p.secondary }, 0.46))
    .hover(ca(p.primary, 0.23))
    .role("button")
    .label(format!("{caption} {}", slot + 1))
    .focusable(true)
    .on_press(move |s: &mut State| {
        if save {
            s.request_profile_save(slot);
        } else {
            s.request_profile_select(slot);
        }
    })
    .child(label(caption, 11.0, 600.0, TEXT))
}
fn editor_field(
    p: Palette,
    e: &ProfileTextEditor,
    slot: u8,
    field: ProfileField,
    enabled: bool,
) -> El {
    let key = match field {
        ProfileField::Name => "name",
        ProfileField::Hex => "hex",
    };
    let Some(value) = e.get(slot, field) else {
        return label("Text unavailable", 12.0, 400.0, DIM);
    };
    let generation = e.generation();
    text_input(
        value,
        TextStyle::new(
            if field == ProfileField::Name {
                16.0
            } else {
                12.0
            },
            600.0,
        ),
    )
    .key(format!("profile-{slot}-{key}-input"))
    .label(format!("Profile slot {} {key}", slot + 1))
    .single_line()
    .max_len(if field == ProfileField::Name { 29 } else { 7 })
    .required(true)
    .invalid(e.invalid(slot, field))
    .w(if field == ProfileField::Name {
        240.0
    } else {
        115.0
    })
    .h(31.0)
    .px(8.0)
    .radius(8.0)
    .align(rune::Align::Center)
    .align_y(rune::Align::Center)
    .fill(ca(p.base, 0.38))
    .border(1.0, ca(p.tint, 0.28))
    .backdrop_blur(rune::BackdropBlur::new(p.glass.sigma() * 0.55).saturate(1.38))
    .focus_border(crate::c(p.primary))
    .color(crate::c(TEXT))
    .disabled(!enabled)
    .on_edit_opt(move |s: &mut State| {
        let snap = s.bridge.snapshot();
        let preview = s.bridge.mode() == BridgeMode::Preview;
        let owned =
            s.bridge.owned_mode() == Some(SessionMode::SimulatorOnly) && !s.bridge.is_closed();
        s.profile_text.edit_mut(
            &s.profile_model,
            &snap,
            preview,
            owned,
            generation,
            slot,
            field,
        )
    })
    .on_input_change(move |s: &mut State, _| {
        let snap = s.bridge.snapshot();
        let preview = s.bridge.mode() == BridgeMode::Preview;
        let owned =
            s.bridge.owned_mode() == Some(SessionMode::SimulatorOnly) && !s.bridge.is_closed();
        let _ = s.profile_text.changed(
            &mut s.profile_model,
            &snap,
            preview,
            owned,
            generation,
            slot,
            field,
        );
    })
}
fn lighting_pick(
    p: Palette,
    slot: u8,
    label_text: &str,
    key: &str,
    intent: ProfileLighting,
    selected: bool,
    enabled: bool,
    preview_color: bool,
) -> El {
    let mut chip = el()
        .key(format!("profile-{slot}-{key}"))
        .h(28.0)
        .px(7.0)
        .radius(8.0)
        .center()
        .fill(ca(p.primary, if selected { 0.17 } else { 0.03 }))
        .border(1.0, ca(p.primary, if selected { 0.65 } else { 0.15 }))
        .child(label(
            label_text,
            11.0,
            550.0,
            if enabled || selected { TEXT } else { DIM },
        ));
    if enabled {
        chip = chip
            .role("button")
            .label(format!("Slot {} {label_text}", slot + 1))
            .checked(selected)
            .focusable(true)
            .hover(ca(p.primary, 0.19))
            .on_press(move |s: &mut State| {
                let snap = s.bridge.snapshot();
                let result = if preview_color && s.bridge.mode() == BridgeMode::Preview {
                    s.profile_model
                        .draft(slot)
                        .map(|d| d.color)
                        .ok_or(Denied::SlotUnavailable)
                        .and_then(|rgb| s.profile_model.set_preview_color(&snap, slot, rgb))
                } else if s.can_simulator_device_control() {
                    s.profile_model.set_lighting(slot, intent.clone())
                } else {
                    Err(Denied::ConnectionUnverified)
                };
                if result.is_ok() {
                    s.profile_text.reset_slot(&s.profile_model, &snap, slot);
                } else {
                    s.action_note =
                        Some(format!("Lighting draft denied: {:?}", result.unwrap_err()));
                }
            });
    }
    chip
}
fn supports_color(family: Option<Family>, format: ProfileLightingFormat) -> bool {
    matches!(
        (family, format),
        (Some(_), ProfileLightingFormat::Compact)
            | (
                Some(Family::Peak),
                ProfileLightingFormat::CborColor | ProfileLightingFormat::CborMood
            )
    )
}
fn mood_supported(
    draft: &Profile,
    saved: Option<&Profile>,
    family: Option<Family>,
    kind: LanternKind,
    params: &LedParams,
) -> bool {
    let (Some(saved), Some(family)) = (saved, family) else {
        return false;
    };
    let mut effective = draft.clone();
    effective.lighting_format = saved.lighting_format;
    effective.supports_native_mood(family, kind, params)
}
#[derive(Clone, Copy)]
enum MoodField {
    Speed,
    Intensity,
    Brightness,
}
fn adjust_mood(params: &LedParams, field: MoodField, dir: f32) -> LedParams {
    let mut p = params.clone();
    match field {
        MoodField::Speed => p.speed += dir * 0.25,
        MoodField::Intensity => p.intensity = (p.intensity + dir * 0.05).clamp(0.01, 1.0),
        MoodField::Brightness => p.brightness += dir * 0.05,
    }
    p.normalized()
}
fn mood_step(
    p: Palette,
    slot: u8,
    key: &str,
    field: MoodField,
    dir: f32,
    kind: LanternKind,
    params: &LedParams,
    draft: &Profile,
    saved: Option<&Profile>,
    family: Option<Family>,
    enabled: bool,
) -> El {
    let next = adjust_mood(params, field, dir);
    let available = enabled && mood_supported(draft, saved, family, kind, &next);
    lighting_pick(
        p,
        slot,
        if dir < 0.0 { "-" } else { "+" },
        key,
        ProfileLighting::Mood { kind, params: next },
        false,
        available,
        false,
    )
}
fn native_mood_panel(
    p: Palette,
    slot: u8,
    draft: &Profile,
    saved: Option<&Profile>,
    family: Option<Family>,
    enabled: bool,
) -> El {
    let ProfileLighting::Mood { kind, params } = &draft.lighting else {
        return el();
    };
    let supported = mood_supported(draft, saved, family, *kind, params);
    let mut grid = col().gap(4.0).w_full();
    for chunk in LanternKind::ALL.chunks(3) {
        let mut line = row().gap(4.0).w_full();
        for &choice in chunk {
            let can = enabled && mood_supported(draft, saved, family, choice, params);
            line = line.child(lighting_pick(
                p,
                slot,
                choice.name(),
                &format!("effect-{}", choice.id()),
                ProfileLighting::Mood {
                    kind: choice,
                    params: params.clone(),
                },
                choice == *kind,
                can,
                false,
            ));
        }
        grid = grid.child(line);
    }
    let mut palette_grid = col().gap(4.0).w_full();
    let mut palettes = vec![(None, "Effect default")];
    palettes.extend(lantern::PALETTES.iter().map(|v| (Some(v.id), v.name)));
    for chunk in palettes.chunks(3) {
        let mut line = row().gap(4.0).w_full();
        for &(id, name) in chunk {
            let mut next = params.clone();
            next.palette = id.map(str::to_owned);
            next = next.normalized();
            let can = enabled && mood_supported(draft, saved, family, *kind, &next);
            line = line.child(lighting_pick(
                p,
                slot,
                name,
                &format!("palette-{}", id.unwrap_or("default")),
                ProfileLighting::Mood {
                    kind: *kind,
                    params: next,
                },
                params.palette.as_deref() == id,
                can,
                false,
            ));
        }
        palette_grid = palette_grid.child(line);
    }
    let mut body = col()
        .gap(6.0)
        .w_full()
        .child(label("NATIVE EFFECT", 10.0, 650.0, DIM))
        .child(grid)
        .child(label(kind.description(), 11.0, 400.0, MUTED))
        .child(label("EFFECT PALETTE", 10.0, 650.0, DIM))
        .child(palette_grid);
    for (key, title, value, field) in [
        (
            "speed",
            "Speed",
            format!("{:.2}x", params.speed),
            MoodField::Speed,
        ),
        (
            "intensity",
            "Intensity",
            format!("{:.0}%", params.intensity * 100.),
            MoodField::Intensity,
        ),
        (
            "brightness",
            "Brightness",
            format!("{:.0}%", params.brightness * 100.),
            MoodField::Brightness,
        ),
    ] {
        body = body.child(
            row()
                .gap(5.0)
                .center_y()
                .child(label(title, 12.0, 500.0, MUTED))
                .child(el().grow(1.0))
                .child(mono(value, 12.0, TEXT))
                .child(mood_step(
                    p,
                    slot,
                    &format!("{key}-minus"),
                    field,
                    -1.0,
                    *kind,
                    params,
                    draft,
                    saved,
                    family,
                    enabled,
                ))
                .child(mood_step(
                    p,
                    slot,
                    &format!("{key}-plus"),
                    field,
                    1.0,
                    *kind,
                    params,
                    draft,
                    saved,
                    family,
                    enabled,
                )),
        );
    }
    let mut strip = row().gap(3.0).w_full().h(22.0);
    for sample in 0..14u64 {
        let frame = lantern::frame_with(*kind, draft.color, sample * 180, 0x5EED_DAB1, params);
        strip = strip.child(
            el().grow(1.0)
                .h_full()
                .radius(4.0)
                .fill(crate::c(rgb24(frame.rgb))),
        );
    }
    body.child(label(
        if supported {
            "NATIVE ENCODER: supported parameters"
        } else {
            "Not encodable with current observed format or parameters; save disabled"
        },
        11.0,
        500.0,
        if supported { p.primary } else { p.iris },
    ))
    .child(label(
        "LOCAL EFFECT PREVIEW - NOT DEVICE OUTPUT",
        10.0,
        600.0,
        DIM,
    ))
    .child(strip)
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
fn profile_card(
    p: Palette,
    index: usize,
    snap: &Snapshot,
    model: &ProfileViewModel,
    simulator_enabled: bool,
    editor: &ProfileTextEditor,
) -> El {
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
    let verified_demo =
        simulator_enabled && is_connected && snap.device.as_ref().is_some_and(|d| d.is_demo);
    let locked = snap.live.heating
        || snap.live.state.is_heating()
        || snap.session.active
        || snap.curve_run.is_some();
    let can_select =
        verified_demo && !locked && !active && model.saving_slot().is_none() && saved.is_some();
    let can_save = verified_demo && editor.permit_save(model, snap, slot);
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
    let save_note = if editor.invalid(slot, ProfileField::Name) {
        "Enter a nonempty name (up to 29 characters)"
    } else if editor.invalid(slot, ProfileField::Hex)
        && matches!(
            draft.lighting,
            ProfileLighting::Color | ProfileLighting::Mood { .. }
        )
    {
        "Enter exactly six hexadecimal color digits"
    } else if model.preview_active() && !is_connected {
        "Local preview only; never saved to a device"
    } else {
        match model.save_availability(snap, slot) {
            Ok(()) if verified_demo => "Ready for explicit simulator save; no physical write",
            Ok(()) => "Changes ready; physical writes are disabled",
            Err(d) => denied_text(d),
        }
    };
    let family = snap.device.as_ref().map(|d| d.family);
    let keeping = matches!(
        draft.lighting,
        ProfileLighting::Legacy | ProfileLighting::Preserve
    );
    let color_mode = matches!(draft.lighting, ProfileLighting::Color);
    let mood_mode = matches!(draft.lighting, ProfileLighting::Mood { .. });
    let color_supported = verified_demo && supports_color(family, format) && !saving;
    let native_params = LedParams::default();
    let native_available = verified_demo
        && !saving
        && mood_supported(draft, saved, family, LanternKind::Breathing, &native_params);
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
        if preview_allowed || verified_demo && explicit_color && !saving {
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
                    s.profile_text.reset_slot(&s.profile_model, &snap, slot);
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
                        .child(if preview_allowed || verified_demo {
                            editor_field(
                                p,
                                editor,
                                slot,
                                ProfileField::Name,
                                editor.allowed(
                                    model,
                                    snap,
                                    preview_allowed,
                                    verified_demo,
                                    slot,
                                    ProfileField::Name,
                                ),
                            )
                        } else {
                            label(name, 18.0, 650.0, TEXT)
                        }),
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
                        .child(lighting_pick(
                            p,
                            slot,
                            "Keep saved",
                            "mode-keep",
                            ProfileLighting::Preserve,
                            keeping,
                            verified_demo && !saving,
                            false,
                        ))
                        .child(lighting_pick(
                            p,
                            slot,
                            "Solid color",
                            "mode-color",
                            ProfileLighting::Color,
                            color_mode,
                            color_supported || preview_allowed,
                            preview_allowed,
                        ))
                        .child(lighting_pick(
                            p,
                            slot,
                            "Native mood",
                            "mode-mood",
                            ProfileLighting::Mood {
                                kind: LanternKind::Breathing,
                                params: native_params,
                            },
                            mood_mode,
                            native_available,
                            false,
                        )),
                )
                .child(swatches)
                .child(
                    if (color_mode || mood_mode) && (preview_allowed || verified_demo) {
                        editor_field(
                            p,
                            editor,
                            slot,
                            ProfileField::Hex,
                            editor.allowed(
                                model,
                                snap,
                                preview_allowed,
                                verified_demo,
                                slot,
                                ProfileField::Hex,
                            ),
                        )
                    } else {
                        mono(
                            model
                                .hex_text(slot)
                                .unwrap_or_else(|| format!("#{color:06X}")),
                            12.0,
                            TEXT,
                        )
                    },
                )
                .child(label(mode, 11.0, 500.0, DIM))
                .child(if mood_mode {
                    native_mood_panel(
                        p,
                        slot,
                        draft,
                        saved,
                        family,
                        verified_demo && !saving && !editor.invalid(slot, ProfileField::Hex),
                    )
                } else {
                    el()
                })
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
                            s.profile_text.reset_slot(&s.profile_model, &snap, slot);
                        })
                        .child(label("Revert draft", 11.0, 600.0, TEXT))
                } else {
                    inactive("Revert draft")
                })
                .child(simulator_action(p, slot, false, can_select))
                .child(simulator_action(p, slot, true, can_save)),
        )
        .child(label(save_note, 11.0, 400.0, DIM))
}

pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &ProfileViewModel,
    simulator_enabled: bool,
    editor: &ProfileTextEditor,
) -> El {
    let is_connected = connected(snap);
    col().key("profiles-page").grow(1.0).w_full().gap(12.0)
        .scroll(ScrollSpec::default())
        .child(panel(p).w_full().padding(16.0).gap(9.0)
            .child(row().center_y().gap(12.0).child(tile("i",p.secondary,40.0))
                .child(col().gap(4.0)
                    .child(label(if simulator_enabled {"Simulator slot readback"} else if is_connected {"Flash slot readback"} else {"Local profile examples"},18.0,650.0,TEXT))
                    .child(label(if simulator_enabled {"Snapshot-backed simulator slots and local drafts; physical device actions are disabled."} else if is_connected {"Showing snapshot-backed slots and local draft values; physical device actions are disabled."} else {"Local editable examples. Nothing is connected or written to flash."},12.0,400.0,MUTED)))
                .child(el().grow(1.0)).child(pill("4 FLASH SLOTS",p.secondary)))
            .child(label(if simulator_enabled {"Only this temporary simulator can select/save. No physical device or user store."} else {"Only local draft edits are enabled. Device select and save remain disabled."},12.0,400.0,DIM)))
        .child(row().w_full().gap(12.0).child(profile_card(p,0,snap,model,simulator_enabled,editor)).child(profile_card(p,1,snap,model,simulator_enabled,editor)))
        .child(row().w_full().gap(12.0).child(profile_card(p,2,snap,model,simulator_enabled,editor)).child(profile_card(p,3,snap,model,simulator_enabled,editor)))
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
    #[test]
    fn simulator_profile_pointer_save_and_select_confirm_readback() {
        use crate::{
            action_receipts::Finished,
            engine_session::{DisconnectReceipt, EngineSession},
            profile_view_model::Receipt,
        };
        use dewpoint_core::fields::Family;
        use std::time::{Duration, Instant};
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.frame(0.0);
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        fn wait(rt: &mut Runtime<State>, f: impl Fn(&State) -> bool) {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                rt.update(|s, _| {
                    s.refresh();
                });
                rt.frame(0.0);
                if f(&rt.state) {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "simulator profile receipt timeout: {:?}",
                    rt.state.action_note
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt = Runtime::new(
            state,
            crate::view,
            (1440.0, 1100.0),
            rune::Env::new(true, 1.0),
        );
        rt.update(|s, _| {
            s.request_connect_simulator(Family::Peak);
        });
        wait(&mut rt, |s| {
            s.can_simulator_device_control()
                && s.bridge.snapshot().live.temp_display_epoch.is_some()
        });
        rt.update(|s, _| s.page(2));
        rt.frame(0.0);
        let before = rt.state.bridge.snapshot();
        assert!(before.device.as_ref().unwrap().is_demo);
        assert!(!before.live.heating);
        let initial_active = before.active_slot;
        let slot = if initial_active == Some(0) { 1 } else { 0 };
        let previous = before
            .profiles
            .iter()
            .find(|x| x.slot == slot)
            .unwrap()
            .duration_s;
        click(&mut rt, &format!("profile-{slot}-Duration-plus"));
        assert_eq!(
            rt.state.profile_model.draft(slot).unwrap().duration_s,
            previous + 5.0
        );
        assert_eq!(rt.state.bridge.snapshot().profiles, before.profiles);
        click(&mut rt, &format!("profile-save-{slot}"));
        wait(&mut rt, |s| {
            s.last_tracked.is_some() && s.bridge.pending_count() == 0
        });
        assert!(matches!(
            rt.state.last_tracked,
            Some(Finished::Profile(Receipt::Confirmed))
        ));
        let committed = rt.state.bridge.snapshot();
        assert_eq!(committed.active_slot, initial_active);
        assert_eq!(
            committed
                .profiles
                .iter()
                .find(|x| x.slot == slot)
                .unwrap()
                .duration_s,
            previous + 5.0
        );
        assert!(!rt.state.profile_model.is_dirty(slot));
        click(&mut rt, &format!("profile-select-{slot}"));
        wait(&mut rt, |s| {
            s.bridge.snapshot().active_slot == Some(slot) && s.bridge.pending_count() == 0
        });
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(crate::core_bridge::ActionOutcome::EngineAccepted)
        ));
        assert!(!rt.state.bridge.snapshot().live.heating);
        drop(rt);
        let report = owner.shutdown(Duration::from_secs(3)).unwrap();
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::EngineAccepted {
                snapshot_status: ConnStatus::Disconnected,
                ..
            }
        ));
    }
    #[test]
    fn offline_profile_name_pointer_and_text_are_local() {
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
        let (x, y) = rt.find("profile-0-name-input").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..Default::default()
            },
        });
        rt.key(rune::KeyEvent {
            key: rune::Key::Text("Local profile label".into()),
            mods: Default::default(),
        });
        rt.frame(0.0);
        assert_eq!(
            rt.state.profile_model.draft(0).unwrap().name,
            "Local profile label"
        );
        assert_eq!(*rt.state.bridge.snapshot(), snap);
        assert!(rt.state.last_action.is_none());
        assert!(
            !rt.state
                .profile_text
                .permit_save(&rt.state.profile_model, &snap, 0)
        );
    }
    #[test]
    fn native_effect_selector_matches_authoritative_format_and_encoder() {
        let mut saved = Profile::default_slot(0);
        let draft = saved.clone();
        let params = LedParams::default();
        saved.lighting_format = ProfileLightingFormat::CborColor;
        assert!(mood_supported(
            &draft,
            Some(&saved),
            Some(Family::Peak),
            LanternKind::Breathing,
            &params
        ));
        assert!(!mood_supported(
            &draft,
            Some(&saved),
            Some(Family::Peak),
            LanternKind::Glitter,
            &params
        ));
        assert!(!mood_supported(
            &draft,
            Some(&saved),
            Some(Family::Proxy),
            LanternKind::Breathing,
            &params
        ));
        saved.lighting_format = ProfileLightingFormat::Compact;
        assert!(!mood_supported(
            &draft,
            Some(&saved),
            Some(Family::Peak),
            LanternKind::Breathing,
            &params
        ));
        assert!(supports_color(Some(Family::Peak), saved.lighting_format));
        saved.lighting_format = ProfileLightingFormat::Opaque;
        assert!(!supports_color(Some(Family::Peak), saved.lighting_format));
    }
}
