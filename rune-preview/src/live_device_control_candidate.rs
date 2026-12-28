//! Pure admission candidate for explicit Rune Puffco controls. Neither this
//! module nor its tests dispatch, open Store, access Bluetooth or infer a
//! connection from a preview. A live owner must additionally pass the same
//! captured identity to a serialized core-side admission check before Op runs.
use dewpoint_core::{
    engine::Op,
    fields::{Family, OpState},
    snapshot::{ConnStatus, Snapshot},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Preview,
    SimulatorOnly,
    /// Must be constructed by the explicit --live caller-owned State path.
    ExplicitLive,
    /// A caller-owned backend without explicit UI live authorization.
    StoreNotAuthorized,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceIdentity {
    Simulator {
        serial: String,
        family: Family,
        epoch: u64,
    },
    Physical {
        transport_id: String,
        serial: String,
        family: Family,
        epoch: u64,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    WrongOwner,
    Closed,
    Pending,
    Disconnected,
    Carta,
    WrongDeviceKind,
    MissingIdentity,
    Stale,
    Busy,
    IdentityChanged,
    UnsupportedOperation,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlKey {
    identity: DeviceIdentity,
}
impl ControlKey {
    pub fn physical(&self) -> bool {
        matches!(self.identity, DeviceIdentity::Physical { .. })
    }
}

/// Single explicit action's current read-only admission context, not a lease
/// authorizing future actions. Identity must be recaptured/rechecked per click.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub owner: Owner,
    pub closed: bool,
    pub pending: usize,
    pub snapshot: &'a Snapshot,
}
fn observed_identity(s: &Snapshot) -> Result<DeviceIdentity, Denied> {
    if s.carta.is_some() {
        return Err(Denied::Carta);
    }
    if s.connection.status != ConnStatus::Connected {
        return Err(Denied::Disconnected);
    }
    let dev = s.device.as_ref().ok_or(Denied::Disconnected)?;
    let epoch = s
        .live
        .temp_display_epoch
        .filter(|e| *e != 0)
        .ok_or(Denied::MissingIdentity)?;
    if dev.serial.trim().is_empty() {
        return Err(Denied::MissingIdentity);
    }
    let serial = dev.serial.clone();
    let family = dev.family;
    if dev.is_demo {
        Ok(DeviceIdentity::Simulator {
            serial,
            family,
            epoch,
        })
    } else {
        let transport_id = s
            .connection
            .device_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .ok_or(Denied::MissingIdentity)?;
        Ok(DeviceIdentity::Physical {
            transport_id,
            serial,
            family,
            epoch,
        })
    }
}

pub fn capture(context: Context<'_>) -> Result<ControlKey, Denied> {
    if !matches!(context.owner, Owner::SimulatorOnly | Owner::ExplicitLive) {
        return Err(Denied::WrongOwner);
    }
    if context.closed {
        return Err(Denied::Closed);
    }
    if context.pending != 0 {
        return Err(Denied::Pending);
    }
    let s = context.snapshot;
    let identity = observed_identity(s)?;
    if !matches!(
        (context.owner, &identity),
        (Owner::SimulatorOnly, DeviceIdentity::Simulator { .. })
            | (Owner::ExplicitLive, DeviceIdentity::Physical { .. })
    ) {
        return Err(Denied::WrongDeviceKind);
    }
    // Conservative first live-control gate: no writes on stale telemetry or
    // an active heat/curve/session; nothing here changes a heater setting.
    if s.live.stale {
        return Err(Denied::Stale);
    }
    if s.scan.scanning
        || s.session.active
        || s.curve_run.is_some()
        || s.live.heating
        || s.live.state.is_heating()
        || s.live.state == OpState::Unknown
    {
        return Err(Denied::Busy);
    }
    Ok(ControlKey { identity })
}

pub fn recheck(expected: &ControlKey, current: Context<'_>) -> Result<(), Denied> {
    let fresh = capture(current)?;
    if &fresh != expected {
        return Err(Denied::IdentityChanged);
    }
    Ok(())
}

pub fn profile_operation(op: &Op) -> bool {
    match op {
        Op::SaveProfileIfCurrent { profile, expected } => profile.slot == expected.slot,
        Op::SelectSlot { .. } => true,
        _ => false,
    }
}
pub fn lighting_operation(op: &Op) -> bool {
    matches!(
        op,
        Op::LanternSelect { .. }
            | Op::LanternStart { .. }
            | Op::LanternStartWith { .. }
            | Op::LanternStop
            | Op::SetLedParams { .. }
            | Op::SetBrightness { .. }
            | Op::SetStealth { .. }
            | Op::SetAutoSessionLed { .. }
            | Op::SetLedSchedule { .. }
            | Op::RunLedShow { .. }
            | Op::StopLedShow
            | Op::SaveLedShow { .. }
            | Op::DeleteLedShow { .. }
    )
}
/// A State handler must first construct its op via its existing validated
/// profile/lantern ViewModel. This whitelist is defense-in-depth, not a raw
/// operation builder. It admits neither connection, scan nor heater commands.
pub fn authorize(expected: &ControlKey, current: Context<'_>, op: &Op) -> Result<(), Denied> {
    recheck(expected, current)?;
    if !(profile_operation(op) || lighting_operation(op)) {
        return Err(Denied::UnsupportedOperation);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::{CartaPreviewInfo, DeviceInfo};
    fn physical() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("transport-fixture".into());
        s.device = Some(DeviceInfo {
            serial: "fixture-serial".into(),
            family: Family::Peak,
            is_demo: false,
            ..Default::default()
        });
        s.live.temp_display_epoch = Some(2);
        s.live.state = OpState::Idle;
        s
    }
    fn ctx(s: &Snapshot, owner: Owner) -> Context<'_> {
        Context {
            owner,
            closed: false,
            pending: 0,
            snapshot: s,
        }
    }
    #[test]
    fn preview_and_unapproved_store_cannot_authorize_even_perfect_fixtures() {
        let s = physical();
        assert_eq!(capture(ctx(&s, Owner::Preview)), Err(Denied::WrongOwner));
        assert_eq!(
            capture(ctx(&s, Owner::StoreNotAuthorized)),
            Err(Denied::WrongOwner)
        );
        assert_eq!(
            capture(ctx(&s, Owner::SimulatorOnly)),
            Err(Denied::WrongDeviceKind)
        );
        let mut demo = s.clone();
        demo.device.as_mut().unwrap().is_demo = true;
        demo.connection.device_id = None;
        assert_eq!(
            capture(ctx(&demo, Owner::ExplicitLive)),
            Err(Denied::WrongDeviceKind)
        );
        assert!(capture(ctx(&demo, Owner::SimulatorOnly)).is_ok());
    }
    #[test]
    fn exact_live_identity_rejects_changed_transport_serial_family_epoch() {
        let s = physical();
        let permit = capture(ctx(&s, Owner::ExplicitLive)).unwrap();
        assert!(permit.physical());
        for changed in [0, 1, 2, 3] {
            let mut now = s.clone();
            match changed {
                0 => now.connection.device_id = Some("other".into()),
                1 => now.device.as_mut().unwrap().serial = "other".into(),
                2 => now.device.as_mut().unwrap().family = Family::Proxy,
                _ => now.live.temp_display_epoch = Some(3),
            }
            assert_eq!(
                authorize(&permit, ctx(&now, Owner::ExplicitLive), &Op::LanternStop),
                Err(Denied::IdentityChanged)
            );
        }
        assert_eq!(
            authorize(&permit, ctx(&s, Owner::ExplicitLive), &Op::LanternStop),
            Ok(())
        );
    }
    #[test]
    fn missing_identity_carta_and_busy_states_fail_closed() {
        let mut s = physical();
        s.connection.device_id = None;
        assert_eq!(
            capture(ctx(&s, Owner::ExplicitLive)),
            Err(Denied::MissingIdentity)
        );
        s = physical();
        s.device.as_mut().unwrap().serial.clear();
        assert_eq!(
            capture(ctx(&s, Owner::ExplicitLive)),
            Err(Denied::MissingIdentity)
        );
        s = physical();
        s.live.temp_display_epoch = Some(0);
        assert_eq!(
            capture(ctx(&s, Owner::ExplicitLive)),
            Err(Denied::MissingIdentity)
        );
        s = physical();
        s.carta = Some(CartaPreviewInfo {
            name: "fixture".into(),
            model_hint: None,
            connected: true,
            stale: false,
            sample: None,
        });
        assert_eq!(capture(ctx(&s, Owner::ExplicitLive)), Err(Denied::Carta));
        s = physical();
        s.live.stale = true;
        assert_eq!(capture(ctx(&s, Owner::ExplicitLive)), Err(Denied::Stale));
        s = physical();
        s.live.heating = true;
        assert_eq!(capture(ctx(&s, Owner::ExplicitLive)), Err(Denied::Busy));
        s = physical();
        s.session.active = true;
        assert_eq!(capture(ctx(&s, Owner::ExplicitLive)), Err(Denied::Busy));
        s = physical();
        s.scan.scanning = true;
        assert_eq!(capture(ctx(&s, Owner::ExplicitLive)), Err(Denied::Busy));
        s = physical();
        assert_eq!(
            capture(Context {
                pending: 1,
                ..ctx(&s, Owner::ExplicitLive)
            }),
            Err(Denied::Pending)
        );
        assert_eq!(
            capture(Context {
                closed: true,
                ..ctx(&s, Owner::ExplicitLive)
            }),
            Err(Denied::Closed)
        );
    }
    #[test]
    fn live_profile_gate_requires_conditional_same_slot_save() {
        let s = physical();
        let key = capture(ctx(&s, Owner::ExplicitLive)).unwrap();
        let expected = s.profiles[0].clone();
        let mut profile = expected.clone();
        profile.name = "Draft".into();
        assert!(authorize(&key, ctx(&s, Owner::ExplicitLive), &Op::SaveProfileIfCurrent {
            profile: profile.clone(), expected: expected.clone()
        }).is_ok());
        assert_eq!(authorize(&key, ctx(&s, Owner::ExplicitLive), &Op::SaveProfile {
            profile: profile.clone()
        }), Err(Denied::UnsupportedOperation));
        let wrong = s.profiles[1].clone();
        assert_eq!(authorize(&key, ctx(&s, Owner::ExplicitLive), &Op::SaveProfileIfCurrent {
            profile, expected: wrong
        }), Err(Denied::UnsupportedOperation));
    }

    #[test]
    fn operation_allowlist_cannot_start_or_change_heater_or_connect() {
        let s = physical();
        let key = capture(ctx(&s, Owner::ExplicitLive)).unwrap();
        for op in [
            Op::Start { slot: None },
            Op::Boost,
            Op::AddTemp { delta_f: 1.0 },
            Op::QuickTemp { temp_f: 450.0 },
            Op::Scan,
            Op::ConnectSimulator {
                family: Family::Peak,
            },
            Op::Disconnect,
        ] {
            assert_eq!(
                authorize(&key, ctx(&s, Owner::ExplicitLive), &op),
                Err(Denied::UnsupportedOperation)
            );
        }
        assert!(
            authorize(
                &key,
                ctx(&s, Owner::ExplicitLive),
                &Op::SelectSlot { slot: 0 }
            )
            .is_ok()
        );
    }
}
