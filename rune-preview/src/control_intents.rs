//! Pure Control Deck click admission. This module constructs scoped intents only;
//! it cannot dispatch, acquire an Engine, connect a device, or touch a Store.
//! Physical routing remains blocked until the future serialized Host handler
//! owns a matching device scope AND revalidates the operation-specific guard.
use dewpoint_core::{
    engine::Op,
    fields::{
        ChamberType, EMERGENCY_TEMP_F, Family, OpState, SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F,
        UI_DURATION_MAX_S, UI_DURATION_MIN_S, UI_TEMP_MAX_F, UI_TEMP_MIN_F,
    },
    profile::{Profile, SLOT_COUNT},
    snapshot::{ConnStatus, HeaterRawStatus, Snapshot},
};

// Mirrors the existing core TELEMETRY_STALE_MS for click admission (engine.rs).
// The caller supplies current wall time; the display interpolation never controls heat.
pub const MAX_TELEMETRY_AGE_MS: u64 = 4_000;
pub const TARGET_MIN_F: f64 = UI_TEMP_MIN_F;
pub const TARGET_MAX_F: f64 = if UI_TEMP_MAX_F < SAFE_TEMP_MAX_F {
    UI_TEMP_MAX_F
} else {
    SAFE_TEMP_MAX_F
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlMode {
    #[default]
    Preview,
    SimulatorOnly,
    CallerOwnedStore,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    Preview,
    CartaReadOnly,
    NotConnected,
    ModeDeviceMismatch,
    UnverifiedDevice,
    ChangedDevice,
    StaleTelemetry,
    Busy,
    NotIdle,
    NotHeating,
    CurveActive,
    UnverifiedSession,
    ChangedSession,
    ChangedSessionControls,
    MissingSlot,
    ChangedSlot,
    InvalidProfile,
    ChangedProfile,
    BatteryUnknown,
    BatteryLow,
    ChamberUnavailable,
    ChamberTooHot,
    HeaterUnavailable,
    InvalidThermalLimit,
    TemperatureOutsideBounds,
    DurationOutsideBounds,
    Unchanged,
}
impl Denied {
    pub fn reason(&self) -> String {
        match self {
            Self::BatteryLow => return format!("Start requires at least {}% battery. Charge the device.", dewpoint_core::fields::START_MIN_BATTERY_PCT),
            Self::BatteryUnknown => "Waiting for a valid battery reading.",
            Self::ChamberUnavailable => "Check the chamber connection.",
            Self::ChamberTooHot => "Wait for a safe chamber and heater reading.",
            Self::HeaterUnavailable => "Waiting for verified heater temperature telemetry.",
            Self::InvalidThermalLimit => "Check the emergency temperature limit.",
            Self::TemperatureOutsideBounds => "Temperature is outside the allowed range.",
            Self::DurationOutsideBounds => "Duration is outside the allowed range.",
            Self::NotIdle => "Wait for the device to return to idle.",
            Self::NotHeating => "No active heating session.",
            Self::CurveActive => "A curve is running.",
            Self::Busy => "Waiting for the current device operation.",
            Self::StaleTelemetry => "Waiting for fresh device readings.",
            Self::MissingSlot => "Waiting for a unique profile slot.",
            Self::InvalidProfile => "Check profile values in Flash Profiles.",
            Self::ChangedSlot | Self::ChangedProfile => "The profile changed. Check the active slot.",
            Self::UnverifiedSession | Self::ChangedSession | Self::ChangedSessionControls => "Check the current session before retrying.",
            Self::Unchanged => "Already selected.",
            Self::Preview | Self::CartaReadOnly | Self::ModeDeviceMismatch => "Device controls are unavailable in this mode.",
            Self::ChangedDevice | Self::NotConnected | Self::UnverifiedDevice => "Check the device connection.",
        }.into()
    }
    pub fn device_issue(&self) -> bool {
        matches!(
            self,
            Self::NotConnected
                | Self::UnverifiedDevice
                | Self::ChangedDevice
                | Self::StaleTelemetry
                | Self::NotIdle
                | Self::NotHeating
                | Self::UnverifiedSession
                | Self::ChangedSession
                | Self::ChangedSessionControls
                | Self::MissingSlot
                | Self::ChangedSlot
                | Self::InvalidProfile
                | Self::ChangedProfile
                | Self::BatteryUnknown
                | Self::BatteryLow
                | Self::ChamberUnavailable
                | Self::ChamberTooHot
                | Self::HeaterUnavailable
                | Self::InvalidThermalLimit
                | Self::TemperatureOutsideBounds
        )
    }
}
/// The exact observed identity for a future actor-owned check. The current
/// physical scope candidate uses the same four key fields (id/serial/family/epoch).
/// `connection_epoch` binds a rendered click/draft to the same connection;
/// it is never a temperature reading or an indication of heater safety.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedDeviceScope {
    pub connection_id: Option<String>,
    pub serial: String,
    pub family: Family,
    pub connection_epoch: u64,
    pub is_demo: bool,
}
impl ObservedDeviceScope {
    pub fn capture(mode: ControlMode, s: &Snapshot) -> Result<Self, Denied> {
        if mode == ControlMode::Preview {
            return Err(Denied::Preview);
        }
        if s.carta.is_some() {
            return Err(Denied::CartaReadOnly);
        }
        if s.connection.status != ConnStatus::Connected {
            return Err(Denied::NotConnected);
        }
        let d = s.device.as_ref().ok_or(Denied::UnverifiedDevice)?;
        if (mode == ControlMode::SimulatorOnly) != d.is_demo {
            return Err(Denied::ModeDeviceMismatch);
        }
        let connection_id = s
            .connection
            .device_id
            .clone()
            .filter(|id| !id.trim().is_empty());
        if d.serial.trim().is_empty()
            || (mode == ControlMode::CallerOwnedStore && connection_id.is_none())
        {
            return Err(Denied::UnverifiedDevice);
        }
        let epoch = s
            .live
            .temp_display_epoch
            .filter(|e| *e != 0)
            .ok_or(Denied::UnverifiedDevice)?;
        Ok(Self {
            connection_id,
            serial: d.serial.clone(),
            family: d.family,
            connection_epoch: epoch,
            is_demo: d.is_demo,
        })
    }
    pub fn matches(&self, mode: ControlMode, s: &Snapshot) -> bool {
        Self::capture(mode, s).is_ok_and(|id| id == *self)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Minus,
    Plus,
}
impl Step {
    fn value(self, size: f64) -> f64 {
        match self {
            Self::Minus => -size,
            Self::Plus => size,
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub enum ControlAction {
    SelectSlot(u8),
    Start,
    /// Start the active profile with a temporary session length (15-120 s).
    StartTimed(u32),
    Stop,
    Boost,
    AdjustTemp(Step),
    AdjustTime(Step),
    ApplyTarget(SetpointDraft),
}
/// The UI may describe these guards; future Host must verify against its own
/// authoritative actor state and actual fresh safety values immediately before
/// the op. A successful UI plan is explicitly NOT dispatch authorization.
#[derive(Debug, Clone, PartialEq)]
pub enum HandlerGuard {
    /// Stop is always allowed for the same verified target, including stale
    /// telemetry, pending start or curve teardown. Core Op::Stop clears pending
    /// start and signals the curve stop/restore path; don't substitute PowerOff.
    EmergencyStop,
    Idle {
        expected_active_slot: Option<u8>,
        expected_profile: Profile,
    },
    ProfileHeating {
        expected_active_slot: u8,
        expected_profile: Profile,
        expected_session_started_at: String,
        /// Observed controls must not silently act on a new target/duration.
        expected_target_f: f64,
        expected_total_s: f64,
    },
}
#[derive(Debug, Clone)]
pub struct ScopedControlIntent {
    // Test evidence for the inner admission result. Production RenderControl
    // owns a separate PhysicalDeviceScope and rechecks it before actor dispatch.
    #[cfg(test)]
    pub device: ObservedDeviceScope,
    // Non-stop intents carry authoritative actor-side state/slot guards.
    pub guard: HandlerGuard,
    pub op: Op,
}
/// The old dashboard changed a local draft with +/- and preset chips, then used
/// QuickTemp only on Apply. Use the actual core-safe intersection (400..590 F)
/// rather than showing 644 F and allowing the core to silently clamp it to 590.
#[derive(Debug, Clone, PartialEq)]
pub struct SetpointDraft {
    device: ObservedDeviceScope,
    slot: u8,
    base: Profile,
    chamber: ChamberType,
    value_f: f64,
}
impl SetpointDraft {
    pub fn value_f(&self) -> f64 {
        self.value_f
    }
    pub fn is_dirty(&self) -> bool {
        self.value_f != self.base.temp_f
    }
    pub fn is_valid(&self) -> bool {
        self.value_f.is_finite() && (TARGET_MIN_F..=TARGET_MAX_F).contains(&self.value_f)
    }
    /// A draft belongs to one connection, observed active slot and exact
    /// profile baseline. A different slot must never inherit unsaved edits.
    pub fn matches_snapshot(&self, mode: ControlMode, s: &Snapshot) -> bool {
        self.device.matches(mode, s)
            && s.active_slot == Some(self.slot)
            && s.device.as_ref().is_some_and(|device| {
                (self.base.intensity != dewpoint_core::fields::PEAK_XL_INTENSITY || self.chamber == device.chamber)
                    && profile_for(&s.profiles, self.slot, device.family, device.chamber).is_ok_and(|p| p == &self.base)
            })
    }
    /// Exact user entry. Reject rather than silently changing a typed request.
    pub fn set(&mut self, value_f: f64) -> Result<(), Denied> {
        if !value_f.is_finite() || !(TARGET_MIN_F..=TARGET_MAX_F).contains(&value_f) {
            return Err(Denied::TemperatureOutsideBounds);
        }
        self.value_f = value_f;
        Ok(())
    }
    /// The +/-5 button is local-only; reaching a visible bound is deliberate.
    pub fn step(&mut self, direction: Step) -> Result<(), Denied> {
        if !self.is_valid() {
            return Err(Denied::TemperatureOutsideBounds);
        }
        self.set((self.value_f + direction.value(5.0)).clamp(TARGET_MIN_F, TARGET_MAX_F))
    }
    pub fn reset(&mut self) {
        self.value_f = self.base.temp_f;
    }
}
#[derive(Debug, Clone)]
pub struct ControlIntents {
    mode: ControlMode,
    device: ObservedDeviceScope,
    rendered_active_slot: Option<u8>,
    rendered_profiles: Vec<Profile>,
    rendered_chamber: ChamberType,
    rendered_session_start: Option<String>,
    rendered_heating: bool,
    rendered_target_f: f64,
    rendered_total_s: f64,
}
fn unique_profile_for(profiles: &[Profile], slot: u8) -> Result<&Profile, Denied> {
    if slot as usize >= SLOT_COUNT {
        return Err(Denied::MissingSlot);
    }
    let mut matches = profiles.iter().filter(|p| p.slot == slot);
    let p = matches.next().ok_or(Denied::MissingSlot)?;
    if matches.next().is_some() {
        return Err(Denied::MissingSlot);
    }
    Ok(p)
}
fn profile_for(profiles: &[Profile], slot: u8, family: Family, chamber: ChamberType) -> Result<&Profile, Denied> {
    let p = unique_profile_for(profiles, slot)?;
    p.validate_activation(family, chamber).map_err(|_| Denied::InvalidProfile)?;
    Ok(p)
}
fn fresh(s: &Snapshot, now_ms: u64) -> Result<(), Denied> {
    if s.live.stale
        || s.live.updated_ms == 0
        || now_ms < s.live.updated_ms
        || now_ms - s.live.updated_ms > MAX_TELEMETRY_AGE_MS
    {
        return Err(Denied::StaleTelemetry);
    }
    Ok(())
}
fn idle(s: &Snapshot) -> Result<(), Denied> {
    if s.curve_run.is_some() || s.session.curve_run {
        return Err(Denied::CurveActive);
    }
    if s.live.heating
        || s.session.active
        || s.live.state.is_heating()
        || !matches!(s.live.state, OpState::Idle | OpState::TempSelect)
    {
        return Err(Denied::NotIdle);
    }
    Ok(())
}
fn valid_target(s: &Snapshot, value: f64, min: f64) -> Result<(), Denied> {
    if !value.is_finite() || !(min..=SAFE_TEMP_MAX_F).contains(&value) {
        return Err(Denied::TemperatureOutsideBounds);
    }
    if s.settings.emergency_cutoff {
        if !s.settings.emergency_cutoff_f.is_finite() {
            return Err(Denied::InvalidThermalLimit);
        }
        let cutoff = if s.settings.emergency_cutoff_f > 400.0 {
            s.settings.emergency_cutoff_f
        } else {
            EMERGENCY_TEMP_F
        };
        if value >= cutoff {
            return Err(Denied::TemperatureOutsideBounds);
        }
    }
    Ok(())
}
/// The secondary sensor is optional only for a specifically observed Proxy
/// reserved unavailable sample. Never treat a cache, unobserved value or read
/// failure as valid, and never substitute another temperature for it.
pub(crate) fn secondary_thermal_guard(s: &Snapshot, limit: f64) -> Result<(), Denied> {
    match (s.live.heater_raw_status, s.live.heater_raw_f) {
        (HeaterRawStatus::Measured, Some(value)) if value.is_finite() => {
            if value >= limit { Err(Denied::ChamberTooHot) } else { Ok(()) }
        }
        (HeaterRawStatus::Unavailable, None) if s.device.as_ref().is_some_and(|d| d.family == Family::Proxy) => Ok(()),
        _ => Err(Denied::HeaterUnavailable),
    }
}
fn start_guard(s: &Snapshot, p: &Profile) -> Result<(), Denied> {
    valid_target(s, p.temp_f, SAFE_TEMP_MIN_F)?;
    let batt = s.live.battery_pct;
    if !batt.is_finite() || batt <= 0.0 || batt > 100.0 {
        return Err(Denied::BatteryUnknown);
    }
    if batt < dewpoint_core::fields::START_MIN_BATTERY_PCT {
        return Err(Denied::BatteryLow);
    }
    let chamber = s.device.as_ref().ok_or(Denied::UnverifiedDevice)?.chamber;
    if matches!(chamber, ChamberType::Unknown | ChamberType::None) {
        return Err(Denied::ChamberUnavailable);
    }
    if !s.live.temp_f.is_finite() || s.live.temp_f >= 580.0 {
        return Err(Denied::ChamberTooHot);
    }
    if s.settings.emergency_cutoff {
        let cutoff = if s.settings.emergency_cutoff_f > 400.0 {
            s.settings.emergency_cutoff_f
        } else {
            EMERGENCY_TEMP_F
        };
        if s.live.temp_f >= cutoff { return Err(Denied::ChamberTooHot); }
        secondary_thermal_guard(s, cutoff)?;
    }
    Ok(())
}
fn adjusted_time(s: &Snapshot, delta: f64) -> Result<(), Denied> {
    let total = s.live.total_s;
    let elapsed = s.live.elapsed_s;
    if !total.is_finite()
        || !elapsed.is_finite()
        || elapsed < 0.0
        || elapsed > total
        || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&total)
    {
        return Err(Denied::DurationOutsideBounds);
    }
    let next = total + delta;
    if !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&next) || next <= elapsed {
        return Err(Denied::DurationOutsideBounds);
    }
    Ok(())
}
impl ControlIntents {
    /// Build only from the actually rendered snapshot, not from user/demo defaults.
    /// Freshness is intentionally not required so the same scope can retain Stop.
    pub fn capture(mode: ControlMode, s: &Snapshot) -> Result<Self, Denied> {
        Ok(Self {
            mode,
            device: ObservedDeviceScope::capture(mode, s)?,
            rendered_active_slot: s.active_slot,
            rendered_profiles: s.profiles.clone(),
            rendered_chamber: s.device.as_ref().map(|d| d.chamber).ok_or(Denied::UnverifiedDevice)?,
            rendered_session_start: s.session.started_at.clone(),
            rendered_heating: s.live.heating,
            rendered_target_f: s.live.target_f,
            rendered_total_s: s.live.total_s,
        })
    }
    fn context(&self, mode: ControlMode, s: &Snapshot) -> Result<(), Denied> {
        if mode != self.mode {
            return Err(Denied::ModeDeviceMismatch);
        }
        let actual = ObservedDeviceScope::capture(mode, s)?;
        if actual != self.device {
            return Err(Denied::ChangedDevice);
        }
        Ok(())
    }
    fn slot(&self, s: &Snapshot) -> Result<u8, Denied> {
        let slot = s.active_slot.ok_or(Denied::MissingSlot)?;
        if slot as usize >= SLOT_COUNT {
            return Err(Denied::MissingSlot);
        }
        if self.rendered_active_slot != Some(slot) {
            return Err(Denied::ChangedSlot);
        }
        Ok(slot)
    }
    fn same_profile<'a>(&self, s: &'a Snapshot, slot: u8) -> Result<&'a Profile, Denied> {
        let device = s.device.as_ref().ok_or(Denied::UnverifiedDevice)?;
        let p = profile_for(&s.profiles, slot, device.family, device.chamber)?;
        if p.intensity == dewpoint_core::fields::PEAK_XL_INTENSITY && self.rendered_chamber != device.chamber {
            return Err(Denied::ChangedProfile);
        }
        if profile_for(&self.rendered_profiles, slot, self.device.family, self.rendered_chamber)? != p {
            return Err(Denied::ChangedProfile);
        }
        Ok(p)
    }
    fn same_selectable_profile<'a>(&self, s: &'a Snapshot, slot: u8) -> Result<&'a Profile, Denied> {
        let p = unique_profile_for(&s.profiles, slot)?;
        let rendered = unique_profile_for(&self.rendered_profiles, slot)?;
        p.validate_selection(self.device.family).map_err(|_| Denied::InvalidProfile)?;
        rendered.validate_selection(self.device.family).map_err(|_| Denied::InvalidProfile)?;
        if rendered != p { return Err(Denied::ChangedProfile); }
        Ok(p)
    }
    pub fn setpoint_draft(
        &self,
        mode: ControlMode,
        s: &Snapshot,
        now_ms: u64,
        pending_nonstop: bool,
    ) -> Result<SetpointDraft, Denied> {
        self.context(mode, s)?;
        fresh(s, now_ms)?;
        if pending_nonstop {
            return Err(Denied::Busy);
        }
        idle(s)?;
        let slot = self.slot(s)?;
        let p = self.same_profile(s, slot)?.clone();
        Ok(SetpointDraft {
            device: self.device.clone(),
            slot,
            value_f: p.temp_f,
            chamber: s.device.as_ref().ok_or(Denied::UnverifiedDevice)?.chamber,
            base: p,
        })
    }
    /// Called solely from a fresh explicit click. The caller must pass the current
    /// snapshot, current owned mode and a pending non-emergency action gate.
    pub fn request(
        &self,
        mode: ControlMode,
        s: &Snapshot,
        now_ms: u64,
        pending_nonstop: bool,
        action: ControlAction,
    ) -> Result<ScopedControlIntent, Denied> {
        self.context(mode, s)?;
        let make = |guard, op| ScopedControlIntent {
            #[cfg(test)]
            device: self.device.clone(),
            guard,
            op,
        };
        if action == ControlAction::Stop {
            return Ok(make(HandlerGuard::EmergencyStop, Op::Stop));
        }
        if pending_nonstop {
            return Err(Denied::Busy);
        }
        fresh(s, now_ms)?;
        match action {
            ControlAction::SelectSlot(slot) => {
                idle(s)?;
                // An unknown current slot does not justify a fallback, but an
                // explicit click on a unique known target slot can select it.
                if s.active_slot != self.rendered_active_slot {
                    return Err(Denied::ChangedSlot);
                }
                if s.active_slot.is_some_and(|v| v as usize >= SLOT_COUNT) {
                    return Err(Denied::MissingSlot);
                }
                let p = self.same_selectable_profile(s, slot)?.clone();
                if Some(slot) == s.active_slot {
                    return Err(Denied::Unchanged);
                }
                Ok(make(
                    HandlerGuard::Idle {
                        expected_active_slot: s.active_slot,
                        expected_profile: p,
                    },
                    Op::SelectSlot { slot },
                ))
            }
            ControlAction::Start => {
                idle(s)?;
                let active = self.slot(s)?;
                let p = self.same_profile(s, active)?.clone();
                start_guard(s, &p)?;
                Ok(make(
                    HandlerGuard::Idle {
                        expected_active_slot: Some(active),
                        expected_profile: p,
                    },
                    Op::Start { slot: Some(active) },
                ))
            }
            ControlAction::StartTimed(duration_s) => {
                idle(s)?;
                let active = self.slot(s)?;
                let p = self.same_profile(s, active)?.clone();
                let target = f64::from(duration_s);
                if !target.is_finite() || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&target) {
                    return Err(Denied::DurationOutsideBounds);
                }
                let delta = target - p.duration_s;
                if !delta.is_finite() || delta.abs() > 120.0 {
                    return Err(Denied::DurationOutsideBounds);
                }
                start_guard(s, &p)?;
                Ok(make(
                    HandlerGuard::Idle {
                        expected_active_slot: Some(active),
                        expected_profile: p,
                    },
                    Op::StartTimed { slot: Some(active), duration_s: target },
                ))
            }
            ControlAction::ApplyTarget(d) => {
                idle(s)?;
                let active = self.slot(s)?;
                let p = self.same_profile(s, active)?.clone();
                if d.device != self.device {
                    return Err(Denied::ChangedDevice);
                }
                if d.slot != active {
                    return Err(Denied::ChangedSlot);
                }
                if d.base != p || (p.intensity == dewpoint_core::fields::PEAK_XL_INTENSITY
                    && s.device.as_ref().is_none_or(|device| device.chamber != d.chamber)) {
                    return Err(Denied::ChangedProfile);
                }
                if !d.is_valid() {
                    return Err(Denied::TemperatureOutsideBounds);
                }
                valid_target(s, d.value_f, TARGET_MIN_F)?;
                if !d.is_dirty() {
                    return Err(Denied::Unchanged);
                }
                Ok(make(
                    HandlerGuard::Idle {
                        expected_active_slot: Some(active),
                        expected_profile: p,
                    },
                    Op::QuickTemp { temp_f: d.value_f },
                ))
            }
            ControlAction::Boost | ControlAction::AdjustTemp(_) | ControlAction::AdjustTime(_) => {
                if s.curve_run.is_some() || s.session.curve_run {
                    return Err(Denied::CurveActive);
                }
                if !s.live.heating || !s.live.state.is_heating() {
                    return Err(Denied::NotHeating);
                }
                // With recording disabled core exposes no stable session ID. Do
                // not guess which session a queued adjustment would modify. Stop
                // is still available. Future Host may expose a real heat epoch.
                if !s.session.active {
                    return Err(Denied::UnverifiedSession);
                }
                let started = s
                    .session
                    .started_at
                    .as_ref()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or(Denied::UnverifiedSession)?;
                if !self.rendered_heating || self.rendered_session_start.as_ref() != Some(started) {
                    return Err(Denied::ChangedSession);
                }
                // Relative controls should not silently act on a changed total
                // or target between rendering and the explicit click.
                if s.live.target_f != self.rendered_target_f
                    || s.live.total_s != self.rendered_total_s
                {
                    return Err(Denied::ChangedSessionControls);
                }
                let active = self.slot(s)?;
                let p = self.same_profile(s, active)?.clone();
                // `target_f` is derived from core's accepted telemetry (not the
                // faster interpolated display). Host must re-read authoritative
                // command inputs before applying physical deltas.
                valid_target(s, s.live.target_f, SAFE_TEMP_MIN_F)?;
                let op = match action {
                    ControlAction::Boost => {
                        valid_target(s, s.live.target_f + p.boost_temp_f, SAFE_TEMP_MIN_F)?;
                        adjusted_time(s, p.boost_time_s)?;
                        Op::Boost
                    }
                    ControlAction::AdjustTemp(step) => {
                        let d = step.value(10.0);
                        valid_target(s, s.live.target_f + d, SAFE_TEMP_MIN_F)?;
                        Op::AddTemp { delta_f: d }
                    }
                    ControlAction::AdjustTime(step) => {
                        let d = step.value(10.0);
                        adjusted_time(s, d)?;
                        Op::AddTime { delta_s: d }
                    }
                    _ => unreachable!(),
                };
                Ok(make(
                    HandlerGuard::ProfileHeating {
                        expected_active_slot: active,
                        expected_profile: p,
                        expected_session_started_at: started.clone(),
                        expected_target_f: s.live.target_f,
                        expected_total_s: s.live.total_s,
                    },
                    op,
                ))
            }
            ControlAction::Stop => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::{CartaPreviewInfo, DeviceInfo};
    const NOW: u64 = 10_000;
    fn fixture(demo: bool) -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = if demo {
            None
        } else {
            Some("fixture-transport".into())
        };
        s.device = Some(DeviceInfo {
            serial: "fixture-serial".into(),
            family: Family::Peak,
            is_demo: demo,
            chamber: ChamberType::Xl,
            ..Default::default()
        });
        s.live.temp_display_epoch = Some(42);
        s.live.updated_ms = NOW;
        s.live.temp_f = 75.0;
        s.live.heater_raw_f = Some(75.0);
        s.live.heater_raw_status = HeaterRawStatus::Measured;
        s.live.battery_pct = 50.0;
        s.live.state = OpState::Idle;
        s.active_slot = Some(0);
        s
    }
    fn heating(s: &mut Snapshot) {
        s.live.heating = true;
        s.live.state = OpState::Active;
        s.live.target_f = 480.0;
        s.live.elapsed_s = 10.0;
        s.live.total_s = 50.0;
        s.session.active = true;
        s.session.started_at = Some("fixture-session".into());
    }
    fn ask(
        m: &ControlIntents,
        s: &Snapshot,
        a: ControlAction,
    ) -> Result<ScopedControlIntent, Denied> {
        m.request(ControlMode::SimulatorOnly, s, NOW, false, a)
    }
    #[test]
    fn distinct_owned_modes_and_carta_preview_reject() {
        let mut s = fixture(true);
        assert!(matches!(
            ControlIntents::capture(ControlMode::Preview, &s),
            Err(Denied::Preview)
        ));
        assert!(matches!(
            ControlIntents::capture(ControlMode::CallerOwnedStore, &s),
            Err(Denied::ModeDeviceMismatch)
        ));
        assert!(ControlIntents::capture(ControlMode::SimulatorOnly, &s).is_ok());
        s.carta = Some(CartaPreviewInfo {
            name: "CARTA fixture".into(),
            model_hint: None,
            connected: true,
            stale: false,
            sample: None,
        });
        assert!(matches!(
            ControlIntents::capture(ControlMode::SimulatorOnly, &s),
            Err(Denied::CartaReadOnly)
        ));
        let s = fixture(false);
        assert!(ControlIntents::capture(ControlMode::CallerOwnedStore, &s).is_ok());
        assert!(matches!(
            ControlIntents::capture(ControlMode::SimulatorOnly, &s),
            Err(Denied::ModeDeviceMismatch)
        ));
    }
    #[test]
    fn stopped_stale_pending_and_scope_checks() {
        let mut s = fixture(true);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        s.live.stale = true;
        s.live.updated_ms = 0;
        s.active_slot = None;
        let r = m
            .request(
                ControlMode::SimulatorOnly,
                &s,
                NOW,
                true,
                ControlAction::Stop,
            )
            .unwrap();
        assert!(matches!(r.op, Op::Stop));
        assert_eq!(r.guard, HandlerGuard::EmergencyStop);
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::StaleTelemetry)
        ));
        s.live.temp_display_epoch = Some(43);
        assert!(matches!(
            ask(&m, &s, ControlAction::Stop),
            Err(Denied::ChangedDevice)
        ));
    }
    #[test]
    fn start_right_exact_slot_and_battery_chamber_thermal_gates() {
        let mut s = fixture(true);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m, &s, ControlAction::Start).unwrap().op,
            Op::Start { slot: Some(0) }
        ));
        assert!(matches!(
            ask(&m, &s, ControlAction::StartTimed(120)).unwrap().op,
            Op::StartTimed { slot: Some(0), duration_s } if duration_s == 120.0
        ));
        assert!(matches!(ask(&m, &s, ControlAction::StartTimed(14)), Err(Denied::DurationOutsideBounds)));
        assert!(matches!(ask(&m, &s, ControlAction::StartTimed(121)), Err(Denied::DurationOutsideBounds)));
        s.live.battery_pct = 11.0;
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::BatteryLow)
        ));
        assert!(matches!(
            ask(&m, &s, ControlAction::StartTimed(120)),
            Err(Denied::BatteryLow)
        ));
        s.live.battery_pct = 0.0;
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::BatteryUnknown)
        ));
        s.live.battery_pct = 12.0;
        s.live.temp_f = 580.0;
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::ChamberTooHot)
        ));
        s.live.temp_f = 75.0;
        s.device.as_mut().unwrap().chamber = ChamberType::None;
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::ChamberUnavailable)
        ));
    }

    #[test]
    fn proxy_exact_unavailable_secondary_is_optional_but_real_failures_never_fake_readiness() {
        let mut s = fixture(true);
        s.device.as_mut().unwrap().family = Family::Proxy;
        s.live.heater_raw_f = None;
        s.live.heater_raw_status = HeaterRawStatus::Unavailable;
        s.settings.emergency_cutoff = true;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(ask(&m, &s, ControlAction::Start).is_ok());
        s.live.heater_raw_status = HeaterRawStatus::ReadFailed;
        assert!(matches!(ask(&m, &s, ControlAction::Start), Err(Denied::HeaterUnavailable)));
        s.live.heater_raw_status = HeaterRawStatus::Measured;
        s.live.heater_raw_f = Some(700.0);
        assert!(matches!(ask(&m, &s, ControlAction::Start), Err(Denied::ChamberTooHot)));
        s.live.heater_raw_f = None;
        s.live.heater_raw_status = HeaterRawStatus::Unavailable;
        s.live.battery_pct = 11.0;
        assert!(matches!(ask(&m, &s, ControlAction::Start), Err(Denied::BatteryLow)));
        s.live.battery_pct = 80.0;
        s.live.temp_f = 580.0;
        assert!(matches!(ask(&m, &s, ControlAction::Start), Err(Denied::ChamberTooHot)));
        s.live.temp_f = 75.0;
        s.device.as_mut().unwrap().family = Family::Peak;
        let peak = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(ask(&peak, &s, ControlAction::Start), Err(Denied::HeaterUnavailable)));
        assert!(ask(&peak, &s, ControlAction::Stop).is_ok());
    }

    #[test]
    fn peak_existing_xl_selects_but_heating_intent_requires_same_verified_xl_chamber() {
        let mut s = fixture(true);
        s.profiles[1].intensity = 1.5;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(ask(&m, &s, ControlAction::SelectSlot(1)).unwrap().op, Op::SelectSlot{slot:1}));
        s.active_slot = Some(1);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(ask(&m, &s, ControlAction::Start).is_ok());
        s.device.as_mut().unwrap().chamber = ChamberType::Unknown;
        assert!(ask(&m, &s, ControlAction::Start).is_err());
        assert!(ask(&m, &s, ControlAction::Stop).is_ok());
    }

    #[test]
    fn proxy_zero_hidden_boost_does_not_disable_first_slot_selection_or_admit_start() {
        let mut s = fixture(true);
        s.device.as_mut().unwrap().family = Family::Proxy;
        s.active_slot = Some(1);
        s.profiles[0].boost_temp_f = 0.0;
        s.profiles[0].boost_time_s = 0.0;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(ask(&m, &s, ControlAction::SelectSlot(0)).unwrap().op, Op::SelectSlot { slot: 0 }));
        s.profiles[0].duration_s += 5.0;
        assert!(matches!(ask(&m, &s, ControlAction::SelectSlot(0)), Err(Denied::ChangedProfile)));
        s.active_slot = Some(0);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(ask(&m, &s, ControlAction::Start), Err(Denied::InvalidProfile)));
        s.active_slot = Some(1);
        s.device.as_mut().unwrap().family = Family::Peak;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(ask(&m, &s, ControlAction::SelectSlot(0)), Err(Denied::InvalidProfile)));
    }
    #[test]
    fn scope_retained_physical_click_not_unscoped() {
        let mut s = fixture(false);
        let m = ControlIntents::capture(ControlMode::CallerOwnedStore, &s).unwrap();
        let i = m
            .request(
                ControlMode::CallerOwnedStore,
                &s,
                NOW,
                false,
                ControlAction::SelectSlot(1),
            )
            .unwrap();
        assert_eq!(i.device.connection_id.as_deref(), Some("fixture-transport"));
        assert_eq!(i.device.connection_epoch, 42);
        assert!(!i.device.is_demo);
        assert!(matches!(i.op, Op::SelectSlot { slot: 1 }));
        assert!(matches!(
            i.guard,
            HandlerGuard::Idle {
                expected_active_slot: Some(0),
                expected_profile: Profile { slot: 1, .. }
            }
        ));
        s.connection.device_id = Some("replacement".into());
        assert!(matches!(
            m.request(
                ControlMode::CallerOwnedStore,
                &s,
                NOW,
                false,
                ControlAction::Stop
            ),
            Err(Denied::ChangedDevice)
        ));
    }
    #[test]
    fn draft_is_local_and_rejects_old_slot_or_profile() {
        let mut s = fixture(true);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        let mut d = m
            .setpoint_draft(ControlMode::SimulatorOnly, &s, NOW, false)
            .unwrap();
        d.step(Step::Plus).unwrap();
        assert_eq!(d.value_f(), 485.0);
        assert!(d.matches_snapshot(ControlMode::SimulatorOnly, &s));
        let mut switched = s.clone();
        switched.active_slot = Some(1);
        assert!(!d.matches_snapshot(ControlMode::SimulatorOnly, &switched));
        switched.active_slot = None;
        assert!(!d.matches_snapshot(ControlMode::SimulatorOnly, &switched));
        assert_eq!(s.profiles[0].temp_f, 480.0);
        assert_eq!(d.set(644.0), Err(Denied::TemperatureOutsideBounds));
        assert!(
            matches!(ask(&m,&s,ControlAction::ApplyTarget(d.clone())).unwrap().op,Op::QuickTemp{temp_f} if temp_f==485.0)
        );
        s.profiles[0].name = "New data".into();
        assert!(!d.matches_snapshot(ControlMode::SimulatorOnly, &s));
        assert!(matches!(
            ask(&m, &s, ControlAction::ApplyTarget(d)),
            Err(Denied::ChangedProfile)
        ));
    }
    #[test]
    fn no_default_profile_or_active_slot_fallback() {
        let mut s = fixture(true);
        s.active_slot = None;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::MissingSlot)
        ));
        s.active_slot = Some(0);
        s.profiles.retain(|p| p.slot != 0);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::MissingSlot)
        ));
    }
    #[test]
    fn heat_adjustments_require_same_verified_session_and_safe_bounds() {
        let mut s = fixture(true);
        heating(&mut s);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m, &s, ControlAction::Boost).unwrap().op,
            Op::Boost
        ));
        assert!(
            matches!(ask(&m,&s,ControlAction::AdjustTemp(Step::Minus)).unwrap().op,Op::AddTemp{delta_f} if delta_f == -10.0)
        );
        assert!(
            matches!(ask(&m,&s,ControlAction::AdjustTime(Step::Plus)).unwrap().op,Op::AddTime{delta_s} if delta_s==10.0)
        );
        s.live.target_f = 585.0;
        assert!(matches!(
            ask(&m, &s, ControlAction::AdjustTemp(Step::Plus)),
            Err(Denied::ChangedSessionControls)
        ));
        let m2 = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m2, &s, ControlAction::AdjustTemp(Step::Plus)),
            Err(Denied::TemperatureOutsideBounds)
        ));
        s.live.target_f = 480.0;
        s.live.total_s = 115.0;
        let m2 = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m2, &s, ControlAction::AdjustTime(Step::Plus)),
            Err(Denied::DurationOutsideBounds)
        ));
        s.live.total_s = 50.0;
        s.session.started_at = Some("new-session".into());
        assert!(matches!(
            ask(&m, &s, ControlAction::Boost),
            Err(Denied::ChangedSession)
        ));
        s.session.active = false;
        assert!(matches!(
            ask(&m, &s, ControlAction::Boost),
            Err(Denied::UnverifiedSession)
        ));
        assert!(matches!(
            ask(&m, &s, ControlAction::Stop).unwrap().op,
            Op::Stop
        ));
    }
    #[test]
    fn unknown_current_slot_can_only_select_explicit_known_slot_and_cutoff_applies() {
        let mut s = fixture(true);
        s.active_slot = None;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        let i = ask(&m, &s, ControlAction::SelectSlot(1)).unwrap();
        assert!(matches!(i.op, Op::SelectSlot { slot: 1 }));
        assert!(matches!(
            i.guard,
            HandlerGuard::Idle {
                expected_active_slot: None,
                ..
            }
        ));
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::MissingSlot)
        ));
        s.active_slot = Some(0);
        s.settings.emergency_cutoff = true;
        s.settings.emergency_cutoff_f = 470.0;
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::TemperatureOutsideBounds)
        ));
    }
    #[test]
    fn stale_wall_clock_and_pending_gate() {
        let mut s = fixture(true);
        let m = ControlIntents::capture(ControlMode::SimulatorOnly, &s).unwrap();
        assert!(matches!(
            m.request(
                ControlMode::SimulatorOnly,
                &s,
                NOW,
                true,
                ControlAction::Start
            ),
            Err(Denied::Busy)
        ));
        s.live.updated_ms = NOW + 1;
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::StaleTelemetry)
        ));
        s.live.updated_ms = NOW - MAX_TELEMETRY_AGE_MS - 1;
        assert!(matches!(
            ask(&m, &s, ControlAction::Start),
            Err(Denied::StaleTelemetry)
        ));
        assert!(matches!(
            ask(&m, &s, ControlAction::Stop).unwrap().op,
            Op::Stop
        ));
    }
}
