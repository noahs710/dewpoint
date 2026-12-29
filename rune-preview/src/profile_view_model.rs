use dewpoint_core::codec::{ANIM_STEADY, Rgb};
use dewpoint_core::engine::Op;
use dewpoint_core::fields::{ChamberType, DeviceFamily, Family, PEAK_XL_INTENSITY};
use dewpoint_core::profile::{Profile, ProfileCaps, ProfileLighting, ProfileLightingFormat, SLOT_COUNT};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};

/// Capability matrix for the slot editor: the connected device's family, or the remembered
/// last family when nothing is connected. CARTA has no flash profile slots.
pub fn editor_caps(s: &Snapshot) -> Option<ProfileCaps> {
    editor_family(s).puffco().map(Family::profile_caps)
}

pub fn editor_family(s: &Snapshot) -> DeviceFamily {
    s.device_family()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConnectionKey {
    /// None identifies an in-process demo, never a physical transport.
    id: Option<String>,
    serial: String,
    family: Family,
    epoch: u64,
}

fn connection_key(snap: &Snapshot) -> Option<ConnectionKey> {
    if snap.connection.status != ConnStatus::Connected || snap.carta.is_some() {
        return None;
    }
    let dev = snap.device.as_ref()?;
    let epoch = snap.live.temp_display_epoch.filter(|e| *e != 0)?;
    let id = if dev.is_demo {
        // The engine intentionally has no BLE transport ID for virtual devices.
        // Keep this identity local; never synthesize a reconnect target.
        if dev.serial.trim().is_empty() {
            return None;
        }
        None
    } else {
        Some(
            snap.connection
                .device_id
                .clone()
                .filter(|id| !id.is_empty())?,
        )
    };
    Some(ConnectionKey {
        id,
        serial: dev.serial.clone(),
        family: dev.family,
        epoch,
    })
}

/// The separately observed Peak XL preset is a discrete wire value, not
/// an extension of the standard 0..1 intensity slider. Authoring it is
/// available only on a connected, verified Peak with a known 3DXL chamber.
pub fn xl_authoring_available(s: &Snapshot) -> bool {
    connection_key(s).is_some()
        && !s.live.stale
        && s.device.as_ref().is_some_and(|d| d.family == Family::Peak && d.chamber == ChamberType::Xl)
}

fn locked(s: &Snapshot) -> bool {
    s.live.heating || s.live.state.is_heating() || s.session.active || s.curve_run.is_some()
}

fn saved_slot(s: &Snapshot, slot: u8) -> Option<&Profile> {
    if slot as usize >= SLOT_COUNT {
        return None;
    }
    let mut matching = s.profiles.iter().filter(|p| p.slot == slot);
    let found = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(found)
}

#[derive(Debug, Clone, PartialEq)]
struct Draft {
    profile: Profile,
    base: Option<Profile>,
    hex: Option<String>,
    // A newer confirmed flash value arrived while this local draft was dirty.
    // Keep the draft for review; never use it to overwrite the newer baseline.
    conflicted: bool,
}

fn make_draft(s: &Snapshot, slot: u8) -> Draft {
    let base = saved_slot(s, slot).cloned();
    Draft {
        profile: base.clone().unwrap_or_else(|| Profile::default_slot(slot)),
        base,
        hex: None,
        conflicted: false,
    }
}

/// Transport sends only the paired operation, after an explicit button action.
/// Receipt IDs are opaque and should be kept with the matching async response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveToken(u64);

#[derive(Debug)]
struct PendingSave {
    token: SaveToken,
    key: ConnectionKey,
    submitted: Profile,
    baseline: Profile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
    Confirmed,
    ConfirmedNewerDraftRetained,
    Failure(String),
    ConnectionChanged,
    /// A successful command is not sufficient without an exact current slot readback.
    Unconfirmed,
    Ignored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    SlotUnavailable,
    ConnectionUnverified,
    SessionLocked,
    SavePending,
    DraftConflict,
    InvalidLighting,
    InvalidColorInput,
    InvalidProfile,
    Unchanged,
    AlreadySelected,
    ReceiptExhausted,
}

/// Pure local profile UI state. Neither sync nor edits produce device commands.
/// A changed connection identity discards old drafts rather than applying one
/// device's flash draft to another (including a reconnect of the same device).
#[derive(Debug, Default)]
pub struct ProfileViewModel {
    key: Option<ConnectionKey>,
    slots: Vec<Draft>,
    pending: Option<PendingSave>,
    next_token: u64,
    preview_active: bool,
    focused_slot: Option<u8>,
    xl_authoring: bool,
}

impl ProfileViewModel {
    pub fn sync(&mut self, s: &Snapshot) {
        let key = connection_key(s);
        self.xl_authoring = xl_authoring_available(s);
        if self.preview_active
            && (s.connection.status != ConnStatus::Disconnected || s.device.is_some())
        {
            self.preview_active = false;
            self.focused_slot = None;
            self.slots.clear();
        }
        if self.key != key || self.slots.len() != SLOT_COUNT {
            self.key = key;
            self.pending = None;
            self.preview_active = false;
            self.focused_slot = None;
            self.slots = (0..SLOT_COUNT as u8)
                .map(|slot| make_draft(s, slot))
                .collect();
            return;
        }
        for slot in 0..SLOT_COUNT as u8 {
            let old = &mut self.slots[slot as usize];
            let incoming = saved_slot(s, slot).cloned();
            if old.base == incoming {
                continue;
            }
            // A submitted draft must not be consumed by generic snapshot sync
            // before its matched success receipt, even if readback came first.
            let saving = self
                .pending
                .as_ref()
                .is_some_and(|p| p.submitted.slot == slot);
            let clean = old
                .base
                .as_ref()
                .is_some_and(|base| !dirty(&old.profile, base))
                && old.hex.as_ref().is_none_or(|s| decode_hex(s).is_some());
            // On a partially hydrated connection, an absent baseline has
            // no editable saved slot yet. Its first real readback is not an
            // external edit. A dirty draft whose old baseline disappeared is
            // different: its existing conflict must remain for review.
            let first_readback = old.base.is_none() && !old.conflicted;
            if !saving && ((clean && !old.conflicted) || first_readback || self.key.is_none()) {
                *old = make_draft(s, slot);
            } else {
                // A save acknowledgement owns its eventual readback. Outside
                // that exact pending write, a changed saved slot is a conflict,
                // not permission to publish the old local values.
                old.conflicted |= !saving;
                old.base = incoming;
            }
        }
    }

    /// Explicit inert UI edit lane. No connected or connecting snapshot can
    /// enable it, and sync destroys these drafts before any real connection.
    fn admit_preview(&mut self, s: &Snapshot, slot: u8) -> Result<(), Denied> {
        if s.connection.status != ConnStatus::Disconnected
            || s.device.is_some()
            || self.key.is_some()
        {
            return Err(Denied::ConnectionUnverified);
        }
        if slot as usize >= SLOT_COUNT {
            return Err(Denied::SlotUnavailable);
        }
        if self.slots.len() != SLOT_COUNT {
            self.sync(s);
        }
        self.preview_active = true;
        Ok(())
    }

    pub fn preview_active(&self) -> bool {
        self.preview_active
    }
    pub fn focused_slot(&self) -> Option<u8> {
        self.focused_slot
    }

    /// UI focus only; never changes active_slot or creates SelectSlot.
    pub fn focus_draft(&mut self, s: &Snapshot, slot: u8) -> Result<(), Denied> {
        if self.draft(slot).is_none() {
            return Err(Denied::SlotUnavailable);
        }
        if self.key.is_none() {
            self.admit_preview(s, slot)?;
        } else if self.key != connection_key(s) {
            return Err(Denied::ConnectionUnverified);
        }
        self.focused_slot = Some(slot);
        Ok(())
    }

    pub fn edit_preview_fields(
        &mut self,
        s: &Snapshot,
        slot: u8,
        edit: impl FnOnce(&mut Profile),
    ) -> Result<(), Denied> {
        self.admit_preview(s, slot)?;
        let d = &mut self.slots[slot as usize];
        let mut p = d.profile.clone();
        edit(&mut p);
        p.slot = slot;
        p.color = d.profile.color;
        p.lighting = d.profile.lighting.clone();
        p.lighting_format = ProfileLightingFormat::Unknown;
        if let Some(caps) = editor_caps(s) {
            if !caps.boost {
                p.boost_temp_f = d.profile.boost_temp_f;
                p.boost_time_s = d.profile.boost_time_s;
            }
            if caps.vapor_intensity {
                p.intensity = caps.quantize_intensity(p.intensity);
            }
        }
        p.validate().map_err(|_| Denied::InvalidProfile)?;
        d.profile = p;
        Ok(())
    }

    pub fn set_preview_color(&mut self, s: &Snapshot, slot: u8, rgb: Rgb) -> Result<(), Denied> {
        self.admit_preview(s, slot)?;
        let d = &mut self.slots[slot as usize];
        d.profile.color = Rgb {
            anim: ANIM_STEADY,
            ..rgb
        };
        d.profile.lighting = ProfileLighting::Color;
        d.profile.lighting_format = ProfileLightingFormat::Unknown;
        d.hex = None;
        Ok(())
    }

    pub fn reset_preview(&mut self, s: &Snapshot, slot: u8) -> Result<(), Denied> {
        self.admit_preview(s, slot)?;
        self.slots[slot as usize] = make_draft(s, slot);
        Ok(())
    }

    pub fn draft(&self, slot: u8) -> Option<&Profile> {
        self.slots.get(slot as usize).map(|d| &d.profile)
    }

    pub fn saved(&self, slot: u8) -> Option<&Profile> {
        self.slots.get(slot as usize)?.base.as_ref()
    }

    pub fn is_dirty(&self, slot: u8) -> bool {
        self.draft(slot)
            .zip(self.saved(slot))
            .is_some_and(|(d, s)| dirty(d, s))
    }

    pub fn is_conflicted(&self, slot: u8) -> bool {
        self.slots.get(slot as usize).is_some_and(|d| d.conflicted)
    }

    pub fn saving_slot(&self) -> Option<u8> {
        self.pending.as_ref().map(|p| p.submitted.slot)
    }

    /// Profile fields only. The caller cannot change the slot or its
    /// lighting intent/format through this general editor.
    pub fn edit_fields(&mut self, slot: u8, edit: impl FnOnce(&mut Profile)) -> Result<(), Denied> {
        if self.key.is_none() {
            return Err(Denied::ConnectionUnverified);
        }
        let caps = self
            .key
            .as_ref()
            .ok_or(Denied::ConnectionUnverified)?
            .family
            .profile_caps();
        let d = self
            .slots
            .get_mut(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        let base = d.base.as_ref().ok_or(Denied::SlotUnavailable)?;
        let mut p = d.profile.clone();
        edit(&mut p);
        p.slot = slot;
        p.color = d.profile.color;
        p.lighting = d.profile.lighting.clone();
        p.lighting_format = base.lighting_format;
        if !caps.boost {
            p.boost_temp_f = base.boost_temp_f;
            p.boost_time_s = base.boost_time_s;
        }
        if caps.vapor_intensity && p.intensity != d.profile.intensity {
            // Preserve an existing observed intensity on unrelated edits. A
            // changed value must be standard 0..1 or the explicit, verified XL
            // preset — no arbitrary interval from 1.0 to 1.5, no Proxy XL.
            if !(0.0..=1.0).contains(&p.intensity)
                && !(caps.family == Family::Peak && self.xl_authoring && p.intensity == PEAK_XL_INTENSITY)
            {
                return Err(Denied::InvalidProfile);
            }
            p.intensity = caps.quantize_intensity(p.intensity);
        }
        d.profile = p;
        Ok(())
    }

    /// Explicit local lighting-mode change. A pending slot save locks
    /// lighting controls (but permits non-lighting edits for that slot).
    pub fn set_lighting(&mut self, slot: u8, lighting: ProfileLighting) -> Result<(), Denied> {
        let family = self.lighting_edit_allowed(slot)?;
        let d = self
            .slots
            .get_mut(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        let saved = d.base.as_ref().ok_or(Denied::SlotUnavailable)?;
        let mut proposed = d.profile.clone();
        proposed.lighting = lighting;
        proposed.lighting_format = saved.lighting_format;
        if matches!(
            proposed.lighting,
            ProfileLighting::Legacy | ProfileLighting::Preserve
        ) {
            proposed.lighting = ProfileLighting::Preserve;
            proposed.color = saved.color;
        } else {
            proposed.color.anim = ANIM_STEADY;
        }
        if !valid_lighting(&proposed, saved, family) {
            return Err(Denied::InvalidLighting);
        }
        d.profile = proposed;
        d.hex = None;
        Ok(())
    }

    fn lighting_edit_allowed(&self, slot: u8) -> Result<Family, Denied> {
        let key = self.key.as_ref().ok_or(Denied::ConnectionUnverified)?;
        if self.saving_slot() == Some(slot) {
            return Err(Denied::SavePending);
        }
        Ok(key.family)
    }

    pub fn hex_text(&self, slot: u8) -> Option<String> {
        let d = self.slots.get(slot as usize)?;
        Some(d.hex.clone().unwrap_or_else(|| {
            format!(
                "#{:02X}{:02X}{:02X}",
                d.profile.color.r, d.profile.color.g, d.profile.color.b
            )
        }))
    }

    pub fn set_hex(&mut self, slot: u8, input: String) -> Result<(), Denied> {
        let family = self.lighting_edit_allowed(slot)?;
        let d = self
            .slots
            .get_mut(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        if !matches!(
            d.profile.lighting,
            ProfileLighting::Color | ProfileLighting::Mood { .. }
        ) {
            return Err(Denied::InvalidLighting);
        }
        // Keep incomplete text as a local draft; saving remains gated.
        if let Some(color) = decode_hex(&input) {
            // Hex edits and swatches are both RGB-only edits. Preserve a
            // supported compact animation rather than silently choosing steady.
            let anim = if d.base.as_ref().is_some_and(|p| p.lighting_format == ProfileLightingFormat::Compact)
                && family.profile_caps().animation_supported(d.profile.color.anim)
            {
                d.profile.color.anim
            } else {
                ANIM_STEADY
            };
            d.profile.color = Rgb { anim, ..color };
        }
        d.hex = Some(input);
        Ok(())
    }

    pub fn set_color(&mut self, slot: u8, rgb: Rgb) -> Result<(), Denied> {
        let family = self.lighting_edit_allowed(slot)?;
        let d = self
            .slots
            .get_mut(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        if !matches!(
            d.profile.lighting,
            ProfileLighting::Color | ProfileLighting::Mood { .. }
        ) {
            return Err(Denied::InvalidLighting);
        }
        // Proxy keeps the chosen compact animation when only the RGB changes.
        let anim = if family.profile_caps().animation_supported(d.profile.color.anim) {
            d.profile.color.anim
        } else {
            ANIM_STEADY
        };
        d.profile.color = Rgb { anim, ..rgb };
        d.hex = None;
        Ok(())
    }

    /// Compact RGB animation byte (lumaAnim) for families that support raw animation (Proxy).
    pub fn set_animation(&mut self, slot: u8, anim: u8) -> Result<(), Denied> {
        let family = self.lighting_edit_allowed(slot)?;
        if !family.profile_caps().animation_supported(anim) {
            return Err(Denied::InvalidLighting);
        }
        let d = self
            .slots
            .get_mut(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        let saved = d.base.as_ref().ok_or(Denied::SlotUnavailable)?;
        if !matches!(saved.lighting_format, ProfileLightingFormat::Compact) {
            return Err(Denied::InvalidLighting);
        }
        if !matches!(
            d.profile.lighting,
            ProfileLighting::Color | ProfileLighting::Mood { .. }
        ) {
            return Err(Denied::InvalidLighting);
        }
        d.profile.color.anim = anim;
        Ok(())
    }

    #[cfg(test)]
    pub fn reset_fields(&mut self, slot: u8) -> Result<(), Denied> {
        self.edit_fields(slot, |p| *p = Profile::default_slot(slot))
    }

    pub fn revert(&mut self, slot: u8) -> Result<(), Denied> {
        self.lighting_edit_allowed(slot)?;
        let d = self
            .slots
            .get_mut(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        d.profile = d.base.clone().ok_or(Denied::SlotUnavailable)?;
        d.hex = None;
        d.conflicted = false;
        Ok(())
    }

    fn admit(&self, s: &Snapshot, slot: u8) -> Result<&Profile, Denied> {
        if self.key.is_none() || self.key != connection_key(s) {
            return Err(Denied::ConnectionUnverified);
        }
        if locked(s) {
            return Err(Denied::SessionLocked);
        }
        if self.pending.is_some() {
            return Err(Denied::SavePending);
        }
        let d = self
            .slots
            .get(slot as usize)
            .ok_or(Denied::SlotUnavailable)?;
        let current = saved_slot(s, slot).ok_or(Denied::SlotUnavailable)?;
        if d.base.as_ref() != Some(current) {
            return Err(Denied::SlotUnavailable);
        }
        Ok(&d.profile)
    }

    pub fn request_select(&self, s: &Snapshot, slot: u8) -> Result<Op, Denied> {
        self.admit(s, slot)?;
        let saved = saved_slot(s, slot).ok_or(Denied::SlotUnavailable)?;
        saved.validate_selection(self.key.as_ref().ok_or(Denied::ConnectionUnverified)?.family)
            .map_err(|_| Denied::InvalidProfile)?;
        if s.active_slot == Some(slot) {
            return Err(Denied::AlreadySelected);
        }
        Ok(Op::SelectSlot { slot })
    }

    /// Validate current authoritative snapshot and editor state before making
    /// a command available. Save is independent of selection.
    pub fn save_availability(&self, s: &Snapshot, slot: u8) -> Result<(), Denied> {
        let draft = self.admit(s, slot)?;
        let saved = saved_slot(s, slot).ok_or(Denied::SlotUnavailable)?;
        let d = &self.slots[slot as usize];
        if d.conflicted {
            return Err(Denied::DraftConflict);
        }
        if d.hex.as_ref().is_some_and(|s| decode_hex(s).is_none()) {
            return Err(Denied::InvalidColorInput);
        }
        if !valid_lighting(
            draft,
            saved,
            self.key
                .as_ref()
                .ok_or(Denied::ConnectionUnverified)?
                .family,
        ) {
            return Err(Denied::InvalidLighting);
        }
        if !dirty(draft, saved) {
            return Err(Denied::Unchanged);
        }
        // Reject nonfinite values and invalid profile fields rather than
        // silently dispatch an unintended out-of-range draft.
        let family = self.key.as_ref().ok_or(Denied::ConnectionUnverified)?.family;
        let chamber = if xl_authoring_available(s) { ChamberType::Xl } else { ChamberType::Unknown };
        draft.validate_save(family, chamber, Some(saved)).map_err(|_| Denied::InvalidProfile)?;
        if s.settings.emergency_cutoff {
            let cutoff = dewpoint_core::fields::validated_emergency_cutoff_f(s.settings.emergency_cutoff_f)
                .ok_or(Denied::InvalidProfile)?;
            if draft.temp_f >= cutoff { return Err(Denied::InvalidProfile); }
        }
        Ok(())
    }

    pub fn request_save(&mut self, s: &Snapshot, slot: u8) -> Result<(SaveToken, Op), Denied> {
        self.request_save_inner(s, slot, false)
    }

    /// The live owner requires host-side validation of the exact displayed
    /// flash baseline, after queuing and immediately before any writes.
    pub fn request_live_save(&mut self, s: &Snapshot, slot: u8) -> Result<(SaveToken, Op), Denied> {
        if self.key.as_ref().is_none_or(|key| key.id.is_none()) {
            return Err(Denied::ConnectionUnverified);
        }
        self.request_save_inner(s, slot, true)
    }

    fn request_save_inner(&mut self, s: &Snapshot, slot: u8, conditional: bool) -> Result<(SaveToken, Op), Denied> {
        self.save_availability(s, slot)?;
        let submitted = self.draft(slot).ok_or(Denied::SlotUnavailable)?.clone();
        let saved = saved_slot(s, slot).ok_or(Denied::SlotUnavailable)?;
        let key = self.key.clone().ok_or(Denied::ConnectionUnverified)?;
        let profile = save_payload(&submitted, saved, key.family);
        self.next_token = self
            .next_token
            .checked_add(1)
            .ok_or(Denied::ReceiptExhausted)?;
        let token = SaveToken(self.next_token);
        self.pending = Some(PendingSave {
            token,
            key,
            submitted,
            baseline: saved.clone(),
        });
        let op = if conditional {
            Op::SaveProfileIfCurrent { profile, expected: saved.clone() }
        } else {
            Op::SaveProfile { profile }
        };
        Ok((token, op))
    }

    /// Final pre-dispatch check against the fresh authoritative snapshot.
    /// A connection identity key alone cannot prove that the slot baseline
    /// used to create this pending Save still owns the current flash values.
    pub fn pending_save_matches(&self, token: SaveToken, s: &Snapshot) -> bool {
        self.pending.as_ref().is_some_and(|p| {
            p.token == token
                && self.key.as_ref() == Some(&p.key)
                && connection_key(s).as_ref() == Some(&p.key)
                && !locked(s)
                && saved_slot(s, p.submitted.slot) == Some(&p.baseline)
        })
    }

    /// The host captures canonical slot readback immediately after the
    /// successful engine call; latest is the current watch snapshot on receipt.
    /// Neither receipt path issues a command. Late/mismatched tokens do nothing.
    pub fn complete_save(
        &mut self,
        token: SaveToken,
        result: Result<Profile, String>,
        latest: &Snapshot,
    ) -> Receipt {
        if self.pending.as_ref().is_none_or(|p| p.token != token) {
            return Receipt::Ignored;
        }
        let pending = self.pending.take().expect("matched pending token");
        if connection_key(latest).as_ref() != Some(&pending.key)
            || self.key.as_ref() != Some(&pending.key)
        {
            self.sync(latest);
            return Receipt::ConnectionChanged;
        }
        let slot = pending.submitted.slot;
        // Do not run generic sync before matching submitted/raw draft equality.
        let receipt = match result {
            Err(err) => Receipt::Failure(err),
            Ok(canonical)
                if canonical.slot != slot || saved_slot(latest, slot) != Some(&canonical) =>
            {
                Receipt::Unconfirmed
            }
            Ok(canonical) => {
                let Some(d) = self.slots.get_mut(slot as usize) else {
                    return Receipt::Unconfirmed;
                };
                let unchanged = d.profile == pending.submitted;
                d.base = Some(canonical.clone());
                d.conflicted = false;
                if unchanged {
                    d.profile = canonical;
                    d.hex = None;
                    Receipt::Confirmed
                } else {
                    Receipt::ConfirmedNewerDraftRetained
                }
            }
        };
        // For failed/unconfirmed receipts, refresh bases but keep the exact
        // matching slot draft, even if it happens to compare clean.
        if matches!(receipt, Receipt::Failure(_) | Receipt::Unconfirmed) {
            let draft = self.slots.get(slot as usize).cloned();
            self.sync(latest);
            if let Some(mut d) = draft {
                let incoming = saved_slot(latest, slot).cloned();
                // If a rejected/unconfirmed write changed flash, retrying an
                // old draft is unsafe even if generic sync observed it first.
                d.conflicted |= incoming.as_ref() != Some(&pending.baseline);
                d.base = incoming;
                self.slots[slot as usize] = d;
            }
        } else {
            self.sync(latest);
        }
        receipt
    }
}

fn decode_hex(input: &str) -> Option<Rgb> {
    let digits = input.strip_prefix('#').unwrap_or(input);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    Some(Rgb {
        r: (value >> 16) as u8,
        g: (value >> 8) as u8,
        b: value as u8,
        anim: ANIM_STEADY,
    })
}

fn valid_lighting(draft: &Profile, saved: &Profile, family: Family) -> bool {
    match &draft.lighting {
        ProfileLighting::Legacy | ProfileLighting::Preserve => true,
        ProfileLighting::Color => {
            let format_ok = matches!(saved.lighting_format, ProfileLightingFormat::Compact)
                || family == Family::Peak
                    && matches!(
                        saved.lighting_format,
                        ProfileLightingFormat::CborColor | ProfileLightingFormat::CborMood
                    )
                || family == Family::Proxy
                    && matches!(saved.lighting_format, ProfileLightingFormat::ToadCborColor | ProfileLightingFormat::ToadCborMood);
            let anim_ok = match family {
                Family::Peak => true,
                Family::Proxy if saved.lighting_format == ProfileLightingFormat::Compact =>
                    family.profile_caps().animation_supported(draft.color.anim),
                Family::Proxy => draft.color.anim == ANIM_STEADY,
            };
            format_ok && anim_ok
        }
        ProfileLighting::Mood { kind, params } => {
            let mut effective = draft.clone();
            effective.lighting_format = saved.lighting_format;
            effective.supports_native_mood(family, *kind, params)
        }
    }
}

fn dirty(draft: &Profile, saved: &Profile) -> bool {
    let mut effective = draft.clone();
    effective.lighting_format = saved.lighting_format;
    if matches!(
        effective.lighting,
        ProfileLighting::Legacy | ProfileLighting::Preserve
    ) {
        effective.lighting = saved.lighting.clone();
        effective.color = saved.color;
    }
    &effective != saved
}

fn save_payload(draft: &Profile, saved: &Profile, family: Family) -> Profile {
    let mut p = draft.clone().sanitized();
    let caps = family.profile_caps();
    if !caps.boost {
        p.boost_temp_f = saved.boost_temp_f;
        p.boost_time_s = saved.boost_time_s;
    }
    if caps.vapor_intensity && p.intensity != saved.intensity {
        p.intensity = caps.quantize_intensity(p.intensity);
    }
    p.lighting_format = saved.lighting_format;
    if matches!(
        p.lighting,
        ProfileLighting::Legacy | ProfileLighting::Preserve
    ) {
        p.lighting = ProfileLighting::Preserve;
        p.color = saved.color;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::DeviceInfo;

    fn connected() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture-only".into());
        s.device = Some(DeviceInfo {
            serial: "test-only".into(),
            ..DeviceInfo::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.profiles[0].lighting_format = ProfileLightingFormat::CborMood;
        s
    }

    #[test]
    fn offline_and_incomplete_identity_never_produce_ops() {
        let mut s = Snapshot::default();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        assert!(vm.draft(0).is_some());
        assert!(matches!(
            vm.request_save(&s, 0),
            Err(Denied::ConnectionUnverified)
        ));
        s.connection.status = ConnStatus::Connected;
        vm.sync(&s);
        assert!(matches!(
            vm.request_select(&s, 0),
            Err(Denied::ConnectionUnverified)
        ));
    }

    #[test]
    fn select_is_independent_and_unrelated_fields_preserve_lighting() {
        let s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        assert!(matches!(vm.request_save(&s, 0), Err(Denied::Unchanged)));
        vm.edit_fields(0, |p| {
            p.name = "Custom".into();
            p.slot = 3;
            p.lighting = ProfileLighting::Color;
        })
        .unwrap();
        assert!(matches!(
            vm.request_select(&s, 0),
            Ok(Op::SelectSlot { slot: 0 })
        ));
        let (_, op) = vm.request_save(&s, 0).unwrap();
        let Op::SaveProfile { profile } = op else {
            panic!("expected save")
        };
        assert_eq!(profile.slot, 0);
        assert_eq!(profile.lighting, ProfileLighting::Preserve);
        assert_eq!(profile.color, s.profiles[0].color);
    }

    #[test]
    fn hex_and_authoritative_format_gates() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        assert_eq!(
            vm.set_lighting(1, ProfileLighting::Color),
            Err(Denied::InvalidLighting)
        );
        vm.set_lighting(0, ProfileLighting::Color).unwrap();
        vm.set_hex(0, "#fG".into()).unwrap();
        assert_eq!(vm.save_availability(&s, 0), Err(Denied::InvalidColorInput));
        vm.set_hex(0, "#abcDEF".into()).unwrap();
        assert_eq!(vm.draft(0).unwrap().color.r, 0xab);
        assert_eq!(vm.save_availability(&s, 0), Ok(()));
        s.profiles[0].lighting_format = ProfileLightingFormat::Opaque;
        vm.sync(&s);
        assert_eq!(vm.save_availability(&s, 0), Err(Denied::DraftConflict));
    }

    #[test]
    fn save_receipt_rebases_matching_raw_draft_only() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Draft".into()).unwrap();
        let (token, _) = vm.request_save(&s, 0).unwrap();
        assert_eq!(vm.saving_slot(), Some(0));
        assert_eq!(
            vm.set_lighting(0, ProfileLighting::Preserve),
            Err(Denied::SavePending)
        );
        s.profiles[0].name = "Canonical".into();
        vm.sync(&s);
        assert_eq!(vm.draft(0).unwrap().name, "Draft");
        assert_eq!(
            vm.complete_save(token, Ok(s.profiles[0].clone()), &s),
            Receipt::Confirmed
        );
        assert_eq!(vm.draft(0).unwrap().name, "Canonical");
        assert_eq!(
            vm.complete_save(token, Ok(s.profiles[0].clone()), &s),
            Receipt::Ignored
        );
        vm.edit_fields(0, |p| p.name = "Second".into()).unwrap();
        let (second, _) = vm.request_save(&s, 0).unwrap();
        vm.edit_fields(0, |p| p.name = "Newer".into()).unwrap();
        s.profiles[0].name = "Confirmed second".into();
        assert_eq!(
            vm.complete_save(second, Ok(s.profiles[0].clone()), &s),
            Receipt::ConfirmedNewerDraftRetained
        );
        assert_eq!(vm.draft(0).unwrap().name, "Newer");
        assert!(vm.is_dirty(0));
    }

    #[test]
    fn failed_uncertain_and_reconnect_ack_are_never_confirmation() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Draft".into()).unwrap();
        let (token, _) = vm.request_save(&s, 0).unwrap();
        assert_eq!(
            vm.complete_save(token, Err("failed".into()), &s),
            Receipt::Failure("failed".into())
        );
        assert_eq!(vm.draft(0).unwrap().name, "Draft");
        let (token, _) = vm.request_save(&s, 0).unwrap();
        let mut other = s.profiles[0].clone();
        other.name = "Different".into();
        assert_eq!(vm.complete_save(token, Ok(other), &s), Receipt::Unconfirmed);
        assert_eq!(vm.draft(0).unwrap().name, "Draft");
        let (token, _) = vm.request_save(&s, 0).unwrap();
        s.live.temp_display_epoch = Some(2);
        assert_eq!(
            vm.complete_save(token, Ok(s.profiles[0].clone()), &s),
            Receipt::ConnectionChanged
        );
        assert_eq!(vm.draft(0).unwrap(), &s.profiles[0]);
    }

    #[test]
    fn session_and_missing_slot_and_stale_base_are_gated() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Draft".into()).unwrap();
        s.session.active = true;
        assert!(matches!(vm.request_save(&s, 0), Err(Denied::SessionLocked)));
        assert!(matches!(
            vm.request_select(&s, 0),
            Err(Denied::SessionLocked)
        ));
        s.session.active = false;
        s.profiles[0].name = "Externally changed".into();
        assert!(matches!(
            vm.request_save(&s, 0),
            Err(Denied::SlotUnavailable)
        ));
        s.profiles.remove(0);
        vm.sync(&s);
        assert!(matches!(
            vm.request_select(&s, 0),
            Err(Denied::SlotUnavailable)
        ));
    }
    #[test]
    fn first_readback_on_same_connection_is_hydration_not_conflict() {
        let mut s = connected();
        let saved = s.profiles.remove(0);
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        assert!(vm.saved(0).is_none());
        assert_eq!(vm.edit_fields(0, |p| p.name = "Not saved yet".into()), Err(Denied::SlotUnavailable));
        s.profiles.push(saved.clone());
        vm.sync(&s);
        assert_eq!(vm.draft(0), Some(&saved));
        assert!(!vm.is_conflicted(0));
        vm.edit_fields(0, |p| p.name = "Now editable".into()).unwrap();
        assert!(vm.save_availability(&s, 0).is_ok());
        // A later missing/reappearing baseline with a dirty draft must
        // preserve the conflict and must not be mistaken for first hydration.
        s.profiles.retain(|p| p.slot != 0);
        vm.sync(&s);
        assert!(vm.is_conflicted(0));
        s.profiles.push(saved);
        vm.sync(&s);
        assert!(vm.is_conflicted(0));
        assert_eq!(vm.draft(0).unwrap().name, "Now editable");
        assert!(matches!(vm.request_save(&s, 0), Err(Denied::DraftConflict)));
    }

    #[test]
    fn live_save_carries_exact_saved_baseline_and_demo_stays_unconditional() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Physical draft".into()).unwrap();
        let (token, op) = vm.request_live_save(&s, 0).unwrap();
        let Op::SaveProfileIfCurrent { profile, expected } = op else { panic!("conditional live save") };
        assert_eq!(expected, s.profiles[0]);
        assert_eq!(profile.name, "Physical draft");
        assert_eq!(profile.temp_f, expected.temp_f);
        assert!(vm.pending_save_matches(token, &s));
        s.device.as_mut().unwrap().is_demo = true;
        s.connection.device_id = None;
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Demo draft".into()).unwrap();
        assert!(matches!(vm.request_live_save(&s, 0), Err(Denied::ConnectionUnverified)));
        assert!(matches!(vm.request_save(&s, 0), Ok((_, Op::SaveProfile { .. }))));
    }

    #[test]
    fn pending_save_denies_changed_baseline_before_dispatch() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Local draft".into()).unwrap();
        let (token, _) = vm.request_save(&s, 0).unwrap();
        assert!(vm.pending_save_matches(token, &s));
        s.profiles[1].temp_f += 5.0;
        assert!(vm.pending_save_matches(token, &s), "unrelated slot change is not a baseline change");
        let mut reconnect = s.clone();
        reconnect.live.temp_display_epoch = Some(2);
        assert!(!vm.pending_save_matches(token, &reconnect));
        let mut locked = s.clone();
        locked.session.active = true;
        assert!(!vm.pending_save_matches(token, &locked));
        s.profiles[0].temp_f += 5.0;
        assert!(!vm.pending_save_matches(token, &s));
        assert_eq!(vm.complete_save(token, Err("changed before dispatch".into()), &s),
            Receipt::Failure("changed before dispatch".into()));
        assert_eq!(vm.draft(0).unwrap().name, "Local draft");
        assert!(vm.is_conflicted(0));
        assert!(matches!(vm.request_save(&s, 0), Err(Denied::DraftConflict)));
        assert!(!vm.pending_save_matches(token, &s));
    }

    #[test]
    fn external_flash_change_retains_draft_without_allowing_stale_heat_overwrite() {
        let mut s = connected();
        s.active_slot = Some(1);
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Local draft".into()).unwrap();
        let old_temp = vm.draft(0).unwrap().temp_f;
        // A different observer updates the stored temperature/duration.
        s.profiles[0].temp_f = old_temp + 5.0;
        s.profiles[0].duration_s = 60.0;
        vm.sync(&s);
        assert!(vm.is_conflicted(0));
        assert_eq!(vm.draft(0).unwrap().temp_f, old_temp);
        assert_eq!(vm.saved(0), Some(&s.profiles[0]));
        assert!(matches!(vm.request_save(&s, 0), Err(Denied::DraftConflict)));
        // The separate idle register-selection operation still selects saved
        // flash, not this local draft. No draft values are sent.
        assert!(matches!(vm.request_select(&s, 0), Ok(Op::SelectSlot { slot: 0 })));
        vm.revert(0).unwrap();
        assert!(!vm.is_conflicted(0));
        assert_eq!(vm.draft(0), Some(&s.profiles[0]));
        vm.edit_fields(0, |p| p.name = "Reviewed new baseline".into()).unwrap();
        let (_, Op::SaveProfile { profile }) = vm.request_save(&s, 0).unwrap() else { panic!("save") };
        assert_eq!(profile.temp_f, s.profiles[0].temp_f);
        assert_eq!(profile.duration_s, s.profiles[0].duration_s);
    }

    #[test]
    fn rejected_save_after_changed_readback_requires_review_before_retry() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "Local draft".into()).unwrap();
        let (token, _) = vm.request_save(&s, 0).unwrap();
        s.profiles[0].temp_f += 5.0;
        vm.sync(&s);
        assert_eq!(vm.complete_save(token, Err("partial failure".into()), &s),
            Receipt::Failure("partial failure".into()));
        assert_eq!(vm.draft(0).unwrap().name, "Local draft");
        assert!(matches!(vm.request_save(&s, 0), Err(Denied::DraftConflict)));
        vm.revert(0).unwrap();
        assert_eq!(vm.draft(0), Some(&s.profiles[0]));
    }

    #[test]
    fn native_mood_capability_and_reset_are_exact() {
        use dewpoint_core::lantern::{LanternKind, LedParams};
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        let native = ProfileLighting::Mood {
            kind: LanternKind::Breathing,
            params: LedParams::default(),
        };
        vm.set_lighting(0, native.clone()).unwrap();
        vm.edit_fields(0, |p| p.name = "Temporary".into()).unwrap();
        vm.reset_fields(0).unwrap();
        assert_eq!(vm.draft(0).unwrap().lighting, native);
        assert!(vm.is_dirty(0));
        vm.revert(0).unwrap();
        assert!(!vm.is_dirty(0));
        s.profiles[0].lighting_format = ProfileLightingFormat::Compact;
        vm.sync(&s);
        assert_eq!(vm.set_lighting(0, native), Err(Denied::InvalidLighting));
    }

    #[test]
    fn old_token_cannot_consume_later_save_and_duplicate_slot_is_denied() {
        let mut s = connected();
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "First".into()).unwrap();
        let (old, _) = vm.request_save(&s, 0).unwrap();
        vm.complete_save(old, Err("failed".into()), &s);
        let (new, _) = vm.request_save(&s, 0).unwrap();
        assert_ne!(old, new);
        assert_eq!(
            vm.complete_save(old, Ok(s.profiles[0].clone()), &s),
            Receipt::Ignored
        );
        assert_eq!(vm.saving_slot(), Some(0));
        vm.complete_save(new, Err("failed again".into()), &s);
        s.profiles.push(s.profiles[0].clone());
        vm.sync(&s);
        assert!(matches!(
            vm.request_save(&s, 0),
            Err(Denied::SlotUnavailable)
        ));
    }
    #[test]
    fn inert_preview_drafts_never_bleed_into_actual_connection() {
        let offline = Snapshot::default();
        let mut vm = ProfileViewModel::default();
        vm.sync(&offline);
        vm.focus_draft(&offline, 1).unwrap();
        vm.edit_preview_fields(&offline, 1, |p| p.name = "Local-only".into())
            .unwrap();
        vm.set_preview_color(&offline, 1, Rgb::steady(1, 2, 3))
            .unwrap();
        assert!(vm.preview_active());
        assert_eq!(vm.focused_slot(), Some(1));
        assert_eq!(vm.draft(1).unwrap().name, "Local-only");
        assert!(matches!(
            vm.request_save(&offline, 1),
            Err(Denied::ConnectionUnverified)
        ));
        assert!(matches!(
            vm.request_select(&offline, 1),
            Err(Denied::ConnectionUnverified)
        ));
        let mut interim = offline.clone();
        interim.connection.status = ConnStatus::Connecting;
        vm.sync(&interim);
        assert!(!vm.preview_active());
        assert_eq!(vm.draft(1).unwrap(), &interim.profiles[1]);
        let actual = connected();
        vm.sync(&actual);
        assert_eq!(vm.draft(1).unwrap(), &actual.profiles[1]);
        assert_eq!(
            vm.set_preview_color(&actual, 1, Rgb::steady(1, 2, 3)),
            Err(Denied::ConnectionUnverified)
        );
        assert!(matches!(
            vm.request_save(&actual, 1),
            Err(Denied::Unchanged)
        ));
    }
    #[test]
    fn virtual_identity_uses_demo_serial_and_epoch_without_transport_id() {
        let offline = Snapshot::default();
        let mut vm = ProfileViewModel::default();
        vm.sync(&offline);
        vm.edit_preview_fields(&offline, 0, |p| p.name = "Local".into())
            .unwrap();
        assert!(matches!(
            vm.request_save(&offline, 0),
            Err(Denied::ConnectionUnverified)
        ));
        let mut demo = connected();
        demo.connection.device_id = None;
        // A physical device without a transport identity is still denied.
        vm.sync(&demo);
        assert!(matches!(
            vm.request_select(&demo, 0),
            Err(Denied::ConnectionUnverified)
        ));
        demo.device.as_mut().unwrap().is_demo = true;
        demo.live.temp_display_epoch = None;
        vm.sync(&demo);
        assert!(matches!(
            vm.request_select(&demo, 0),
            Err(Denied::ConnectionUnverified)
        ));
        demo.live.temp_display_epoch = Some(0);
        vm.sync(&demo);
        assert!(matches!(
            vm.request_select(&demo, 0),
            Err(Denied::ConnectionUnverified)
        ));
        demo.live.temp_display_epoch = Some(5);
        vm.sync(&demo);
        assert_eq!(vm.draft(0).unwrap(), &demo.profiles[0]);
        assert!(matches!(vm.request_save(&demo, 0), Err(Denied::Unchanged)));
        vm.edit_fields(0, |p| p.name = "Virtual draft".into())
            .unwrap();
        let (token, _) = vm.request_save(&demo, 0).unwrap();
        demo.live.temp_display_epoch = Some(6);
        assert_eq!(
            vm.complete_save(token, Ok(demo.profiles[0].clone()), &demo),
            Receipt::ConnectionChanged
        );
        assert_eq!(vm.draft(0).unwrap(), &demo.profiles[0]);
        demo.device.as_mut().unwrap().serial.clear();
        vm.sync(&demo);
        assert!(matches!(
            vm.request_select(&demo, 0),
            Err(Denied::ConnectionUnverified)
        ));
    }
}

