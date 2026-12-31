use crate::bound_pages::PageFeedback;
use crate::settings_nav::control_surface;
use crate::engine_session::SessionMode;
use crate::live_device_control_candidate::ControlKey;
use crate::palette::Palette;
use crate::profile_text_input_candidate::{ProfileField, ProfileTextEditor};
use crate::profile_view_model::{Denied, ProfileViewModel, xl_authoring_available};
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use crate::{State, core_bridge::BridgeMode};
use dewpoint_core::codec::Rgb;
use dewpoint_core::fields::{DeviceFamily, PEAK_XL_INTENSITY};
use dewpoint_core::profile::{Profile, ProfileCaps, ProfileLighting, ProfileLightingFormat};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use dewpoint_core::{
    fields::Family,
    lantern::{self, LanternKind, LedParams},
};
use rune::{El, ScrollSpec, TextStyle, col, el, row};

const SWATCHES: [u32; 8] = [
    0xc9f25a, 0x5fe3d8, 0x9c7bff, 0xff6fb5, 0xffd166, 0x58e08f, 0x7aa7ff, 0xf0f4fc,
];
fn scope_current(state: &State, expected: Option<&ControlKey>, snapshot: &Snapshot) -> bool {
    match expected {
        Some(key) => state.live_device_control_key(snapshot).as_ref() == Some(key),
        None => state.bridge.mode() == BridgeMode::Preview || state.can_simulator_device_control(),
    }
}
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
impl Field {
    fn key_name(self) -> &'static str {
        match self {
            Field::Temperature => "Temperature",
            Field::Duration => "Duration",
            Field::Intensity => "Intensity",
            Field::BoostTemperature => "BoostTemperature",
            Field::BoostTime => "BoostTime",
        }
    }
}
fn adjust(p: &mut Profile, field: Field, direction: f64) {
    match field {
        Field::Temperature => p.temp_f = (p.temp_f + direction * 5.0).clamp(dewpoint_core::fields::UI_TEMP_MIN_F, dewpoint_core::fields::PROFILE_AUTHOR_TEMP_MAX_F),
        Field::Duration => p.duration_s = (p.duration_s + direction * 5.0).clamp(15.0, 120.0),
        Field::Intensity => {
            // A stale click on a standard control cannot coerce an XL value
            // rendered by a newer snapshot down to 100%.
            if (0.0..=1.0).contains(&p.intensity) {
                p.intensity = (p.intensity + direction * 0.05).clamp(0.0, 1.0);
            }
        },
        Field::BoostTemperature => p.boost_temp_f = (p.boost_temp_f + direction).clamp(1.0, 36.0),
        Field::BoostTime => p.boost_time_s = (p.boost_time_s + direction).clamp(1.0, 60.0),
    }
}
fn step_button(
    slot: u8,
    kind: Field,
    dir: f64,
    title: &str,
    p: Palette,
    live_key: Option<&ControlKey>,
) -> El {
    let field_name = kind.key_name();
    let live_key = live_key.cloned();
    control_surface(el().size(30., 30.).center(),p,false,true)
    .key(format!("profile-{slot}-{}-{}",field_name,if dir < 0.0 { "minus" } else { "plus" }))
    .role("button")
    .label(format!(
        "{} local {}",
        if dir < 0.0 { "Decrease" } else { "Increase" },
        field_name
    ))
    .focusable(true)
    .on_press(move |s: &mut State| {
        let snap = s.bridge.snapshot();
        if !scope_current(s, live_key.as_ref(), &snap) {
            return;
        }
        let before=s.profile_model.draft(slot).cloned();
        let result=if s.bridge.mode()==BridgeMode::Preview {
            s.profile_model.edit_preview_fields(&snap,slot,|p|adjust(p,kind,dir))
        }else{s.profile_model.edit_fields(slot,|p|adjust(p,kind,dir))};
        if result.is_ok() && before.as_ref()!=s.profile_model.draft(slot) {
            crate::challenges::record(s,crate::challenges::Activity::Draft);
        }
    })
    .child(label(title, 13.0, 650.0, TEXT))
}
fn intensity_preset(slot: u8, value: f64, current: f64, p: Palette, live_key: Option<&ControlKey>) -> El {
    let live_key = live_key.cloned();
    // These four presets are exactly representable in both supported wire
    // formats (quarters of one, including Proxy's 1/256 quantization).
    let selected = current == value;
    let is_xl = value == PEAK_XL_INTENSITY;
    control_surface(el().h(30.).px(10.).center(),p,selected,true)
        .key(format!("profile-{}-intensity-preset-{}", slot, (value * 100.0) as u32))
        .role("button")
        .label(if is_xl { "Select XL vapor mode".into() } else { format!("Set vapor intensity to {:.0}%", value * 100.0) })
        .checked(selected)
        .focusable(true)
        .on_press(move |s: &mut State| {
            let snap = s.bridge.snapshot();
            if !scope_current(s, live_key.as_ref(), &snap) || (is_xl && !xl_authoring_available(&snap)) {
                return;
            }
            let changed=s.profile_model.draft(slot).is_some_and(|d|d.intensity!=value);
            let result=if s.bridge.mode()==BridgeMode::Preview{
                s.profile_model.edit_preview_fields(&snap,slot,|p|p.intensity=value)
            }else{s.profile_model.edit_fields(slot,|p|p.intensity=value)};
            if changed && result.is_ok(){crate::challenges::record(s,crate::challenges::Activity::Draft);}
        })
        .child(label(if is_xl { "XL".into() } else { format!("{:.0}%", value * 100.0) }, 11.0, 600.0, TEXT))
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
    live_key: Option<&ControlKey>,
) -> El {
    let mut header = row()
        .gap(6.)
        .center_y().w_full().min_w(0.).flex_wrap()
        .child(label(title, 13., 500., TEXT).wrap())
        .child(el().grow(1.0))
        .child(mono(value, 14., if local { TEXT } else { color }));
    if local {
        header = header
            .child(step_button(slot, kind, -1.0, "-", p, live_key))
            .child(step_button(slot, kind, 1.0, "+", p, live_key));
    }
    col()
        .w_full()
        .gap(6.0)
        .child(header)
        .child(track(frac, color))
}
fn simulator_action(
    p: Palette,
    slot: u8,
    save: bool,
    enabled: bool,
    live_key: Option<&ControlKey>,
) -> El {
    let live_key = live_key.cloned();
    let caption = match (live_key.is_some(), save) {
        (true, true) => "Save to Flash",
        (true, false) => "Select Saved",
        (false, true) => "Save Simulator Slot",
        (false, false) => "Select Simulator Slot",
    };
    if !enabled {
        return inactive(caption).role("button").label(caption).aria_disabled(true).disabled(true);
    }
    control_surface(el().h(32.).px(10.).center(),p,save,true)
    .key(format!("profile-{}-{slot}",if save { "save" } else { "select" }))
    .role("button")
    .label(format!("{caption} {}", slot + 1))
    .focusable(true)
    .on_press(move |s: &mut State| {
        if let Some(key) = &live_key {
            if save {
                s.request_live_profile_save(key, slot);
            } else {
                s.request_live_profile_select(key, slot);
            }
        } else if save {
            s.request_profile_save(slot);
        } else {
            s.request_profile_select(slot);
        }
    })
    .child(label(caption, 12., 650., TEXT))
}
fn editor_field(
    p: Palette,
    e: &ProfileTextEditor,
    slot: u8,
    field: ProfileField,
    enabled: bool,
    live_key: Option<&ControlKey>,
) -> El {
    let key = match field {
        ProfileField::Name => "name",
        ProfileField::Hex => "hex",
    };
    let Some(value) = e.get(slot, field) else {
        return label("Text unavailable", 12.0, 400.0, DIM);
    };
    let generation = e.generation();
    let edit_key = live_key.cloned();
    let change_key = live_key.cloned();
    crate::text_fields::single_line(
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
    .max_len(if field == ProfileField::Name { 29 } else { 7 })
    .required(true)
    .invalid(e.invalid(slot, field))
    .w(if field == ProfileField::Name { 240. } else { 120. })
    .min_w(0.)
    .h(34.)
    .px(8.0)
    .radius(8.0)
    .align(rune::Align::Start)
    .align_y(rune::Align::Center)
    .fill(ca(TEXT,0.055))
    .border(1., ca(TEXT, 0.14))
    .focus_border(crate::c(p.primary))
    .color(crate::c(TEXT))
    .disabled(!enabled)
    .on_edit_opt(move |s: &mut State| {
        let snap = s.bridge.snapshot();
        let preview = s.bridge.mode() == BridgeMode::Preview;
        let owned =
            s.bridge.owned_mode() == Some(SessionMode::SimulatorOnly) && !s.bridge.is_closed();
        let owned_live = edit_key
            .as_ref()
            .is_some_and(|k| s.live_device_control_key(&snap).as_ref() == Some(k));
        s.profile_text.edit_mut_scoped(
            &s.profile_model,
            &snap,
            preview,
            owned,
            owned_live,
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
        let owned_live = change_key
            .as_ref()
            .is_some_and(|k| s.live_device_control_key(&snap).as_ref() == Some(k));
        let _ = s.profile_text.changed_scoped(
            &mut s.profile_model,
            &snap,
            preview,
            owned,
            owned_live,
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
    live_key: Option<&ControlKey>,
) -> El {
    let live_key = live_key.cloned();
    let mut chip = control_surface(el().h(30.).px(9.).center(),p,selected,enabled)
        .key(format!("profile-{slot}-{key}"))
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
            .with_feedback(p.primary, true)
            .on_press(move |s: &mut State| {
                let snap = s.bridge.snapshot();
                let result = if preview_color && s.bridge.mode() == BridgeMode::Preview {
                    s.profile_model
                        .draft(slot)
                        .map(|d| d.color)
                        .ok_or(Denied::SlotUnavailable)
                        .and_then(|rgb| s.profile_model.set_preview_color(&snap, slot, rgb))
                } else if scope_current(s, live_key.as_ref(), &snap)
                    && s.bridge.mode() != BridgeMode::Preview
                {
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
fn animation_name(anim: u8) -> &'static str {
    match anim {
        1 => "Steady",
        5 => "Breathing",
        6 => "Rising",
        7 => "Circling",
        21 => "Circling slow",
        _ => "Animation",
    }
}
/// Compact RGB lumaAnim picker for families with raw animation (Proxy); Peak has no raw animation.
fn animation_pick(
    p: Palette,
    slot: u8,
    anim: u8,
    selected: bool,
    enabled: bool,
    live_key: Option<&ControlKey>,
) -> El {
    let live_key = live_key.cloned();
    let text = animation_name(anim);
    let mut chip = control_surface(el().h(30.).px(9.).center(),p,selected,enabled)
        .key(format!("profile-{slot}-anim-{anim}"))
        .child(label(text, 10.5, 550.0, if enabled || selected { TEXT } else { DIM }));
    if enabled {
        chip = chip
            .role("button")
            .label(format!("Slot {} LED animation {text}", slot + 1))
            .checked(selected)
            .focusable(true)
            .with_feedback(p.iris, true)
            .on_press(move |s: &mut State| {
                let snap = s.bridge.snapshot();
                if !scope_current(s, live_key.as_ref(), &snap) || s.bridge.mode() == BridgeMode::Preview {
                    return;
                }
                if let Err(e) = s.profile_model.set_animation(slot, anim) {
                    s.action_note = Some(format!("Animation draft denied: {e:?}"));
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
            | (
                Some(Family::Proxy),
                ProfileLightingFormat::ToadCborColor | ProfileLightingFormat::ToadCborMood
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
    live_key: Option<&ControlKey>,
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
        live_key,
    )
}
fn native_mood_panel(
    p: Palette,
    slot: u8,
    draft: &Profile,
    saved: Option<&Profile>,
    family: Option<Family>,
    enabled: bool,
    live_key: Option<&ControlKey>,
) -> El {
    let ProfileLighting::Mood { kind, params } = &draft.lighting else {
        return el();
    };
    let supported = mood_supported(draft, saved, family, *kind, params);
    let mut grid = col().gap(6.).w_full().min_w(0.);
    for chunk in LanternKind::ALL.chunks(3) {
        let mut line = row().gap(6.).w_full().min_w(0.).flex_wrap();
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
                live_key,
            ));
        }
        grid = grid.child(line);
    }
    let mut palette_grid = col().gap(6.).w_full().min_w(0.);
    let mut palettes = vec![(None, "Effect default")];
    palettes.extend(lantern::PALETTES.iter().map(|v| (Some(v.id), v.name)));
    for chunk in palettes.chunks(3) {
        let mut line = row().gap(6.).w_full().min_w(0.).flex_wrap();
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
                live_key,
            ));
        }
        palette_grid = palette_grid.child(line);
    }
    let mut body = col()
        .gap(6.0)
        .w_full()
        .child(label("Native Effect", 13., 600., TEXT))
        .child(grid)
        .child(label(kind.description(), 12., 400., MUTED).wrap())
        .child(label("Effect Palette", 13., 600., TEXT))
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
                    live_key,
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
                    live_key,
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
            "Native Encoder: Supported Parameters"
        } else {
            "Not encodable with current observed format or parameters; save disabled"
        },
        11.0,
        500.0,
        if supported { p.primary } else { p.iris },
    ))
    .child(label(
        "Local Effect Preview · Not Device Output",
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
        Denied::SlotUnavailable => "Slot changed or unavailable",
        Denied::ConnectionUnverified => "Connection identity not verified",
        Denied::SessionLocked => "Locked during active session or curve",
        Denied::SavePending => "A flash save is pending",
        Denied::DraftConflict => "Slot changed. Revert the draft to reload.",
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
    live_key: Option<&ControlKey>,
    pending: Option<crate::core_bridge::PendingDevice>,
    card_width: f32,
) -> El {
    let compact = card_width < 520.;
    let slot = index as u8;
    let ui_family = snap.device_family();
    let is_connected = connected(snap);
    let saved = model.saved(slot);
    if is_connected && (saved.is_none() || model.draft(slot).is_none()) {
        return panel(p)
            .grow(1.0)
            .padding(16.0)
            .gap(12.0)
            .child(label(format!("Slot {}", index + 1), 12., 600., MUTED))
            .child(label("Slot readback unavailable", 18.0, 650.0, TEXT))
            .child(label(
                "No existing device settings are assumed. Explicit controls are unavailable.",
                12.0,
                400.0,
                MUTED,
            ))
            .child(inactive("Select Saved"))
            .child(inactive("Save to Flash"));
    }
    let fallback = Profile::default_slot(slot);
    let draft = model.draft(slot).unwrap_or(&fallback);
    let name = draft.name.as_str();
    let temperature = draft.temp_f;
    let duration = draft.duration_s;
    let color = rgb24(draft.color);
    let preview_allowed =
        snap.connection.status == ConnStatus::Disconnected && snap.device.is_none();
    let verified_live = live_key.is_some_and(|k| k.physical())
        && is_connected
        && snap.device.as_ref().is_some_and(|d| !d.is_demo);
    let local = preview_allowed || simulator_enabled || verified_live;
    let focused = model.focused_slot() == Some(slot);
    let format = saved
        .map(|q| q.lighting_format)
        .unwrap_or(ProfileLightingFormat::Unknown);
    let lighting_note=match format {
        ProfileLightingFormat::Opaque=>Some("This lighting format can only be preserved."),
        ProfileLightingFormat::Unknown if ui_family.puffco()==Some(Family::Proxy)=>Some("Proxy lighting format unverified · Connect to check animations."),
        ProfileLightingFormat::ToadCborMood | ProfileLightingFormat::CborMood if matches!(draft.lighting,ProfileLighting::Preserve | ProfileLighting::Legacy)=>Some("The saved effect will be preserved."),
        _=>None,
    };
    let active = is_connected && snap.active_slot == Some(slot);
    let verified_demo =
        simulator_enabled && is_connected && snap.device.as_ref().is_some_and(|d| d.is_demo);
    let verified_device = verified_demo || verified_live;
    let select_result = model.request_select(snap, slot);
    let can_select = verified_device && select_result.is_ok();
    // The draft editor and the active flash register are distinct. The number
    // tile is an intuitive alternative to the explicit Select saved button,
    // but only when that exact same scoped selection is currently available.
    let select_key = live_key.cloned();
    let select_note = if !is_connected || active || (!verified_device && pending.is_none()) {
        None
    } else if !verified_device {
        Some(if pending.is_some() {
            "Selection paused while a device action is pending."
        } else if snap.live.stale {
            "Selection paused until live telemetry is verified."
        } else if snap.scan.scanning || snap.session.active || snap.live.heating
            || snap.live.state.is_heating() || snap.curve_run.is_some() {
            "Selection paused while the device is busy."
        } else {
            "Selection requires a verified, idle device connection."
        })
    } else {
        select_result.err().map(denied_text)
    };
    let can_save = verified_device && editor.permit_save(model, snap, slot);
    let dirty = model.is_dirty(slot) && (is_connected || model.preview_active());
    let saving = model.saving_slot() == Some(slot);
    let conflicted = model.is_conflicted(slot);
    let state = if !is_connected {
        if model.preview_active() && dirty {
            "Local-only draft"
        } else {
            "Offline defaults"
        }
    } else if saving {
        "Save pending"
    } else if conflicted {
        "Device changed / draft retained"
    } else if dirty {
        "Unsaved draft"
    } else if active {
        "Active saved"
    } else {
        "Saved slot"
    };
    let save_note = if !dirty && !conflicted && !editor.invalid(slot,ProfileField::Name) && !editor.invalid(slot,ProfileField::Hex) {
        ""
    } else if conflicted {
        denied_text(Denied::DraftConflict)
    } else if editor.invalid(slot, ProfileField::Name) {
        "Enter a nonempty name (up to 29 characters)"
    } else if editor.invalid(slot, ProfileField::Hex)
        && matches!(
            draft.lighting,
            ProfileLighting::Color | ProfileLighting::Mood { .. }
        )
    {
        "Enter exactly six hexadecimal color digits"
    } else if !is_connected {
        ""
    } else {
        match model.save_availability(snap, slot) {
            Err(Denied::ConnectionUnverified) if preview_allowed => "",
            Ok(()) if verified_demo => "",
            Ok(()) if verified_live => "",
            Ok(()) => "Changes ready; physical writes are disabled",
            Err(d) => denied_text(d),
        }
    };
    let family = snap.device.as_ref().map(|d| d.family);
    let caps: Option<ProfileCaps> = ui_family.puffco().map(Family::profile_caps);
    let boost_visible = caps.is_none_or(|c| c.boost);
    let observed_or_draft_xl = ui_family.puffco() == Some(Family::Peak) && draft.intensity == PEAK_XL_INTENSITY;
    let authored_xl = observed_or_draft_xl && saved.is_none_or(|base| base.intensity != PEAK_XL_INTENSITY);
    let can_author_xl = verified_device && xl_authoring_available(snap);
    let standard_intensity = (0.0..=1.0).contains(&draft.intensity);
    let raw_animation = caps.is_some_and(|c| c.raw_animation) && format == ProfileLightingFormat::Compact;
    let keeping = matches!(
        draft.lighting,
        ProfileLighting::Legacy | ProfileLighting::Preserve
    );
    let color_mode = matches!(draft.lighting, ProfileLighting::Color);
    let mood_mode = matches!(draft.lighting, ProfileLighting::Mood { .. });
    let color_supported = verified_device && supports_color(family, format) && !saving;
    let native_params = LedParams::default();
    let proxy_numeric = matches!(format, ProfileLightingFormat::ToadCborColor | ProfileLightingFormat::ToadCborMood);
    let native_kind = if proxy_numeric { LanternKind::Rainbow } else { LanternKind::Breathing };
    let native_available = verified_device
        && !saving
        && mood_supported(draft, saved, family, native_kind, &native_params);
    let mut swatches = row().center_y().gap(6.).w_full().min_w(0.).flex_wrap();
    let explicit_color=matches!(draft.lighting,ProfileLighting::Color|ProfileLighting::Mood{..});
    let editable_color=preview_allowed || verified_device && explicit_color && !saving;
    for swatch in SWATCHES {
        let mut chip=crate::settings_nav::color_swatch(swatch,swatch==color,editable_color)
            .key(format!("profile-{slot}-swatch-{swatch:06X}"))
            .label(format!("Local color #{swatch:06X} for slot {}",slot+1));
        if editable_color {
            let expected=live_key.cloned();
            chip=chip
                .on_press(move |s: &mut State| {
                    let rgb = Rgb::steady((swatch >> 16) as u8, (swatch >> 8) as u8, swatch as u8);
                    let snap = s.bridge.snapshot();
                    if !scope_current(s, expected.as_ref(), &snap) {
                        return;
                    }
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
    let tiled=p.arrangement==2;
    let mut header=row().key(format!("profile-header-{slot}")).w_full().min_w(0.).flex_wrap().gap(10.).center_y();
    if !tiled {
        header=header.child(
                    tile(&(index + 1).to_string(), color, 38.)
                        .key(format!("profile-focus-{slot}"))
                        .role("button")
                        .label(if can_select {
                            format!("Select saved slot {}", slot + 1)
                        } else {
                            format!("Focus local draft slot {}", slot + 1)
                        })
                        .checked(if is_connected { active } else { focused })
                        .border(if active || (!is_connected && focused) { 2.0 } else { 1.0 }, ca(p.primary, if active || (!is_connected && focused) { 0.86 } else { 0.20 }))
                        .focusable(true)
                        .with_feedback(p.primary, true)
                        .on_press(move |s: &mut State| {
                            let snap = s.bridge.snapshot();
                            let _ = s.profile_model.focus_draft(&snap, slot);
                            if can_select {
                                if let Some(key) = &select_key {
                                    s.request_live_profile_select(key, slot);
                                } else {
                                    s.request_profile_select(slot);
                                }
                            }
                        })
        );
    }
    header=header.child(if preview_allowed || verified_device {
                            editor_field(
                                p,
                                editor,
                                slot,
                                ProfileField::Name,
                                editor.allowed_scoped(
                                    model,
                                    snap,
                                    preview_allowed,
                                    verified_demo,
                                    verified_live,
                                    slot,
                                    ProfileField::Name,
                                ),
                                live_key,
                            )
                        } else {
                            label(name, 18.0, 650.0, TEXT)
                        }).child(el().grow(1.0));
    if pending == Some(crate::core_bridge::PendingDevice::SelectSlot(slot)) {
        header=header.child(
                    pill("SELECTING…", p.secondary)
                        .key(format!("profile-select-{slot}"))
                        .role("button")
                        .label(format!("Selecting saved slot {}; awaiting response", slot + 1))
                        .aria_disabled(true).disabled(true)
        );
    }else if !active && (simulator_enabled || live_key.is_some()){
        header=header.child(simulator_action(p,slot,false,can_select,live_key));
    }
    let mut toolbar=row().key(format!("profile-action-toolbar-{slot}")).min_w(0.).flex_wrap().gap(6.).center_y();
    if !tiled || conflicted || saving {
        toolbar=toolbar.child(pill(
                    state,
                    if dirty || saving || conflicted {
                        p.iris
                    } else if active {
                        p.primary
                    } else {
                        p.secondary
                    },
                ))
                .child(el().grow(1.0));
    }
    if !tiled || dirty || conflicted || editor.invalid(slot,ProfileField::Hex) || editor.invalid(slot,ProfileField::Name) {
        toolbar=toolbar.child(if local {
                    let expected = live_key.cloned();
                    control_surface(el().h(32.).px(10.).center(),p,false,true)
                        .role("button")
                        .label(format!("Reset local draft slot {}", slot + 1))
                        .focusable(true)
                        .on_press(move |s: &mut State| {
                            let snap = s.bridge.snapshot();
                            if !scope_current(s, expected.as_ref(), &snap) {
                                return;
                            }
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
                });
    }
    if simulator_enabled || live_key.is_some(){
        toolbar=toolbar.child(simulator_action(p,slot,true,can_save,live_key));
    }
    let mut card=panel(p).key(format!("profile-editor-{slot}")).grow(1.).min_w(0.).padding(16.).gap(10.);
    card=if tiled{card.child(header.child(toolbar))}else{card.child(header).child(toolbar.w_full())};
    for note in [Some(save_note),select_note].into_iter().flatten().filter(|n|!n.is_empty()){
        card=card.child(label(note,12.,450.,MUTED).w_full().wrap());
    }
    let session = if compact {col()}else{row()};
    card.child(el().w_full().h(1.).fill(ca(TEXT,0.10)))
        .child(session.w_full().min_w(0.).gap(16.)
        .child(col().min_w(0.).grow(1.)
        .child(editable_field(
            "Temperature",
            format!("{temperature:.0}°F"),
            ((temperature - dewpoint_core::fields::UI_TEMP_MIN_F) / (dewpoint_core::fields::PROFILE_AUTHOR_TEMP_MAX_F - dewpoint_core::fields::UI_TEMP_MIN_F)).clamp(0.0, 1.0) as f32,
            p.primary,
            p,
            slot,
            Field::Temperature,
            local,
            live_key,
        )))
        .child(col().min_w(0.).grow(1.).child(editable_field(
            "Duration",
            format!("{duration:.0} s"),
            (duration as f32 - 15.0) / 105.0,
            p.secondary,
            p,
            slot,
            Field::Duration,
            local,
            live_key,
        ))))
        .child(if caps.is_none_or(|c| c.vapor_intensity) {
            col()
                .gap(6.0)
                .child(editable_field(
                    ui_family.vapor_label(),
                    if observed_or_draft_xl {
                        if authored_xl { "XL (draft)".into() } else { "XL (saved)".into() }
                    } else {
                        format!("{:.0}%", draft.intensity * 100.0)
                    },
                    draft.intensity as f32,
                    p.iris,
                    p,
                    slot,
                    Field::Intensity,
                    local && standard_intensity,
                    live_key,
                ))
                .child(if local {
                    col().gap(4.0)
                        .child(row().w_full().min_w(0.).flex_wrap().gap(6.).center_y().child(label("Presets", 12., 500., MUTED))
                            .child(intensity_preset(slot, 0.25, draft.intensity, p, live_key))
                            .child(intensity_preset(slot, 0.5, draft.intensity, p, live_key))
                            .child(intensity_preset(slot, 0.75, draft.intensity, p, live_key))
                            .child(intensity_preset(slot, 1.0, draft.intensity, p, live_key))
                            .child(if can_author_xl { intensity_preset(slot, PEAK_XL_INTENSITY, draft.intensity, p, live_key) } else { el() }))
                        .child(if observed_or_draft_xl || can_author_xl { label(if observed_or_draft_xl {
                            if can_author_xl { "XL is a separate preset; choose 0-100% to leave XL." }
                            else { "XL preserved · New XL edits require 3DXL." }
                        } else { "XL requires 3DXL." }, 10.0, 400.0, DIM).wrap() } else { el() })
                } else {
                    label("Read-only profile value.", 11.5, 400., MUTED)
                })
        } else {
            el()
        })
        .child(if boost_visible {
            col()
                .w_full().min_w(0.)
                .gap(8.)
                .child(el().w_full().h(1.).fill(ca(TEXT, 0.10)))
                .child(label("Boost", 15., 650., TEXT))
                .child(
                    (if compact { col() } else { row() }).w_full().min_w(0.)
                        .gap(12.)
                        .child(col().grow(1.).min_w(0.).child(editable_field(
                            "Temperature",
                            format!("+{:.0}°F", draft.boost_temp_f),
                            (draft.boost_temp_f as f32 - 1.0) / 35.0,
                            p.primary,
                            p,
                            slot,
                            Field::BoostTemperature,
                            local,
                            live_key,
                        )))
                        .child(col().grow(1.).min_w(0.).child(editable_field(
                            "Time",
                            format!("+{:.0} s", draft.boost_time_s),
                            (draft.boost_time_s as f32 - 1.0) / 59.0,
                            p.secondary,
                            p,
                            slot,
                            Field::BoostTime,
                            local,
                            live_key,
                        ))),
                )
        } else {
            el()
        })
        .child(
            col().w_full().min_w(0.)
                .gap(8.)
                .child(el().w_full().h(1.).fill(ca(TEXT, 0.10)))
                .child(
                    row().w_full().min_w(0.).flex_wrap()
                        .center_y()
                        .child(label("Flash Lighting", 17., 650., TEXT))
                        .child(el().grow(1.0))
                        ,
                )
                .child(
                    row().w_full().min_w(0.).flex_wrap()
                        .gap(6.)
                        .child(lighting_pick(
                            p,
                            slot,
                            "Keep saved",
                            "mode-keep",
                            ProfileLighting::Preserve,
                            keeping,
                            verified_device && !saving,
                            false,
                            live_key,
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
                            live_key,
                        ))
                        .child(if ui_family.puffco() == Some(Family::Proxy) && !proxy_numeric {
                            el()
                        } else {
                            lighting_pick(
                                p,
                                slot,
                                "Native mood",
                                "mode-mood",
                                ProfileLighting::Mood {
                                    kind: native_kind,
                                    params: native_params,
                                },
                                mood_mode,
                                native_available,
                                false,
                                live_key,
                            )
                        }),
                )
                .child(swatches)
                .child(if raw_animation && (color_mode || preview_allowed) {
                    let anims: &[u8] = caps.map(|c| c.animations).unwrap_or(&[]);
                    let mut row_anims = row().w_full().min_w(0.).flex_wrap().gap(6.);
                    for &anim in anims {
                        row_anims = row_anims.child(animation_pick(
                            p,
                            slot,
                            anim,
                            draft.color.anim == anim,
                            verified_device && color_mode && !saving,
                            live_key,
                        ));
                    }
                    col()
                        .gap(5.0)
                        .child(label("LED Animation", 12., 600., TEXT))
                        .child(row_anims)
                } else {
                    el()
                })
                .child(
                    if (color_mode || mood_mode) && (preview_allowed || verified_device) {
                        editor_field(
                            p,
                            editor,
                            slot,
                            ProfileField::Hex,
                            editor.allowed_scoped(
                                model,
                                snap,
                                preview_allowed,
                                verified_demo,
                                verified_live,
                                slot,
                                ProfileField::Hex,
                            ),
                            live_key,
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

                .child(if mood_mode {
                    native_mood_panel(
                        p,
                        slot,
                        draft,
                        saved,
                        family,
                        verified_device && !saving && !editor.invalid(slot, ProfileField::Hex),
                        live_key,
                    )
                } else {
                    el()
                })
                .child(lighting_note.map_or_else(el,|note|label(note,12.,400.,MUTED).wrap())),
        )

}

fn carta_chip(p: Palette, name: &str, value: &str) -> El {
    let _ = p;
    col()
        .grow(1.0)
        .gap(3.0)
        .child(label(name, 10.0, 500.0, MUTED))
        .child(mono(value.to_owned(), 13.0, TEXT))
        .child(el().key(format!("profiles-carta-value-{name}")))
}

/// CARTA has no writable flash profile slots; this page only reflects its read-only status.
fn carta_profiles_page(p: Palette, snap: &Snapshot) -> El {
    let page = col().key("profiles-page").grow(1.0).w_full().min_h(0.0).min_w(0.0).gap(12.0)
        .scroll(ScrollSpec::default()).py(4.0);
    let header = panel(p).w_full().padding(16.0).gap(9.0)
        .child(row().center_y().gap(12.0).child(tile("i", p.secondary, 40.0))
            .child(col().grow(1.0).min_w(0.0).gap(4.0)
                .child(label("CARTA monitor", 18.0, 650.0, TEXT).wrap())
                .child(label("Profiles live on your CARTA. Dewpoint only shows the status CARTA reports.", 12.0, 400.0, MUTED).wrap()))
            .child(pill("Read Only", p.secondary)));
    let read_only_note = "Dewpoint attempts UTC clock sync when the monitor connects; heat, profile, preset and LED settings are never written.";
    let Some(c) = &snap.carta else {
        return page.child(header).child(
            col().key("profiles-carta").w_full().radius(16.0).padding(18.0).gap(10.0)
                .fill(ca(TEXT, 0.025)).border(1.0, ca(TEXT, 0.08))
                .child(label("CARTA not connected", 23.0, 650.0, TEXT))
                .child(label("Last connected device: CARTA", 13.0, 500.0, MUTED))
                .child(label("Select Open device picker, then choose Monitor.", 13.0, 450.0, MUTED).wrap())
                .child(label(read_only_note, 11.0, 400.0, DIM).wrap())
        );
    };
    let status = if !c.connected { "Disconnected" }
        else if c.stale { "Status paused" }
        else if c.sample.is_none() { "Waiting for status" }
        else { "Live status" };
    let hint = if !c.connected { "Wake your CARTA, open Device and scan again." }
        else if c.stale { "Keep your CARTA awake and close other device apps." }
        else if c.sample.is_none() { "Readings appear after the first valid status packet." }
        else { "Read only · use your CARTA to change profiles or settings." };
    let mut card = col().key("profiles-carta").w_full().radius(16.0).padding(18.0).gap(12.0)
        .fill(ca(TEXT, 0.025)).border(1.0, ca(TEXT, 0.08))
        .child(row().center_y().gap(10.0)
            .child(col().grow(1.0).min_w(0.0).gap(3.0)
                .child(label(if c.name.is_empty() { "CARTA" } else { c.name.as_str() }, 21.0, 650.0, TEXT).wrap())
                .child(label(c.model_hint.as_deref().filter(|m| !m.trim().is_empty())
                    .map(|m|format!("Advertised model hint: {m} (not verified)"))
                    .unwrap_or_else(||"Exact model not identified".into()), 12.0, 450.0, MUTED).wrap()))
            .child(pill(status, p.secondary)))
        .child(label(hint, 13.0, 450.0, MUTED).wrap());
    if c.connected && !c.stale {
        if let Some(v) = &c.sample {
            let battery = v.battery_display();
            let setting=v.reported_setting_f().map(|f|format!("{f:.0}°F")).unwrap_or_else(||"Unavailable".into());
            let chamber = v.current_temp_f.filter(|t| t.is_finite())
                .map(|t| format!("{t:.0}°F")).unwrap_or_else(|| "Unavailable".into());
            let remaining = format!("{}:{:02}", v.remaining_s / 60, v.remaining_s % 60);
            if v.charging.is_none() {
                card=card.child(label(v.charging_label(),11.5,500.,MUTED).role("status"));
            }
            card = card
                .child(row().gap(8.0).w_full()
                    .child(carta_chip(p, v.battery_label(), &battery))
                    .child(carta_chip(p, "Reported setting", &setting))
                    .child(carta_chip(p, "Selection", &v.preset_label())))
                .child(row().gap(8.0).w_full()
                    .child(carta_chip(p, "Chamber temperature", &chamber))
                    .child(carta_chip(p, "Remaining", &remaining))
                    .child(carta_chip(p, "Atomizer", if v.atomizer_present { "Attached" } else { "Absent" })))
                .child(label(format!("Read-only sample · {} ms old", v.age_ms), 11.0, 400.0, DIM));
        }
    }
    page.child(header).child(card.child(label(read_only_note, 11.0, 400.0, DIM).wrap()))
}

pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &ProfileViewModel,
    simulator_enabled: bool,
    editor: &ProfileTextEditor,
    live_key: Option<&ControlKey>,
    width: f32,
    pending: Option<crate::core_bridge::PendingDevice>,
) -> El {
    let family = snap.device_family();
    if family == DeviceFamily::Carta {
        return carta_profiles_page(p, snap);
    }
    let is_connected = connected(snap);
    let name = family.label();
    let title=if live_key.is_some(){format!("{name} profiles")}
        else if simulator_enabled{format!("{name} simulator profiles")}
        else if is_connected {format!("{name} profile preview")}
        else {format!("{name} drafts")};
    let lead=if live_key.is_some(){"Save to flash writes to this device."}
        else if simulator_enabled{"Temporary simulator only"}
        else if is_connected{"Read only · Verify connection to edit."}
        else {"Connect to select or save."};
    let page = col().key("profiles-page").grow(1.0).w_full().min_h(0.0).min_w(0.0).gap(12.0)
        .scroll(ScrollSpec::default())
        .py(4.0)
        .child(col().w_full().min_w(0.).gap(5.)
            .child(row().w_full().min_w(0.).center_y().gap(8.).flex_wrap()
                .child(label(title,22.,650.,TEXT).wrap())
                )
            .child(label(lead,13.,400.,MUTED).wrap()));
    let card = |i, w| profile_card(p,i,snap,model,simulator_enabled,editor,live_key,pending,w);
    if p.arrangement == 2 {
        let valid=|slot:&u8|*slot<4 && (!is_connected || model.saved(*slot).is_some() && model.draft(*slot).is_some());
        let chosen=model.focused_slot().filter(valid).or_else(||snap.active_slot.filter(valid)).or_else(||(0..4).find(valid)).unwrap_or(0);
        let cols=if width>=720.{4}else{2};
        let mut page=page;
        for first in (0..4u8).step_by(cols){
            let mut tiles=row().w_full().min_w(0.).gap(9.);
            for slot in first..first+cols as u8 {
                let fallback=Profile::default_slot(slot);
                let draft=model.draft(slot).unwrap_or(&fallback);
                let available=!is_connected || model.saved(slot).is_some() && model.draft(slot).is_some();
                let selected=chosen==slot;
                let color=if available{rgb24(draft.color)}else{MUTED};
                let name=if available{draft.name.clone()}else{format!("Slot {}",slot+1)};
                let details=if available{
                    let xl=if family==DeviceFamily::Peak && draft.intensity==PEAK_XL_INTENSITY { " · XL" } else { "" };
                    format!("{:.0}°F  ·  {:.0} s{xl}",draft.temp_f,draft.duration_s)
                }else{"Unavailable".into()};
                let active=is_connected && snap.active_slot==Some(slot);
                let dirty=model.is_dirty(slot);
                let selecting=pending==Some(crate::core_bridge::PendingDevice::SelectSlot(slot));
                let saving=model.saving_slot()==Some(slot);
                let conflicted=model.is_conflicted(slot);
                let change=if selecting { "Selecting" } else if saving { "Saving" }
                    else if conflicted { "Conflict" } else if dirty { "Edited" } else { "" };
                let status=match (active,change.is_empty()) {
                    (true,true)=>"Active".into(),
                    (true,false)=>format!("Active · {change}"),
                    (false,_)=>change.to_string(),
                };
                let accessible_status=if status.is_empty(){String::new()}else{format!(", {status}")};
                tiles=tiles.child(control_surface(col(),p,selected,available).key(format!("profile-tile-{slot}")).w(0.).grow(1.).min_w(0.)
                    .role("button").label(format!("Edit slot {} {name}, {details}{accessible_status}",slot+1))
                    .checked(selected).focusable(available).disabled(!available)
                    .padding(12.).gap(7.).radius(12.)
                    .on_key(move|s:&mut State,event:&rune::KeyEvent,tx:&mut rune::Tx|{
                        use rune::Key;
                        if event.mods.cmd || event.mods.alt || event.mods.shift {return false;}
                        let target=match event.key{
                            Key::Left => slot.checked_sub(1),
                            Key::Right => Some(slot+1),
                            Key::Up => slot.checked_sub(cols as u8),
                            Key::Down => Some(slot+cols as u8),
                            Key::Home => Some(0),
                            Key::End => Some(3),
                            Key::Enter => Some(slot),
                            _ => return false,
                        };
                        if let Some(target)=target.filter(|i|*i<4) {
                            let snap=s.bridge.snapshot();
                            if (!connected(&snap) || s.profile_model.saved(target).is_some() && s.profile_model.draft(target).is_some())
                                && s.profile_model.focus_draft(&snap,target).is_ok(){
                                tx.focus(format!("profile-tile-{target}"),true);
                                tx.instant();
                            }
                        }
                        true
                    })
                    .child(row().w_full().min_w(0.).gap(8.).center_y()
                        .child(tile(&(slot+1).to_string(),color,26.))
                        .child(label(name,14.,650.,TEXT).grow(1.).min_w(0.).truncate()))
                    .child(row().w_full().min_w(0.).gap(6.).center_y().flex_wrap()
                        .child(mono(details,12.,TEXT))
                        .child(if status.is_empty(){el()}else{
                            label(status,11.,600.,if conflicted{p.iris}else{p.primary})
                                .key(format!("profile-tile-status-{slot}")).wrap()
                        }))
                    .on_press(move|s:&mut State,tx:&mut rune::Tx|{
                        let snap=s.bridge.snapshot();
                        if available && s.profile_model.focus_draft(&snap,slot).is_ok(){tx.instant();}
                    }));
            }
            page=page.child(tiles);
        }
        page.child(card(chosen as usize,width))
    } else if width<1080. || p.arrangement==1 {
        page.child(card(0,width)).child(card(1,width)).child(card(2,width)).child(card(3,width))
    } else {
        let w=(width-12.)/2.;
        page.child(row().w_full().gap(12.).child(card(0,w)).child(card(1,w)))
            .child(row().w_full().gap(12.).child(card(2,w)).child(card(3,w)))
    }

}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use rune::Runtime;
    #[test]
    fn profile_editor_actions_and_session_fields_are_ordered_on_compact_and_wide() {
        let snap = Snapshot::default();
        for size in [(760., 1100.), (1440., 1100.)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(2);
            let mut rt = Runtime::new(state, crate::view, size, rune::Env::new(true,1.));
            rt.frame(0.);
            let elements=rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref()==Some(key)).expect(key).rect;
            let group=rect("profile-action-toolbar-0");
            let adjust=rect("profile-0-Temperature-plus");
            let card=rect("profile-editor-0");
            assert!(group[1] + group[3] <= adjust[1] + 1.);
            assert!(adjust[0] >= card[0] && adjust[0]+adjust[2] <= card[0]+card[2]+1.);
            assert_eq!(rt.state.bridge.pending_count(),0);
            assert_eq!(*rt.state.bridge.snapshot(), snap);
        }
    }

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
        // The numbered slot tile itself also selects the verified saved
        // profile; it is no longer just an invisible local focus action.
        let other = initial_active.unwrap();
        click(&mut rt, &format!("profile-focus-{other}"));
        wait(&mut rt, |s| {
            s.bridge.snapshot().active_slot == Some(other) && s.bridge.pending_count() == 0
        });
        assert_eq!(rt.state.bridge.snapshot().profiles, committed.profiles);
        assert!(!rt.state.bridge.snapshot().live.heating);
        // In the new tiled layout, selecting the editor is a local navigation
        // action. The physical active slot stays explicit even when edited.
        rt.update(|s, _| s.experience.set("profile_layout",serde_json::json!(2),false));
        click(&mut rt, &format!("profile-tile-{slot}"));
        assert_eq!(rt.state.profile_model.focused_slot(),Some(slot));
        assert_eq!(rt.state.bridge.snapshot().active_slot,Some(other));
        assert_eq!(rt.state.bridge.pending_count(),0);
        click(&mut rt, &format!("profile-tile-{other}"));
        click(&mut rt, &format!("profile-{other}-Duration-plus"));
        let status=format!("profile-tile-status-{other}");
        assert!(rt.elements().iter().any(|e| e.key.as_deref()==Some(status.as_str())
            && e.text.as_deref()==Some("Active · Edited")));
        assert_eq!(rt.state.bridge.snapshot().active_slot,Some(other));
        assert_eq!(rt.state.bridge.snapshot().profiles,committed.profiles);
        assert_eq!(rt.state.bridge.pending_count(),0);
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

#[cfg(test)]
mod family_tests {
    use super::*;
    use crate::State;
    use dewpoint_core::fields::DeviceFamily;
    use dewpoint_core::snapshot::DeviceInfo;
    use rune::Runtime;

    fn render(snap: Snapshot, page: usize, size: (f32, f32)) -> Runtime<State> {
        let mut state = State::from_preview_snapshot(snap);
        state.page(page);
        let mut rt = Runtime::new(state, crate::view, size, rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt
    }
    fn texts(rt: &Runtime<State>) -> String {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.text)
            .collect::<Vec<_>>()
            .join(" | ")
    }
    fn connected(family: Family, format: ProfileLightingFormat) -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture-only".into());
        s.device = Some(DeviceInfo {
            name: format!("Test {}", family.label()),
            serial: "test-only".into(),
            family,
            ..DeviceInfo::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.profiles[0].lighting_format = format;
        s
    }
    fn disconnected(family: DeviceFamily) -> Snapshot {
        let mut s = Snapshot::default();
        s.settings.last_device_family = family;
        s
    }

    #[test]
    fn intensity_presets_offer_local_pointer_edits_and_hide_for_read_only_device() {
        for family in [DeviceFamily::Peak, DeviceFamily::Proxy] {
            let original = disconnected(family);
            let mut rt = render(original.clone(), 2, (1440., 1200.));
            let (x, y) = rt.find("profile-0-intensity-preset-75").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
            assert_eq!(rt.state.profile_model.draft(0).unwrap().intensity, 0.75);
            let (x, y) = rt.find("profile-0-Intensity-plus").unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
            let expected = family.puffco().unwrap().profile_caps().quantize_intensity(0.80);
            assert!((rt.state.profile_model.draft(0).unwrap().intensity - expected).abs() < 1e-12);
            assert_eq!(*rt.state.bridge.snapshot(), original);
            assert_eq!(rt.state.bridge.pending_count(), 0);
            assert!(rt.state.last_action.is_none());

            let readonly = render(connected(family.puffco().unwrap(), ProfileLightingFormat::Compact), 2, (1440., 1200.));
            assert!(readonly.find("profile-0-intensity-preset-75").is_none());
            assert!(readonly.find("profile-0-Intensity-plus").is_none());
            assert!(texts(&readonly).contains("Read-only profile value"));
        }
    }

    #[test]
    fn observed_peak_xl_is_labelled_without_offering_unverified_xl_edits() {
        let mut peak = connected(Family::Peak, ProfileLightingFormat::CborMood);
        peak.profiles[0].intensity = 1.5;
        peak.device.as_mut().unwrap().chamber = dewpoint_core::fields::ChamberType::Unknown;
        let rt = render(peak, 2, (1440., 1200.));
        assert!(texts(&rt).contains("XL (saved)"));
        assert!(rt.find("profile-0-intensity-preset-150").is_none());
        assert!(rt.find("profile-0-Intensity-plus").is_none());
        for family in [DeviceFamily::Peak, DeviceFamily::Proxy] {
            let rt = render(disconnected(family), 2, (1440., 1200.));
            assert!(rt.find("profile-0-intensity-preset-150").is_none());
        }
        let mut p = Profile::default_slot(0);
        p.intensity = 1.5;
        adjust(&mut p, Field::Intensity, 1.0);
        adjust(&mut p, Field::Intensity, -1.0);
        assert_eq!(p.intensity, 1.5, "stale standard control must not change XL");
    }

    #[test]
    fn peak_profile_page_shows_intensity_boost_and_peak_led_options() {
        let rt = render(connected(Family::Peak, ProfileLightingFormat::CborMood), 2, (1440., 1200.));
        let t = texts(&rt);
        assert!(t.contains("Peak Pro profile preview"), "{t}");
        assert!(t.contains("Vapor intensity") && t.contains("Boost"), "{t}");
        assert!(t.contains("Native mood"), "{t}");
        assert!(rt.find("profile-0-mode-mood").is_some());
        assert!(rt.find("profile-0-mode-color").is_some());
        assert!(rt.find("profile-0-anim-5").is_none(), "Peak has no raw animation picker");
        assert!(!t.to_ascii_lowercase().contains("carta"));
    }

    #[test]
    fn proxy_profile_page_hides_unsupported_vapor_options_and_shows_proxy_led_options() {
        let rt = render(connected(Family::Proxy, ProfileLightingFormat::Compact), 2, (1440., 1200.));
        let t = texts(&rt);
        assert!(t.contains("Proxy profile preview"), "{t}");
        assert!(t.contains("Vapor control"), "{t}");
        assert!(!t.contains("Vapor intensity"), "Proxy uses its own vapor wording: {t}");
        assert!(!t.contains("Boost"), "Proxy hides Peak-only boost options: {t}");
        assert!(!t.contains("BoostTemperature") && rt.find("profile-0-BoostTemperature-plus").is_none());
        assert!(rt.find("profile-0-BoostTime-plus").is_none());
        assert!(!t.contains("Native mood"), "Proxy has no CBOR mood: {t}");
        assert!(rt.find("profile-0-mode-mood").is_none());
        assert!(rt.find("profile-0-mode-color").is_some());
        // Animation chips belong to the compact-colour draft mode on Proxy.
        assert!(rt.find("profile-0-anim-5").is_none());
        assert!(!t.contains("Compact RGB colour"), "Codec detail leaked into the editor: {t}");
        assert!(!t.to_ascii_lowercase().contains("carta"));
    }

    #[test]
    fn carta_profile_page_shows_only_carta_rows() {
        let mut snap = crate::synthetic_fixture();
        snap.settings.last_device_family = DeviceFamily::Carta;
        let rt = render(snap, 2, (1440., 1100.));
        let t = texts(&rt);
        assert!(t.contains("CARTA monitor") && t.contains("Read Only"), "{t}");
        assert!(t.contains("Advertised model hint: CARTA 2 (not verified)"), "{t}");
        assert!(t.contains("Reported setting") && t.contains("480°F"), "{t}");
        assert!(t.contains("Selection") && t.contains("Preset 1") && t.contains("Atomizer"), "{t}");
        assert!(rt.find("profiles-carta").is_some());
        assert!(rt.find("profile-focus-0").is_none(), "CARTA has no flash slot editor");
        assert!(rt.find("profile-0-mode-mood").is_none());
        let low = t.to_ascii_lowercase();
        assert!(!low.contains("puffco") && !low.contains("vapor") && !low.contains("boost"), "{t}");
        assert!(!low.contains("native mood") && !low.contains("flash slot"), "{t}");
    }

    #[test]
    fn carta_profile_battery_uses_unavailable_not_clamped_percent() {
        for (level, expected) in [(Some(0), "0%"), (Some(100), "100%"), (None, "Unavailable"), (Some(101), "Unavailable"), (Some(255), "Unavailable")] {
            let mut snap = crate::synthetic_fixture();
            snap.carta.as_mut().unwrap().sample.as_mut().unwrap().battery_percent = level;
            let rt = render(snap, 2, (1440., 1100.));
            let t = texts(&rt);
            assert!(t.contains(expected) && t.contains("Preset 1"), "{level:?}: {t}");
            if expected == "Unavailable" { assert!(!t.contains("100%") && !t.contains("101%") && !t.contains("255%"), "{t}"); }
        }
    }

    #[test]
    fn carta_profile_monitor_does_not_invent_manual_selection_or_charge_state() {
        use dewpoint_core::snapshot::CartaSelection;
        let mut snap=crate::synthetic_fixture();
        let v=snap.carta.as_mut().unwrap().sample.as_mut().unwrap();
        v.selection=CartaSelection::Standby;v.preset=None;v.charging=None;v.reported_setting_f=None;
        let rt=render(snap,2,(1440.,1100.));let t=texts(&rt);
        assert!(t.contains("Standby")&&t.contains("Charge status unavailable")&&t.contains("Unavailable"),"{t}");
        assert!(!t.contains("Manual")&&!t.contains("480°F")&&rt.find("profile-focus-0").is_none(),"{t}");
    }

    #[test]
    fn disconnected_uses_remembered_last_family_for_each_family() {
        // Peak remembered: Peak vapor and LED options, Peak wording in sidebar/settings.
        let rt = render(disconnected(DeviceFamily::Peak), 2, (1440., 1200.));
        let t = texts(&rt);
        assert!(t.contains("Peak Pro drafts"), "{t}");
        assert!(t.contains("Vapor intensity") && t.contains("Boost") && t.contains("Native mood"), "{t}");
        assert!(rt.find("profile-0-BoostTemperature-plus").is_some());
        assert!(rt.find("profile-0-mode-mood").is_some());
        let settings = render(disconnected(DeviceFamily::Peak), 6, (1440., 1400.));
        let st = texts(&settings);
        assert!(st.contains("No Peak Pro connected") && st.contains("Last connected device"), "{st}");
        assert!(settings.find("settings-device-value-Last connected device").is_some());

        // Proxy remembered: no Peak-only boost/intensity, and no guessed LED
        // generation from the remembered family. Local color remains editable.
        let rt = render(disconnected(DeviceFamily::Proxy), 2, (1440., 1200.));
        let t = texts(&rt);
        assert!(t.contains("Proxy drafts") && t.contains("Vapor control"), "{t}");
        assert!(!t.contains("Vapor intensity") && !t.contains("Boost") && !t.contains("Native mood"), "{t}");
        assert!(rt.find("profile-0-BoostTemperature-plus").is_none());
        assert!(rt.find("profile-0-mode-mood").is_none());
        for anim in [1, 5, 6, 7, 21] {
            assert!(rt.find(&format!("profile-0-anim-{anim}")).is_none(), "unverified Proxy anim {anim}");
        }
        assert!(rt.find("profile-0-anim-3").is_none());
        assert!(t.contains("Proxy lighting format unverified") && t.contains("Connect to check animations"), "{t}");
        assert!(rt.find("profile-0-mode-color").is_some());
        let settings = render(disconnected(DeviceFamily::Proxy), 6, (1440., 1400.));
        let st = texts(&settings);
        assert!(st.contains("No Proxy connected") && st.contains("Last connected device"), "{st}");
        assert!(!st.to_ascii_lowercase().contains("carta"), "{st}");
        assert!(!st.contains("Peak Pro"), "{st}");

        // CARTA remembered: only CARTA rows/language, no Puffco controls anywhere.
        let rt = render(disconnected(DeviceFamily::Carta), 2, (1440., 1100.));
        let t = texts(&rt);
        assert!(t.contains("CARTA monitor") && t.contains("CARTA not connected"), "{t}");
        assert!(t.contains("Last connected device: CARTA"), "{t}");
        assert!(rt.find("profiles-carta").is_some() && rt.find("profile-focus-0").is_none());
        let low = t.to_ascii_lowercase();
        assert!(!low.contains("puffco") && !low.contains("vapor") && !low.contains("boost"), "{t}");
        let settings = render(disconnected(DeviceFamily::Carta), 6, (1440., 1400.));
        let st = texts(&settings);
        assert!(st.contains("CARTA not connected") && st.contains("Last connected device"), "{st}");
        assert!(!st.to_ascii_lowercase().contains("puffco"), "{st}");
    }

    #[test]
    fn proxy_simulator_profile_native_mood_save_round_trips() {
        use crate::{
            action_receipts::Finished,
            engine_session::EngineSession,
            profile_view_model::Receipt,
        };
        use std::time::{Duration, Instant};
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt = Runtime::new(state, crate::view, (1440., 1200.), rune::Env::new(true, 1.0));
        rt.update(|s, _| s.request_connect_simulator(Family::Proxy));
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            rt.update(|s, _| { s.refresh(); });
            rt.frame(0.0);
            let snap = rt.state.bridge.snapshot();
            if rt.state.can_simulator_device_control()
                && snap.device.as_ref().is_some_and(|d| d.family == Family::Proxy)
                && snap.live.temp_display_epoch.is_some()
            {
                break;
            }
            assert!(Instant::now() < until, "proxy simulator connect timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
        rt.update(|s, _| s.page(2));
        rt.frame(0.0);
        let t = texts(&rt);
        assert!(t.contains("Vapor control") && !t.contains("Boost") && t.contains("Native mood"), "{t}");
        // Select the supported native numeric projector, not a raw V2 animation.
        let (x, y) = rt.find("profile-0-mode-mood").expect("proxy native mood chip");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(matches!(rt.state.profile_model.draft(0).unwrap().lighting, ProfileLighting::Mood { kind: LanternKind::Rainbow, .. }));
        assert!(rt.find("profile-0-anim-5").is_none());
        let saving_slot = 0;
        let (x, y) = rt.find(&format!("profile-save-{saving_slot}")).expect("proxy save button");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            rt.update(|s, _| { s.refresh(); });
            rt.frame(0.0);
            if rt.state.last_tracked.is_some() && rt.state.bridge.pending_count() == 0 {
                break;
            }
            assert!(Instant::now() < until, "proxy save timeout: {:?}", rt.state.action_note);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(rt.state.last_tracked, Some(Finished::Profile(Receipt::Confirmed))));
        let saved = rt.state.bridge.snapshot();
        let slot = saved.profiles.iter().find(|p| p.slot == 0).unwrap();
        assert_eq!(slot.lighting_format, ProfileLightingFormat::ToadCborMood, "Proxy numeric flash mood persisted on readback");
        drop(rt);
        let _ = owner.shutdown(Duration::from_secs(3));
    }
}
