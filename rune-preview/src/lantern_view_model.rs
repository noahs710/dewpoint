use dewpoint_core::codec::{ANIM_STEADY, Rgb};
use dewpoint_core::engine::{Op, parse_hm};
use dewpoint_core::fields::Family;
use dewpoint_core::lantern::{self, LanternKind, LedParams};
use dewpoint_core::led_scene::LedScene;
use dewpoint_core::led_show::{self, LedShow, LedStep};
use dewpoint_core::snapshot::{ConnStatus, LedCaps, PaletteInfo, Snapshot};
use dewpoint_core::store::LedSchedule;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    NoDevice,
    Stealth,
    NoActiveEffect,
    NoActiveShow,
    InvalidEffect,
    UnknownPalette,
    InvalidColor,
    UnknownScene,
    UnknownShow,
    DuplicateId,
    BuiltIn,
    StaleDraft,
    InvalidSchedule,
    InvalidShow,
    UnsupportedBrightness,
}

/// Output status is always derived from actual snapshot acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveOutput<'a> {
    pub kind: Option<LanternKind>,
    pub color: Rgb,
    pub frame_rgb: Option<Rgb>,
    pub show_id: Option<&'a str>,
    pub show_progress: Option<f64>,
    pub message: &'a str,
}

pub fn connected(s: &Snapshot) -> bool {
    device_key(s).is_some()
}

pub fn active_output(s: &Snapshot) -> Option<ActiveOutput<'_>> {
    if !connected(s) || !s.lantern.active {
        return None;
    }
    let show_id = s.led.active_show.as_deref();
    Some(ActiveOutput {
        kind: s.lantern.kind,
        color: s.lantern.color,
        frame_rgb: s.lantern.frame_rgb,
        show_id,
        show_progress: show_id.and_then(|_| {
            s.led
                .show_progress
                .is_finite()
                .then(|| s.led.show_progress.clamp(0.0, 1.0))
        }),
        message: if s.led.message.is_empty() {
            &s.lantern.message
        } else {
            &s.led.message
        },
    })
}

pub fn effects() -> &'static [LanternKind] {
    &LanternKind::ALL
}
pub fn categories() -> &'static [&'static str] {
    &dewpoint_core::led_scene::CATEGORIES
}
pub fn palettes(s: &Snapshot) -> &[PaletteInfo] {
    &s.led.palettes
}
pub fn scenes(s: &Snapshot) -> &[LedScene] {
    &s.led.scenes
}
pub fn shows(s: &Snapshot) -> &[LedShow] {
    &s.led.shows
}

fn unique<'a, T>(
    items: &'a [T],
    id: &str,
    get_id: impl Fn(&T) -> &str,
    missing: Denied,
) -> Result<&'a T, Denied> {
    let mut found = items.iter().filter(|item| get_id(item) == id);
    let item = found.next().ok_or(missing)?;
    if found.next().is_some() {
        return Err(Denied::DuplicateId);
    }
    Ok(item)
}

fn effect_id(id: &str) -> Result<LanternKind, Denied> {
    effects()
        .iter()
        .copied()
        .find(|k| k.id() == id)
        .ok_or(Denied::InvalidEffect)
}

fn check_palette(s: &Snapshot, params: &LedParams) -> Result<(), Denied> {
    if let Some(id) = params.palette.as_deref() {
        unique(palettes(s), id, |p| p.id.as_str(), Denied::UnknownPalette)?;
        if lantern::palette(id).is_none() {
            return Err(Denied::UnknownPalette);
        }
    }
    Ok(())
}