#[cfg(test)]
mod family_tests {
    use super::*;
    use dewpoint_core::lantern::{LanternKind, LedParams};
    use dewpoint_core::snapshot::DeviceInfo;

    fn connected_snapshot() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture-only".into());
        s.device = Some(DeviceInfo {
            serial: "test-only".into(),
            ..DeviceInfo::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.profiles[0].lighting_format = ProfileLightingFormat::CborMood;
        s
    }

    fn family_snapshot(family: Family) -> Snapshot {
        let mut s = connected_snapshot();
        s.device = Some(DeviceInfo {
            serial: "test-only".into(),
            family,
            ..DeviceInfo::default()
        });
        s.profiles[0].lighting_format = ProfileLightingFormat::Compact;
        s.profiles[0].color = Rgb { anim: ANIM_STEADY, ..s.profiles[0].color };
        s
    }

    #[test]
    fn editor_caps_follow_connected_or_remembered_family() {
        let mut off = Snapshot::default();
        assert_eq!(editor_family(&off), DeviceFamily::Peak);
        assert_eq!(editor_caps(&off).unwrap().family, Family::Peak);
        off.settings.last_device_family = DeviceFamily::Proxy;
        assert_eq!(editor_caps(&off).unwrap().family, Family::Proxy);
        assert!(!editor_caps(&off).unwrap().boost);
        off.settings.last_device_family = DeviceFamily::Carta;
        assert_eq!(editor_family(&off), DeviceFamily::Carta);
        assert!(editor_caps(&off).is_none());
        // A connected device always wins over the remembered family.
        let mut proxy = family_snapshot(Family::Proxy);
        proxy.settings.last_device_family = DeviceFamily::Carta;
        assert_eq!(editor_caps(&proxy).unwrap().family, Family::Proxy);
    }

    #[test]
    fn proxy_hides_boost_quantizes_intensity_and_allows_raw_animation() {
        let mut s = family_snapshot(Family::Proxy);
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        let boost_before = (s.profiles[0].boost_temp_f, s.profiles[0].boost_time_s);
        vm.edit_fields(0, |p| {
            p.boost_temp_f = 33.0;
            p.boost_time_s = 50.0;
            p.intensity = 0.337;
            p.duration_s = 50.0;
        })
        .unwrap();
        assert_eq!(
            (vm.draft(0).unwrap().boost_temp_f, vm.draft(0).unwrap().boost_time_s),
            boost_before,
            "Proxy drafts never edit hidden boost values"
        );
        assert_eq!(vm.draft(0).unwrap().intensity, 86.0 / 256.0);
        let (_, op) = vm.request_save(&s, 0).unwrap();
        let Op::SaveProfile { profile } = op else { panic!("expected save") };
        assert_eq!((profile.boost_temp_f, profile.boost_time_s), boost_before);
        assert_eq!(profile.intensity, 86.0 / 256.0);

        let mut vm2 = ProfileViewModel::default();
        vm2.sync(&s);
        vm2.set_lighting(0, ProfileLighting::Color).unwrap();
        vm2.set_color(0, Rgb::steady(10, 20, 30)).unwrap();
        vm2.set_animation(0, 7).unwrap();
        assert_eq!(vm2.draft(0).unwrap().color.anim, 7);
        vm2.set_color(0, Rgb::steady(40, 50, 60)).unwrap();
        assert_eq!(vm2.draft(0).unwrap().color.anim, 7, "colour change keeps Proxy animation");
        vm2.set_hex(0, "#".into()).unwrap();
        assert_eq!(vm2.save_availability(&s, 0), Err(Denied::InvalidColorInput));
        vm2.set_hex(0, "#A1B2C3".into()).unwrap();
        assert_eq!(vm2.draft(0).unwrap().color, Rgb { r: 0xA1, g: 0xB2, b: 0xC3, anim: 7 });
        assert_eq!(vm2.save_availability(&s, 0), Ok(()));
        assert_eq!(vm2.set_animation(0, 3), Err(Denied::InvalidLighting));
        assert_eq!(
            vm2.set_lighting(0, ProfileLighting::Mood { kind: LanternKind::Breathing, params: LedParams::default() }),
            Err(Denied::InvalidLighting),
            "Proxy has no CBOR mood flash format"
        );
        s.profiles[0].lighting_format = ProfileLightingFormat::CborMood;
        vm2.sync(&s);
        assert_eq!(vm2.set_lighting(0, ProfileLighting::Color), Err(Denied::InvalidLighting));
    }

    #[test]
    fn observed_peak_xl_slot_can_select_and_preserve_intensity_on_unrelated_edit() {
        let mut s = family_snapshot(Family::Peak);
        s.active_slot = Some(1);
        // Exact hardware-observed Peak f32 XL value on both units.
        s.profiles[0].intensity = f64::from(f32::from_le_bytes(1.5f32.to_le_bytes()));
        s.device.as_mut().unwrap().chamber = ChamberType::Unknown;
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        assert!(!xl_authoring_available(&s));
        assert!(matches!(vm.request_select(&s, 0), Ok(Op::SelectSlot { slot: 0 })));
        vm.edit_fields(0, |p| p.name = "Name only".into()).unwrap();
        let draft = vm.draft(0).unwrap();
        assert_eq!(draft.intensity, 1.5);
        assert_eq!(draft.temp_f, s.profiles[0].temp_f);
        assert_eq!(draft.duration_s, s.profiles[0].duration_s);
        let (_, Op::SaveProfileIfCurrent { profile, expected }) = vm.request_live_save(&s, 0).unwrap() else { panic!("live XL save") };
        assert_eq!(expected, s.profiles[0]);
        assert_eq!(profile.intensity, 1.5);
        assert_eq!(profile.temp_f, expected.temp_f);
        assert_eq!(profile.duration_s, expected.duration_s);
    }

    #[test]
    fn new_peak_xl_preset_requires_verified_chamber_and_does_not_extend_proxy_range() {
        let mut peak = family_snapshot(Family::Peak);
        peak.device.as_mut().unwrap().chamber = ChamberType::Unknown;
        let mut vm = ProfileViewModel::default();
        vm.sync(&peak);
        assert_eq!(vm.edit_fields(0, |p| p.intensity = 1.5), Err(Denied::InvalidProfile));
        peak.device.as_mut().unwrap().chamber = ChamberType::Xl;
        vm.sync(&peak);
        assert!(xl_authoring_available(&peak));
        assert_eq!(vm.edit_fields(0, |p| p.intensity = 1.25), Err(Denied::InvalidProfile));
        vm.edit_fields(0, |p| p.intensity = 1.5).unwrap();
        assert!(vm.save_availability(&peak, 0).is_ok());
        let mut changed_chamber = peak.clone();
        changed_chamber.device.as_mut().unwrap().chamber = ChamberType::ThreeD;
        vm.sync(&changed_chamber);
        assert_eq!(vm.save_availability(&changed_chamber, 0), Err(Denied::InvalidProfile));
        assert_eq!(vm.draft(0).unwrap().intensity, 1.5);
        let mut stale = peak.clone();
        stale.live.stale = true;
        vm.sync(&stale);
        assert!(!xl_authoring_available(&stale));
        assert_eq!(vm.save_availability(&stale, 0), Err(Denied::InvalidProfile));
        let mut proxy = family_snapshot(Family::Proxy);
        proxy.device.as_mut().unwrap().chamber = ChamberType::Xl;
        vm.sync(&proxy);
        assert!(!xl_authoring_available(&proxy));
        assert_eq!(vm.edit_fields(0, |p| p.intensity = 1.5), Err(Denied::InvalidProfile));
        assert_eq!(vm.edit_fields(0, |p| p.intensity = 1.001), Err(Denied::InvalidProfile));
        assert_eq!(vm.draft(0).unwrap().intensity, proxy.profiles[0].intensity);
    }

    #[test]
    fn peak_keeps_boost_and_has_no_raw_animation() {
        let mut peak = family_snapshot(Family::Peak);
        peak.profiles[0].lighting_format = ProfileLightingFormat::CborMood;
        let mut vm = ProfileViewModel::default();
        vm.sync(&peak);
        vm.edit_fields(0, |p| {
            p.boost_temp_f = 22.0;
            p.boost_time_s = 30.0;
            p.intensity = 0.337;
        })
        .unwrap();
        assert_eq!(vm.draft(0).unwrap().boost_temp_f, 22.0);
        assert_eq!(vm.draft(0).unwrap().boost_time_s, 30.0);
        assert_eq!(vm.draft(0).unwrap().intensity, 0.337);
        assert_eq!(vm.set_animation(0, 5), Err(Denied::InvalidLighting));
    }
}
