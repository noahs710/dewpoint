//! Local Rune TextEdit state for named flash profiles. Never dispatches or
//! opens a Store; separate draft model supplies the saved slot authority.
use crate::profile_view_model::{Denied, ProfileViewModel};
use dewpoint_core::{
    codec::Rgb,
    fields::Family,
    profile::ProfileLighting,
    snapshot::{ConnStatus, Snapshot},
};
use rune::TextEdit;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileField {
    Name,
    Hex,
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    state: ConnStatus,
    id: Option<String>,
    device: Option<(String, Family, bool)>,
    epoch: Option<u64>,
}
fn identity(s: &Snapshot) -> Identity {
    Identity {
        state: s.connection.status,
        id: s.connection.device_id.clone(),
        device: s
            .device
            .as_ref()
            .map(|d| (d.serial.clone(), d.family, d.is_demo)),
        epoch: s.live.temp_display_epoch,
    }
}
struct SlotText {
    name: TextEdit,
    hex: TextEdit,
    observed_name: String,
    observed_hex: String,
    name_error: bool,
    hex_error: bool,
}
impl SlotText {
    fn new(name: String, hex: String) -> Self {
        let name_error = !valid_name(&name);
        let hex_error = !valid_hex(&hex);
        Self {
            name: TextEdit::new(name.clone()),
            hex: TextEdit::new(hex.clone()),
            observed_name: name,
            observed_hex: hex,
            name_error,
            hex_error,
        }
    }
}
pub struct ProfileTextEditor {
    identity: Option<Identity>,
    generation: u64,
    slots: Vec<SlotText>,
    exhausted: bool,
}
impl std::fmt::Debug for ProfileTextEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProfileTextEditor")
            .field("generation", &self.generation)
            .field("slots", &self.slots.len())
            .finish_non_exhaustive()
    }
}
impl Default for ProfileTextEditor {
    fn default() -> Self {
        Self {
            identity: None,
            generation: 0,
            slots: vec![],
            exhausted: false,
        }
    }
}
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 29
}
pub fn valid_hex(hex: &str) -> bool {
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())
}
fn model_values(model: &ProfileViewModel, slot: u8) -> (String, String) {
    (
        model
            .draft(slot)
            .map(|p| p.name.clone())
            .unwrap_or_default(),
        model.hex_text(slot).unwrap_or_default(),
    )
}
fn is_inert(s: &Snapshot, preview: bool) -> bool {
    preview
        && s.connection.status == ConnStatus::Disconnected
        && s.device.is_none()
        && s.carta.is_none()
}
fn is_demo(s: &Snapshot, owned_demo: bool) -> bool {
    owned_demo
        && s.connection.status == ConnStatus::Connected
        && s.device
            .as_ref()
            .is_some_and(|d| d.is_demo && !d.serial.trim().is_empty())
        && s.live.temp_display_epoch.is_some_and(|e| e != 0)
        && s.carta.is_none()
}
fn is_live(s: &Snapshot, owned_live: bool) -> bool {
    if !owned_live {
        return false;
    }
    crate::live_device_control_candidate::capture(crate::live_device_control_candidate::Context {
        owner: crate::live_device_control_candidate::Owner::ExplicitLive,
        closed: false,
        pending: 0,
        snapshot: s,
    })
    .is_ok()
}
impl ProfileTextEditor {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn sync(&mut self, model: &ProfileViewModel, s: &Snapshot) {
        let key = identity(s);
        if self.identity.as_ref() != Some(&key) || self.slots.len() != 4 {
            let Some(next) = self.generation.checked_add(1) else {
                self.exhausted = true;
                return;
            };
            self.generation = next;
            self.identity = Some(key);
            self.slots = (0..4)
                .map(|slot| {
                    let (n, h) = model_values(model, slot);
                    SlotText::new(n, h)
                })
                .collect();
            return;
        }
        for slot in 0..4u8 {
            let (name, hex) = model_values(model, slot);
            let field = &mut self.slots[slot as usize];
            // Keep invalid preview text visible while model has not accepted it;
            // matching accepted inputs retain caret and selection state.
            if field.observed_name != name {
                if field.name.text != name {
                    field.name = TextEdit::new(name.clone());
                }
                field.name_error = !valid_name(&name);
                field.observed_name = name;
            }
            if field.observed_hex != hex {
                if field.hex.text != hex {
                    field.hex = TextEdit::new(hex.clone());
                }
                field.hex_error = !valid_hex(&hex);
                field.observed_hex = hex;
            }
        }
    }
    pub fn reset_slot(&mut self, model: &ProfileViewModel, s: &Snapshot, slot: u8) {
        self.sync(model, s);
        if let Some(field) = self.slots.get_mut(slot as usize) {
            let (n, h) = model_values(model, slot);
            *field = SlotText::new(n, h);
        }
    }
    pub fn get(&self, slot: u8, field: ProfileField) -> Option<&TextEdit> {
        let s = self.slots.get(slot as usize)?;
        Some(match field {
            ProfileField::Name => &s.name,
            ProfileField::Hex => &s.hex,
        })
    }
    pub fn invalid(&self, slot: u8, field: ProfileField) -> bool {
        self.slots.get(slot as usize).is_none_or(|s| match field {
            ProfileField::Name => s.name_error,
            ProfileField::Hex => s.hex_error,
        })
    }
    pub fn permit_save(&self, model: &ProfileViewModel, s: &Snapshot, slot: u8) -> bool {
        if self.exhausted || self.identity.as_ref() != Some(&identity(s)) {
            return false;
        }
        let Some(d) = model.draft(slot) else {
            return false;
        };
        let Some(f) = self.slots.get(slot as usize) else {
            return false;
        };
        let lighting_kept = matches!(
            d.lighting,
            ProfileLighting::Legacy | ProfileLighting::Preserve
        );
        !f.name_error
            && valid_name(&f.name.text)
            && f.name.text == d.name
            && (lighting_kept
                || !f.hex_error
                    && valid_hex(&f.hex.text)
                    && Some(f.hex.text.as_str()) == model.hex_text(slot).as_deref())
            && model.save_availability(s, slot).is_ok()
    }
    pub fn allowed(
        &self,
        model: &ProfileViewModel,
        s: &Snapshot,
        preview: bool,
        owned_demo: bool,
        slot: u8,
        field: ProfileField,
    ) -> bool {
        self.allowed_scoped(model, s, preview, owned_demo, false, slot, field)
    }
    pub fn edit_mut(
        &mut self,
        model: &ProfileViewModel,
        s: &Snapshot,
        preview: bool,
        owned_demo: bool,
        generation: u64,
        slot: u8,
        field: ProfileField,
    ) -> Option<&mut TextEdit> {
        self.edit_mut_scoped(
            model, s, preview, owned_demo, false, generation, slot, field,
        )
    }
    pub fn changed(
        &mut self,
        model: &mut ProfileViewModel,
        s: &Snapshot,
        preview: bool,
        owned_demo: bool,
        generation: u64,
        slot: u8,
        field: ProfileField,
    ) -> Result<(), Denied> {
        self.changed_scoped(
            model, s, preview, owned_demo, false, generation, slot, field,
        )
    }
    pub fn allowed_scoped(
        &self,
        model: &ProfileViewModel,
        s: &Snapshot,
        preview: bool,
        owned_demo: bool,
        owned_live: bool,
        slot: u8,
        field: ProfileField,
    ) -> bool {
        if self.exhausted
            || self.identity.as_ref() != Some(&identity(s))
            || (!is_inert(s, preview) && !is_demo(s, owned_demo) && !is_live(s, owned_live))
        {
            return false;
        }
        let Some(d) = model.draft(slot) else {
            return false;
        };
        if field == ProfileField::Hex {
            return model.saving_slot() != Some(slot)
                && matches!(
                    d.lighting,
                    ProfileLighting::Color | ProfileLighting::Mood { .. }
                );
        }
        true
    }
    pub fn edit_mut_scoped(
        &mut self,
        model: &ProfileViewModel,
        s: &Snapshot,
        preview: bool,
        owned_demo: bool,
        owned_live: bool,
        generation: u64,
        slot: u8,
        field: ProfileField,
    ) -> Option<&mut TextEdit> {
        if generation != self.generation
            || !self.allowed_scoped(model, s, preview, owned_demo, owned_live, slot, field)
        {
            return None;
        }
        let f = self.slots.get_mut(slot as usize)?;
        Some(match field {
            ProfileField::Name => &mut f.name,
            ProfileField::Hex => &mut f.hex,
        })
    }
    pub fn changed_scoped(
        &mut self,
        model: &mut ProfileViewModel,
        s: &Snapshot,
        preview: bool,
        owned_demo: bool,
        owned_live: bool,
        generation: u64,
        slot: u8,
        field: ProfileField,
    ) -> Result<(), Denied> {
        if generation != self.generation
            || !self.allowed_scoped(model, s, preview, owned_demo, owned_live, slot, field)
        {
            return Err(Denied::ConnectionUnverified);
        }
        let input = self
            .get(slot, field)
            .ok_or(Denied::SlotUnavailable)?
            .text
            .clone();
        let result = match field {
            ProfileField::Name => {
                if is_inert(s, preview) {
                    model.edit_preview_fields(s, slot, |p| p.name = input.clone())
                } else {
                    model.edit_fields(slot, |p| p.name = input.clone())
                }
            }
            ProfileField::Hex => {
                if is_inert(s, preview) {
                    if !valid_hex(&input) {
                        Err(Denied::InvalidColorInput)
                    } else {
                        let rgb = Rgb::from_hex(input.strip_prefix('#').unwrap_or(&input))
                            .ok_or(Denied::InvalidColorInput)?;
                        model.set_preview_color(s, slot, rgb)
                    }
                } else {
                    model.set_hex(slot, input.clone())
                }
            }
        };
        if let Some(f) = self.slots.get_mut(slot as usize) {
            match field {
                ProfileField::Name => f.name_error = result.is_err() || !valid_name(&input),
                ProfileField::Hex => f.hex_error = result.is_err() || !valid_hex(&input),
            }
        }
        self.sync(model, s);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_preview_name_and_identity_generation_never_save() {
        let s = Snapshot::default();
        let mut model = ProfileViewModel::default();
        model.sync(&s);
        let mut e = ProfileTextEditor::default();
        e.sync(&model, &s);
        let old = e.generation();
        e.edit_mut(&model, &s, true, false, old, 0, ProfileField::Name)
            .unwrap()
            .text
            .clear();
        assert!(
            e.changed(&mut model, &s, true, false, old, 0, ProfileField::Name)
                .is_err()
        );
        assert!(e.invalid(0, ProfileField::Name));
        e.edit_mut(&model, &s, true, false, old, 0, ProfileField::Name)
            .unwrap()
            .text = "Local name".into();
        e.changed(&mut model, &s, true, false, old, 0, ProfileField::Name)
            .unwrap();
        assert_eq!(model.draft(0).unwrap().name, "Local name");
        assert!(!e.permit_save(&model, &s, 0));
        let mut demo = Snapshot::default();
        demo.connection.status = ConnStatus::Connected;
        demo.device = Some(dewpoint_core::snapshot::DeviceInfo {
            is_demo: true,
            serial: "fixture".into(),
            ..Default::default()
        });
        demo.live.temp_display_epoch = Some(1);
        model.sync(&demo);
        e.sync(&model, &demo);
        assert!(
            e.edit_mut(&model, &demo, false, true, old, 0, ProfileField::Name)
                .is_none()
        );
        assert_ne!(model.draft(0).unwrap().name, "Local name");
    }
    #[test]
    fn invalid_hex_and_text_mismatch_block_demo_save() {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.device = Some(dewpoint_core::snapshot::DeviceInfo {
            is_demo: true,
            serial: "fixture".into(),
            ..Default::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.profiles[0].lighting_format = dewpoint_core::profile::ProfileLightingFormat::CborColor;
        let mut model = ProfileViewModel::default();
        model.sync(&s);
        model.set_lighting(0, ProfileLighting::Color).unwrap();
        let mut e = ProfileTextEditor::default();
        e.sync(&model, &s);
        let g = e.generation();
        e.edit_mut(&model, &s, false, true, g, 0, ProfileField::Hex)
            .unwrap()
            .text = "#12".into();
        e.changed(&mut model, &s, false, true, g, 0, ProfileField::Hex)
            .unwrap();
        assert!(e.invalid(0, ProfileField::Hex));
        assert!(!e.permit_save(&model, &s, 0));
        e.edit_mut(&model, &s, false, true, g, 0, ProfileField::Hex)
            .unwrap()
            .text = "#ABCDEF".into();
        e.changed(&mut model, &s, false, true, g, 0, ProfileField::Hex)
            .unwrap();
        assert!(e.permit_save(&model, &s, 0));
        e.edit_mut(&model, &s, false, true, g, 0, ProfileField::Name)
            .unwrap()
            .text = "Uncommitted".into();
        assert!(!e.permit_save(&model, &s, 0));
        assert!(
            e.edit_mut(&model, &s, false, false, g, 0, ProfileField::Name)
                .is_none()
        );
    }
}
