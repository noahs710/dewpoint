from pathlib import Path
p=Path(__file__).parent/'engine.rs'
s=p.read_text(encoding='utf-8')
s=s.replace('if matching.next().is_some() || serde_json::to_vec(&current).ok()!=serde_json::to_vec(expected).ok(){','let current_bytes=serde_json::to_vec(&current).map_err(|_|curve_scope_error("invalid current curve serialization"))?;\n    let expected_bytes=serde_json::to_vec(expected).map_err(|_|curve_scope_error("invalid expected curve serialization"))?;\n    if matching.next().is_some() || current_bytes!=expected_bytes{')
s=s.replace('if expected.len()!=1 || serde_json::to_vec(expected[0]).ok()!=serde_json::to_vec(curve).ok(){','if expected.len()!=1 || serde_json::to_vec(expected[0]).map_err(|_|curve_scope_error("invalid displayed curve serialization"))?!=serde_json::to_vec(curve).map_err(|_|curve_scope_error("invalid selected curve serialization"))?{')
s=s.replace('        let chamber=dev.read_chamber_type().await?;\n        let battery=dev.read_f("battery").await?;\n        let temp=dev.read_f("user_temp").await?;', '''        for leaf in ["name","temp","time","colr","btmp","btim","intn"] {
            // The legacy handler treats some reads as optional; scoped
            // admission instead requires a complete restorable scratch slot.
            let _=dev.read_leaf_raw(CURVE_SLOT,leaf).await?;
        }
        let chamber=dev.read_chamber_type().await?;
        let battery=dev.read_f("battery").await?;
        let temp=dev.read_f("user_temp").await?;''',1)
# Ensure tests are pure synthetic fields and never dispatch a run.
s+='''
#[cfg(test)]
mod curve_scope_tests {
    use super::*;
    const NOW:u64=20_000;
    fn fixture()->(Snapshot,StoreData,Curve){
        let mut s=Snapshot::default();
        s.connection.status=ConnStatus::Connected;s.connection.device_id=Some("scope-fixture-id".into());
        s.device=Some(DeviceInfo{serial:"scope-fixture-serial".into(),family:Family::Peak,chamber:ChamberType::Xl,..Default::default()});
        s.active_slot=Some(0);s.live.temp_display_epoch=Some(1);s.live.updated_ms=NOW;s.live.state=OpState::Idle;
        s.live.temp_f=74.0;s.live.heater_raw_f=80.0;s.live.battery_pct=82.0;
        s.profiles=(0..4).map(Profile::default_slot).collect();
        let data=StoreData::default();let curve=data.all_curves()[0].clone();
        s.curves=data.all_curves();(s,data,curve)
    }
    fn scope(s:&Snapshot,curve:&Curve)->CurveRunScope {
        CurveRunScope{owner:std::sync::Weak::new(),device:PhysicalDeviceScope::from_snapshot(s).unwrap(),curve:curve.clone(),
        active:s.profiles[0].clone(),scratch:s.profiles[3].clone(),observed_live_updated_ms:s.live.updated_ms,
        curve_driver_live:s.settings.curve_driver_live,emergency_cutoff:s.settings.emergency_cutoff,emergency_cutoff_f:s.settings.emergency_cutoff_f}
    }
    fn obs(s:&Snapshot)->ControlObservation<'_>{ControlObservation{active_slot:s.active_slot,profiles:&s.profiles,live:&s.live,settings:&s.settings,
        chamber:s.device.as_ref().unwrap().chamber,recording:s.session.started_at.as_deref().map(|s|(s,None,false)),pending_start:false,
        curve:s.curve_run.is_some(),scanning:s.scan.scanning}}
    #[test]fn matching_scope_and_canonical_data_admit_without_dispatch(){
        let (s,data,curve)=fixture();let scope=scope(&s,&curve);
        assert!(scope.device.matches_snapshot(&s));assert!(canonical_curve(&data,&curve).is_ok());
        assert!(check_curve_scope(&scope,&Op::RunCurve{id:curve.id.clone()},obs(&s),NOW).is_ok());
        assert!(check_curve_scope(&scope,&Op::PowerOff,obs(&s),NOW).is_err());
        assert!(check_curve_scope(&scope,&Op::RunCurve{id:"bad".into()},obs(&s),NOW).is_err());
    }
    #[test]fn stale_curve_or_vault_denied(){
        let (_,mut data,curve)=fixture();let mut changed=curve.clone();changed.description.push_str(" stale");
        assert!(canonical_curve(&data,&changed).is_err());
        data.curves.push(curve.clone());assert!(canonical_curve(&data,&curve).is_err());data.curves.clear();
        data.curve_vault=Some(VaultBackup{curve_id:curve.id.clone(),slot:3,original_slot:0,leaves:vec![],created_at:"fixture".into()});
        assert!(canonical_curve(&data,&curve).is_err());
    }
    #[test]fn busy_telemetry_profile_and_settings_denied(){
        let (s,_,curve)=fixture();let scope=scope(&s,&curve);let op=Op::RunCurve{id:curve.id.clone()};
        for change in 0..12 {let mut other=s.clone();match change{
            0=>other.live.heating=true,1=>other.live.stale=true,2=>other.active_slot=Some(1),3=>other.profiles[3].name.push('x'),
            4=>other.profiles[0].name.push('x'),5=>other.scan.scanning=true,6=>other.session.started_at=Some("active".into()),
            7=>other.settings.curve_driver_live=!s.settings.curve_driver_live,8=>other.settings.emergency_cutoff_f=500.0,
            9=>other.live.battery_pct=0.0,10=>other.live.temp_f=600.0,_=>other.live.state=OpState::Unknown};
            assert!(check_curve_scope(&scope,&op,obs(&other),NOW).is_err(),"change {change}");}
        let mut pending=obs(&s);pending.pending_start=true;assert!(check_curve_scope(&scope,&op,pending,NOW).is_err());
        let mut active=obs(&s);active.curve=true;assert!(check_curve_scope(&scope,&op,active,NOW).is_err());
        assert!(check_curve_scope(&scope,&op,obs(&s),NOW+4001).is_err());
    }
    #[test]fn stale_identity_and_nonphysical_devices_denied(){
        let (s,_,curve)=fixture();let scope=scope(&s,&curve);
        let mut other=s.clone();other.live.temp_display_epoch=Some(2);assert!(!scope.device.matches_snapshot(&other));
        other=s.clone();other.device.as_mut().unwrap().serial.push('x');assert!(!scope.device.matches_snapshot(&other));
        other=s.clone();other.device.as_mut().unwrap().is_demo=true;assert!(PhysicalDeviceScope::from_snapshot(&other).is_none());
        other=s.clone();other.connection.status=ConnStatus::Disconnected;assert!(PhysicalDeviceScope::from_snapshot(&other).is_none());
        assert!(PhysicalDeviceScope::from_parts(&s.connection,s.device.as_ref(),true,s.live.temp_display_epoch).is_none());
    }
}
'''
p.write_bytes(s.encode())
