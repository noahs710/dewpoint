from pathlib import Path
p=Path(__file__).parent/'engine.rs';s=p.read_text(encoding='utf-8')
s=s.replace('    observed_live_updated_ms: u64,\n    curve_driver_live: bool,','    observed_live_updated_ms: u64,\n    captured_ms: u64,\n    curve_driver_live: bool,',1)
s=s.replace('fn check_curve_scope(scope:&CurveRunScope,op:&Op,observed:ControlObservation<\'_>,now:u64)->Result<(),CoreError>{','const CURVE_REVIEW_MAX_MS:u64=30_000;\nfn check_curve_scope(scope:&CurveRunScope,op:&Op,observed:ControlObservation<\'_>,now:u64)->Result<(),CoreError>{',1)
s=s.replace('if live.stale || !control_fresh(scope.observed_live_updated_ms,now) || !control_fresh(live.updated_ms,now)\n        || live.updated_ms<scope.observed_live_updated_ms', 'if live.stale || !control_fresh(scope.observed_live_updated_ms,scope.captured_ms)\n        || !now.checked_sub(scope.captured_ms).is_some_and(|age|age<=CURVE_REVIEW_MAX_MS)\n        || !control_fresh(live.updated_ms,now) || live.updated_ms<scope.observed_live_updated_ms',1)
s=s.replace('observed_live_updated_ms:displayed.live.updated_ms, curve_driver_live:displayed.settings.curve_driver_live,','observed_live_updated_ms:displayed.live.updated_ms,captured_ms:now_ms(),curve_driver_live:displayed.settings.curve_driver_live,',1)
s=s.replace('scratch:s.profiles[3].clone(),observed_live_updated_ms:s.live.updated_ms,\n        curve_driver_live','scratch:s.profiles[3].clone(),observed_live_updated_ms:s.live.updated_ms,captured_ms:NOW,\n        curve_driver_live',1)
needle='    #[test]fn malformed_backup_leaves_denied_and_opaque_bytes_preserved(){'
addition='''    #[test]fn fresh_current_telemetry_allows_human_review_but_review_still_expires(){
        let (s,_,curve)=fixture();let scope=scope(&s,&curve);let op=Op::RunCurve{id:curve.id.clone()};
        let mut current=s.clone();current.live.updated_ms=NOW+14_800;
        assert!(check_curve_scope(&scope,&op,obs(&current),NOW+15_000).is_ok());
        current.live.updated_ms=NOW+30_100;
        assert!(check_curve_scope(&scope,&op,obs(&current),NOW+30_100).is_err());
        let mut invalid=scope;invalid.captured_ms=NOW+5_000;
        assert!(check_curve_scope(&invalid,&op,obs(&current),NOW+15_000).is_err());
    }
'''
assert needle in s;s=s.replace(needle,addition+needle,1)
start=s.index('        let mut opaque=cbor.clone();');end=s.index('        // Arbitrary non-lamp',start)
s=s[:start]+'''        let mut opaque=cbor.clone();let name_pos=opaque.windows(5).position(|x|x==b"solid").unwrap();
        opaque[name_pos..name_pos+5].copy_from_slice(b"other");
        // A recognized but unfamiliar complete CBOR lamp may still round-trip raw.
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&opaque).is_ok());
'''+s[end:]
p.write_bytes(s.encode())