fn normalize_color(mut rgb: Rgb) -> Rgb {
    rgb.anim = ANIM_STEADY;
    rgb
}
fn parse_color(input: &str) -> Option<Rgb> {
    let digits = input.strip_prefix('#').unwrap_or(input);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(digits, 16).ok()?;
    Some(Rgb::steady((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

#[derive(Debug, Clone, PartialEq)]
struct Selection {
    kind: LanternKind,
    color: Rgb,
}
fn observed_selection(s: &Snapshot) -> Selection {
    Selection {
        kind: s.led.kind.or(s.lantern.kind).unwrap_or(LanternKind::Static),
        color: s.led.color,
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceKey {
    /// None identifies an in-process demo, never a physical transport.
    id: Option<String>,
    serial: String,
    family: Family,
    epoch: Option<u64>,
}
fn device_key(s: &Snapshot) -> Option<DeviceKey> {
    if s.connection.status != ConnStatus::Connected || s.carta.is_some() {
        return None;
    }
    let d = s.device.as_ref()?;
    let (id, epoch) = if d.is_demo {
        if d.serial.trim().is_empty() {
            return None;
        }
        // The virtual device intentionally lacks a BLE transport ID.
        // Do not invent a reconnect target: identify its observed epoch locally.
        (None, Some(s.live.temp_display_epoch.filter(|e| *e != 0)?))
    } else {
        (
            Some(s.connection.device_id.clone().filter(|id| !id.is_empty())?),
            s.live.temp_display_epoch,
        )
    };
    Some(DeviceKey {
        id,
        serial: d.serial.clone(),
        family: d.family,
        epoch,
    })
}
fn can_output(s: &Snapshot) -> Result<(), Denied> {
    if !connected(s) {
        return Err(Denied::NoDevice);
    }
    if s.led.stealth || s.device.as_ref().is_some_and(|d| d.stealth) {
        return Err(Denied::Stealth);
    }
    Ok(())
}

/// A local draft and the actual observed base; sync never emits an operation.
#[derive(Debug, Clone)]
struct Draft<T> {
    value: T,
    base: T,
}
impl<T: Clone + PartialEq> Draft<T> {
    fn from(value: T) -> Self {
        Self {
            base: value.clone(),
            value,
        }
    }
    fn sync(&mut self, next: T) {
        if self.value == self.base || self.value == next {
            self.value = next.clone();
        }
        self.base = next;
    }
    fn reset(&mut self) {
        self.value = self.base.clone();
    }
    fn dirty(&self) -> bool {
        self.value != self.base
    }
}
#[derive(Debug, Clone, PartialEq)]
struct ShowDraft {
    value: LedShow,
    base: Option<LedShow>,
}

#[derive(Debug, Clone)]
pub struct LanternViewModel {
    key: Option<DeviceKey>,
    selection: Draft<Selection>,
    hex: Option<String>,
    params: Draft<LedParams>,
    schedule: Draft<LedSchedule>,
    brightness: Draft<u8>,
    show: Option<ShowDraft>,
}

impl LanternViewModel {
    pub fn new(s: &Snapshot) -> Self {
        Self {
            key: device_key(s),
            selection: Draft::from(observed_selection(s)),
            hex: None,
            params: Draft::from(s.led.params.clone().normalized()),
            schedule: Draft::from(s.led.schedule.clone()),
            brightness: Draft::from(s.led.brightness),
            show: None,
        }
    }

    pub fn sync(&mut self, s: &Snapshot) {
        let key = device_key(s);
        if self.key != key {
            // Device-specific brightness and incomplete color text must
            // not carry into another connection. Global LED drafts may.
            self.key = key;
            self.brightness = Draft::from(s.led.brightness);
            self.hex = None;
        } else {
            self.brightness.sync(s.led.brightness);
        }
        let dirty = self.selection.dirty();
        self.selection.sync(observed_selection(s));
        if !dirty
            && self
                .hex
                .as_ref()
                .is_none_or(|text| parse_color(text).is_some())
        {
            self.hex = None;
        }
        self.params.sync(s.led.params.normalized());
        self.schedule.sync(s.led.schedule.clone());
        if let Some(show) = &mut self.show {
            if let Some(base) = &show.base {
                if let Ok(current) =
                    unique(shows(s), &base.id, |v| v.id.as_str(), Denied::UnknownShow)
                {
                    if &show.value == base || &show.value == current {
                        show.value = current.clone();
                        show.base = Some(current.clone());
                    }
                }
            }
        }
    }

    pub fn selected_kind(&self) -> LanternKind {
        self.selection.value.kind
    }
    pub fn color(&self) -> Rgb {
        self.selection.value.color
    }
    pub fn params(&self) -> &LedParams {
        &self.params.value
    }
    pub fn schedule(&self) -> &LedSchedule {
        &self.schedule.value
    }
    pub fn brightness(&self) -> u8 {
        self.brightness.value
    }
    pub fn show(&self) -> Option<&LedShow> {
        self.show.as_ref().map(|d| &d.value)
    }
    pub fn selection_dirty(&self) -> bool {
        self.selection.dirty()
    }
    pub fn params_dirty(&self) -> bool {
        self.params.dirty()
    }
    pub fn schedule_dirty(&self) -> bool {
        self.schedule.dirty()
    }
    pub fn brightness_dirty(&self) -> bool {
        self.brightness.dirty()
    }

    pub fn set_effect(&mut self, id: &str) -> Result<(), Denied> {
        self.selection.value.kind = effect_id(id)?;
        Ok(())
    }
    pub fn set_color(&mut self, rgb: Rgb) {
        self.selection.value.color = normalize_color(rgb);
        self.hex = None;
    }
    pub fn hex_text(&self) -> String {
        let c = self.color();
        self.hex
            .clone()
            .unwrap_or_else(|| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b))
    }
    #[cfg(test)]
    pub fn set_hex(&mut self, input: String) {
        if let Some(c) = parse_color(&input) {
            self.selection.value.color = c;
        }
        self.hex = Some(input);
    }
    pub fn set_params(&mut self, s: &Snapshot, params: LedParams) -> Result<(), Denied> {
        check_palette(s, &params)?;
        self.params.value = params.normalized();
        Ok(())
    }
    pub fn load_scene(&mut self, s: &Snapshot, id: &str) -> Result<(), Denied> {
        let scene = unique(scenes(s), id, |x| x.id.as_str(), Denied::UnknownScene)?;
        check_palette(s, &scene.params)?;
        self.selection.value = Selection {
            kind: scene.kind,
            color: normalize_color(scene.color),
        };
        self.params.value = scene.params.normalized();
        self.hex = None;
        Ok(())
    }
    pub fn revert_effect(&mut self) {
        self.selection.reset();
        self.params.reset();
        self.hex = None;
    }
    pub fn preview(&self, t_ms: u64) -> lantern::LanternFrame {
        // A local illustration, not the active output above.
        lantern::frame_with(
            self.selected_kind(),
            self.color(),
            t_ms,
            0x5EED_DAB1,
            self.params(),
        )
    }

    fn validate_selection(&self) -> Result<(), Denied> {
        if self.hex.as_ref().is_some_and(|t| parse_color(t).is_none()) {
            return Err(Denied::InvalidColor);
        }
        Ok(())
    }
    /// Persist preference only when inactive; a separate user Start action
    /// is required to illuminate the device.
    pub fn request_select(&self, s: &Snapshot) -> Result<Op, Denied> {
        self.validate_selection()?;
        if active_output(s).is_some() {
            // An explicit apply while active can update the running effect.
            self.request_start(s)
        } else {
            Ok(Op::LanternSelect {
                kind: self.selected_kind(),
                color: self.color(),
            })
        }
    }
    pub fn request_start(&self, s: &Snapshot) -> Result<Op, Denied> {
        can_output(s)?;
        if self.key != device_key(s) {
            return Err(Denied::NoDevice);
        }
        self.validate_selection()?;
        check_palette(s, self.params())?;
        Ok(Op::LanternStartWith {
            kind: self.selected_kind(),
            color: self.color(),
            params: self.params().normalized(),
        })
    }
    pub fn request_stop(s: &Snapshot) -> Result<Op, Denied> {
        if !connected(s) {
            return Err(Denied::NoDevice);
        }
        if active_output(s).is_none() && !s.live.lantern_on {
            return Err(Denied::NoActiveEffect);
        }
        Ok(Op::LanternStop)
    }
    pub fn request_params(&self, s: &Snapshot) -> Result<Op, Denied> {
        check_palette(s, self.params())?;
        if active_output(s).is_some() && self.key != device_key(s) {
            return Err(Denied::NoDevice);
        }
        Ok(Op::SetLedParams {
            params: self.params().normalized(),
        })
    }

    pub fn actual_capabilities(s: &Snapshot) -> Option<&LedCaps> {
        if !connected(s) {
            return None;
        }
        let d = s.device.as_ref()?;
        let cap = &s.led.capabilities;
        let family = match d.family {
            Family::Peak => "peak",
            Family::Proxy => "proxy",
        };
        (cap.family == family).then_some(cap)
    }
    pub fn set_brightness(&mut self, s: &Snapshot, value: u8) -> Result<(), Denied> {
        let cap = Self::actual_capabilities(s).ok_or(Denied::UnsupportedBrightness)?;
        if self.key != device_key(s) || cap.brightness_channels == 0 {
            return Err(Denied::UnsupportedBrightness);
        }
        self.brightness.value = value.max(cap.min_brightness.max(38));
        Ok(())
    }
    pub fn request_brightness(&self, s: &Snapshot) -> Result<Op, Denied> {
        let cap = Self::actual_capabilities(s).ok_or(Denied::UnsupportedBrightness)?;
        if self.key != device_key(s) || cap.brightness_channels == 0 {
            return Err(Denied::UnsupportedBrightness);
        }
        Ok(Op::SetBrightness {
            value: self.brightness().max(cap.min_brightness.max(38)),
        })
    }
    pub fn request_stealth(s: &Snapshot, on: bool) -> Result<Op, Denied> {
        if !connected(s) {
            return Err(Denied::NoDevice);
        }
        Ok(Op::SetStealth { on })
    }
    pub fn request_auto_session_led(on: bool) -> Op {
        Op::SetAutoSessionLed { on }
    }

    pub fn edit_schedule(&mut self, edit: impl FnOnce(&mut LedSchedule)) {
        edit(&mut self.schedule.value);
    }
    pub fn revert_schedule(&mut self) {
        self.schedule.reset();
    }
    pub fn request_schedule(&self, s: &Snapshot) -> Result<Op, Denied> {
        let mut schedule = self.schedule.value.clone();
        let start = parse_hm(&schedule.start_hm).ok_or(Denied::InvalidSchedule)?;
        let end = parse_hm(&schedule.end_hm).ok_or(Denied::InvalidSchedule)?;
        // Equal times never run per core; disallow enabling an empty window.
        if schedule.enabled && start == end {
            return Err(Denied::InvalidSchedule);
        }
        check_palette(s, &schedule.params)?;
        schedule.start_hm = start.format("%H:%M").to_string();
        schedule.end_hm = end.format("%H:%M").to_string();
        schedule.params = schedule.params.normalized();
        schedule.color = normalize_color(schedule.color);
        Ok(Op::SetLedSchedule { schedule })
    }

    pub fn new_show(&mut self) {
        self.show = Some(ShowDraft {
            base: None,
            value: LedShow {
                id: String::new(),
                name: String::new(),
                description: String::new(),
                steps: vec![LedStep {
                    effect: LanternKind::Breathing,
                    color: Rgb::steady(200, 242, 107),
                    palette: None,
                    speed: 1.0,
                    intensity: 1.0,
                    hold_s: 4.0,
                }],
                loop_forever: true,
                builtin: false,
                tags: vec![],
                created_at: String::new(),
            },
        });
    }
    pub fn edit_show_from(&mut self, s: &Snapshot, id: &str) -> Result<(), Denied> {
        let source = unique(shows(s), id, |x| x.id.as_str(), Denied::UnknownShow)?;
        if source.builtin {
            return Err(Denied::BuiltIn);
        }
        self.show = Some(ShowDraft {
            value: source.clone(),
            base: Some(source.clone()),
        });
        Ok(())
    }
    pub fn copy_show(&mut self, s: &Snapshot, id: &str) -> Result<(), Denied> {
        let mut value = unique(shows(s), id, |x| x.id.as_str(), Denied::UnknownShow)?.clone();
        value.id.clear();
        value.created_at.clear();
        value.builtin = false;
        self.show = Some(ShowDraft { value, base: None });
        Ok(())
    }
    pub fn edit_show(&mut self, edit: impl FnOnce(&mut LedShow)) -> Result<(), Denied> {
        let draft = self.show.as_mut().ok_or(Denied::UnknownShow)?;
        let id = draft.value.id.clone();
        let created_at = draft.value.created_at.clone();
        edit(&mut draft.value);
        // Identity is fixed by edit/copy action, not free-form editor.
        draft.value.id = id;
        draft.value.created_at = created_at;
        draft.value.builtin = false;
        Ok(())
    }
    pub fn discard_show(&mut self) {
        self.show = None;
    }
    pub fn request_save_show(&self, s: &Snapshot) -> Result<Op, Denied> {
        let draft = self.show.as_ref().ok_or(Denied::UnknownShow)?;
        if let Some(base) = &draft.base {
            let current = unique(shows(s), &base.id, |x| x.id.as_str(), Denied::UnknownShow)?;
            if current.builtin {
                return Err(Denied::BuiltIn);
            }
            if current != base {
                return Err(Denied::StaleDraft);
            }
        }
        let mut show = draft.value.clone();
        if show.name.trim().is_empty() || show.name.trim().chars().count() > 48 {
            return Err(Denied::InvalidShow);
        }
        show.name = show.name.trim().into();
        show.description = show.description.trim().into();
        let new = show.id.is_empty();
        if new {
            // Validate a candidate ID using the same slug routine; send empty
            // ID so the engine can choose the collision-free ID atomically.
            let ids = shows(s).iter().map(|x| x.id.clone()).collect::<Vec<_>>();
            show.id = led_show::slug_id(&show.name, &ids);
        }
        for step in &mut show.steps {
            let params = LedParams {
                palette: step.palette.clone(),
                ..LedParams::default()
            };
            check_palette(s, &params)?;
            step.color = normalize_color(step.color);
        }
        show.validate().map_err(|_| Denied::InvalidShow)?;
        if new {
            show.id.clear();
        }
        Ok(Op::SaveLedShow { show })
    }
    pub fn request_run_show(s: &Snapshot, id: &str) -> Result<Op, Denied> {
        can_output(s)?;
        let show = unique(shows(s), id, |x| x.id.as_str(), Denied::UnknownShow)?;
        show.validate().map_err(|_| Denied::InvalidShow)?;
        Ok(Op::RunLedShow {
            id: show.id.clone(),
        })
    }
    pub fn request_stop_show(s: &Snapshot) -> Result<Op, Denied> {
        if !connected(s) {
            return Err(Denied::NoDevice);
        }
        if active_output(s).and_then(|a| a.show_id).is_none() {
            return Err(Denied::NoActiveShow);
        }
        Ok(Op::StopLedShow)
    }
    pub fn request_delete_show(s: &Snapshot, id: &str) -> Result<Op, Denied> {
        let show = unique(shows(s), id, |x| x.id.as_str(), Denied::UnknownShow)?;
        if show.builtin {
            return Err(Denied::BuiltIn);
        }
        Ok(Op::DeleteLedShow {
            id: show.id.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::DeviceInfo;
    fn connected() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture".into());
        s.device = Some(DeviceInfo::default());
        s.live.temp_display_epoch = Some(1);
        s
    }
    #[test]
    fn inactive_preview_never_claims_active_or_starts_offline() {
        let mut s = Snapshot::default();
        let mut vm = LanternViewModel::new(&s);
        assert_eq!(effects().len(), 15);
        assert!(active_output(&s).is_none());
        vm.set_effect("aurora").unwrap();
        let _ = vm.preview(100);
        assert!(active_output(&s).is_none());
        assert!(matches!(vm.request_start(&s), Err(Denied::NoDevice)));
        assert!(matches!(
            vm.request_select(&s),
            Ok(Op::LanternSelect {
                kind: LanternKind::Aurora,
                ..
            })
        ));
        s.lantern.active = true; // old data without a current connection cannot appear live
        assert!(active_output(&s).is_none());
    }
    #[test]
    fn effect_scene_palette_and_hex_gates() {
        let s = connected();
        let mut vm = LanternViewModel::new(&s);
        assert_eq!(vm.set_effect("Aurora"), Err(Denied::InvalidEffect));
        vm.set_effect("aurora").unwrap();
        vm.set_hex("#123".into());
        assert!(matches!(vm.request_start(&s), Err(Denied::InvalidColor)));
        vm.set_hex("abcdef".into());
        assert_eq!(vm.color(), Rgb::steady(0xab, 0xcd, 0xef));
        let mut p = LedParams {
            speed: 9.0,
            intensity: -1.0,
            brightness: 0.0,
            palette: Some("invalid".into()),
            secondary: None,
        };
        assert_eq!(vm.set_params(&s, p.clone()), Err(Denied::UnknownPalette));
        p.palette = Some(s.led.palettes[0].id.clone());
        vm.set_params(&s, p).unwrap();
        assert_eq!(vm.params().speed, 3.0);
        assert_eq!(vm.params().intensity, 0.0);
        assert_eq!(vm.params().brightness, 0.2);
        let scene = &s.led.scenes[0];
        vm.load_scene(&s, &scene.id).unwrap();
        assert_eq!(vm.selected_kind(), scene.kind);
        assert_eq!(vm.params(), &scene.params.normalized());
        assert!(matches!(
            vm.request_start(&s),
            Ok(Op::LanternStartWith { .. })
        ));
    }
    #[test]
    fn observed_active_stealth_and_connection_gates() {
        let mut s = connected();
        let vm = LanternViewModel::new(&s);
        s.lantern.active = true;
        s.led.active_show = Some("fixture-show".into());
        s.led.show_progress = 0.4;
        assert_eq!(active_output(&s).unwrap().show_progress, Some(0.4));
        assert!(matches!(
            LanternViewModel::request_stop_show(&s),
            Ok(Op::StopLedShow)
        ));
        s.device.as_mut().unwrap().stealth = true;
        assert!(matches!(vm.request_start(&s), Err(Denied::Stealth)));
        assert!(matches!(
            LanternViewModel::request_stop(&s),
            Ok(Op::LanternStop)
        ));
        s.device.as_mut().unwrap().stealth = false;
        s.live.temp_display_epoch = Some(2);
        assert!(matches!(vm.request_start(&s), Err(Denied::NoDevice)));
    }
    #[test]
    fn schedule_preserves_midnight_and_blocks_invalid_enabled_empty_window() {
        let s = Snapshot::default();
        let mut vm = LanternViewModel::new(&s);
        vm.edit_schedule(|x| {
            x.enabled = true;
            x.start_hm = "23:30".into();
            x.end_hm = "1:05".into();
        });
        let Ok(Op::SetLedSchedule { schedule }) = vm.request_schedule(&s) else {
            panic!("schedule rejected")
        };
        assert_eq!(schedule.end_hm, "01:05");
        vm.edit_schedule(|x| x.end_hm = "23:30".into());
        assert!(matches!(
            vm.request_schedule(&s),
            Err(Denied::InvalidSchedule)
        ));
        vm.edit_schedule(|x| x.end_hm = "24:00".into());
        assert!(matches!(
            vm.request_schedule(&s),
            Err(Denied::InvalidSchedule)
        ));
    }
    #[test]
    fn builtin_copy_and_new_show_never_overwrite_id() {
        let mut s = connected();
        let mut vm = LanternViewModel::new(&s);
        let builtin = &s.led.shows[0];
        let id = builtin.id.clone();
        assert_eq!(vm.edit_show_from(&s, &id), Err(Denied::BuiltIn));
        assert!(matches!(
            LanternViewModel::request_delete_show(&s, &id),
            Err(Denied::BuiltIn)
        ));
        vm.copy_show(&s, &id).unwrap();
        vm.edit_show(|x| {
            x.id = id.clone();
            x.name = "Copy".into();
        })
        .unwrap();
        let Ok(Op::SaveLedShow { show }) = vm.request_save_show(&s) else {
            panic!("copy rejected")
        };
        assert!(show.id.is_empty() && !show.builtin);
        let mut custom = show;
        custom.id = "custom".into();
        s.led.shows.push(custom);
        vm.edit_show_from(&s, "custom").unwrap();
        vm.edit_show(|x| x.name = "Edited".into()).unwrap();
        s.led.shows.last_mut().unwrap().name = "External edit".into();
        assert!(matches!(vm.request_save_show(&s), Err(Denied::StaleDraft)));
        vm.new_show();
        assert!(matches!(vm.request_save_show(&s), Err(Denied::InvalidShow)));
        vm.edit_show(|x| {
            x.name = "New".into();
            x.steps[0].hold_s = f64::NAN;
        })
        .unwrap();
        assert!(matches!(vm.request_save_show(&s), Err(Denied::InvalidShow)));
    }
    #[test]
    fn brightness_capabilities_and_snapshot_sync() {
        let mut s = connected();
        let mut vm = LanternViewModel::new(&s);
        vm.set_brightness(&s, 0).unwrap();
        assert!(matches!(
            vm.request_brightness(&s),
            Ok(Op::SetBrightness { value: 38 })
        ));
        s.led.brightness = 38;
        vm.sync(&s);
        assert!(!vm.brightness_dirty());
        vm.set_effect("tide").unwrap();
        vm.sync(&s);
        assert_eq!(vm.selected_kind(), LanternKind::Tide);
        s.led.kind = Some(LanternKind::Tide);
        vm.sync(&s);
        assert!(!vm.selection_dirty());
        s.device.as_mut().unwrap().family = Family::Proxy;
        assert!(matches!(
            vm.request_brightness(&s),
            Err(Denied::UnsupportedBrightness)
        ));
    }
    #[test]
    fn virtual_lantern_requires_observed_demo_identity_without_ble_id() {
        let mut s = connected();
        s.connection.device_id = None;
        assert!(!super::connected(&s));
        s.device.as_mut().unwrap().is_demo = true;
        s.device.as_mut().unwrap().serial = "virtual-fixture".into();
        s.live.temp_display_epoch = None;
        assert!(!super::connected(&s));
        s.live.temp_display_epoch = Some(0);
        assert!(!super::connected(&s));
        s.live.temp_display_epoch = Some(7);
        let mut vm = LanternViewModel::new(&s);
        assert!(super::connected(&s));
        assert!(matches!(
            vm.request_start(&s),
            Ok(Op::LanternStartWith { .. })
        ));
        s.live.temp_display_epoch = Some(8);
        assert!(matches!(vm.request_start(&s), Err(Denied::NoDevice)));
        vm.sync(&s);
        s.lantern.active = true;
        assert!(active_output(&s).is_some());
        s.device.as_mut().unwrap().serial.clear();
        assert!(active_output(&s).is_none());
    }
}
