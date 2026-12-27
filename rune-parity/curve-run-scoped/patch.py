from pathlib import Path
p=Path(__file__).parent
s=(p/'base-engine.rs').read_bytes().decode().replace('\r\n','\n')
needle='enum ScopedAdmission {'
addition='''/// Single-use, owner-bound permission for one canonical stored curve.
/// Construct at display/confirmation time, not after the user confirms.
pub struct CurveRunScope {
    owner: std::sync::Weak<StdMutex<Store>>,
    device: PhysicalDeviceScope,
    curve: Curve,
    active: Profile,
    scratch: Profile,
    observed_live_updated_ms: u64,
    curve_driver_live: bool,
    emergency_cutoff: bool,
    emergency_cutoff_f: f64,
}
impl CurveRunScope {
    fn matches_operation(&self, op: &Op) -> bool {
        matches!(op, Op::RunCurve { id } if id == &self.curve.id)
    }
    fn belongs_to(&self, store: &Arc<StdMutex<Store>>) -> bool {
        self.owner.upgrade().is_some_and(|owner| Arc::ptr_eq(&owner, store))
    }
}
fn curve_scope_error(reason:&str)->CoreError {
    CoreError::Invalid(format!("Scoped curve run denied: {reason}. Nothing was applied."))
}
fn canonical_curve(data:&StoreData, expected:&Curve)->Result<(),CoreError>{
    if expected.id.is_empty(){return Err(curve_scope_error("missing curve identity"));}
    expected.validate()?;
    let mut matching=data.all_curves().into_iter().filter(|curve|curve.id==expected.id);
    let current=matching.next().ok_or_else(||curve_scope_error("stored curve missing"))?;
    current.validate()?;
    // Compare complete serialized structures, including float representation,
    // metadata and order; no normalization or id-only re-fetch at admission.
    if matching.next().is_some() || serde_json::to_vec(&current).ok()!=serde_json::to_vec(expected).ok(){
        return Err(curve_scope_error("stored curve changed or ambiguous"));
    }
    if data.curve_vault.is_some(){return Err(curve_scope_error("previous scratch backup still pending"));}
    Ok(())
}
fn check_curve_scope(scope:&CurveRunScope,op:&Op,observed:ControlObservation<'_>,now:u64)->Result<(),CoreError>{
    if !scope.matches_operation(op){return Err(curve_scope_error("operation/curve mismatch"));}
    let live=observed.live;
    if live.stale || !control_fresh(scope.observed_live_updated_ms,now) || !control_fresh(live.updated_ms,now)
        || live.updated_ms<scope.observed_live_updated_ms{return Err(curve_scope_error("stale telemetry"));}
    if observed.scanning || observed.pending_start || observed.curve || observed.recording.is_some()
        || live.heating || !matches!(live.state,OpState::Idle|OpState::TempSelect){return Err(curve_scope_error("device busy or not idle"));}
    if observed.active_slot!=Some(scope.active.slot) || control_profile(observed.profiles,scope.active.slot)?!=&scope.active
        || control_profile(observed.profiles,CURVE_SLOT)?!=&scope.scratch{return Err(curve_scope_error("active or scratch profile changed"));}
    let settings=observed.settings;
    if settings.curve_driver_live!=scope.curve_driver_live || settings.emergency_cutoff!=scope.emergency_cutoff
        || settings.emergency_cutoff_f!=scope.emergency_cutoff_f{return Err(curve_scope_error("curve driver or thermal settings changed"));}
    if !live.battery_pct.is_finite() || !(12.0..=100.0).contains(&live.battery_pct)
        || matches!(observed.chamber,ChamberType::Unknown|ChamberType::None){return Err(curve_scope_error("battery or chamber unavailable"));}
    control_thermal(settings,live.temp_f,live.heater_raw_f,true)?;
    for key in &scope.curve.keyframes {control_target(settings,key.temp_f,SAFE_TEMP_MIN_F)?;}
    Ok(())
}

'''
assert needle in s;s=s.replace(needle,addition+needle,1)
s=s.replace('    History(HistoryScope),\n}', '    History(HistoryScope),\n    Curve(CurveRunScope),\n}',1)
needle='    pub fn snapshot(&self) -> Arc<Snapshot> {'
methods='''    /// Capture the exact displayed curve and device basis before confirmation.
    pub fn curve_run_scope(&self, displayed:&Snapshot,curve:&Curve)->Result<CurveRunScope,CoreError>{
        let device=PhysicalDeviceScope::from_snapshot(displayed).ok_or_else(||curve_scope_error("physical device unavailable"))?;
        if displayed.session.active || displayed.curve_run.is_some(){return Err(curve_scope_error("active session"));}
        let expected=displayed.curves.iter().filter(|c|c.id==curve.id).collect::<Vec<_>>();
        if expected.len()!=1 || serde_json::to_vec(expected[0]).ok()!=serde_json::to_vec(curve).ok(){return Err(curve_scope_error("curve not displayed exactly"));}
        let active=displayed.active_slot.ok_or_else(||curve_scope_error("active slot unavailable"))?;
        let scope=CurveRunScope{owner:Arc::downgrade(&self.store),device,curve:curve.clone(),
            active:control_profile(&displayed.profiles,active)?.clone(),scratch:control_profile(&displayed.profiles,CURVE_SLOT)?.clone(),
            observed_live_updated_ms:displayed.live.updated_ms, curve_driver_live:displayed.settings.curve_driver_live,
            emergency_cutoff:displayed.settings.emergency_cutoff,emergency_cutoff_f:displayed.settings.emergency_cutoff_f};
        let op=Op::RunCurve{id:curve.id.clone()};
        check_curve_scope(&scope,&op,ControlObservation{active_slot:displayed.active_slot,profiles:&displayed.profiles,live:&displayed.live,
            settings:&displayed.settings,chamber:displayed.device.as_ref().map(|d|d.chamber).unwrap_or(ChamberType::Unknown),
            recording:None,pending_start:false,curve:displayed.curve_run.is_some(),scanning:displayed.scan.scanning},now_ms())?;
        let guard=self.store.lock().unwrap_or_else(|p|p.into_inner());
        canonical_curve(&guard.data,curve)?;
        Ok(scope)
    }
    /// Opt-in single-use admission. Legacy API remains unchanged.
    pub async fn call_curve_scoped(&self,scope:CurveRunScope,op:Op)->Result<(),CoreError>{
        if !scope.matches_operation(&op)||!scope.belongs_to(&self.store){return Err(curve_scope_error("wrong operation or owner"));}
        let(tx,rx)=oneshot::channel();
        self.tx.send(Cmd{scope:Some(ScopedAdmission::Curve(scope)),op,reply:Some(tx)})
            .map_err(|_|CoreError::Other("engine is not running".into()))?;
        rx.await.map_err(|_|CoreError::Other("engine dropped the request".into()))?
    }

'''
assert needle in s;s=s.replace(needle,methods+needle,1)
needle='                                Some(ScopedAdmission::History(scope)) => self.handle_history_scoped(scope, cmd.op),'
s=s.replace(needle,needle+'''
                                Some(ScopedAdmission::Curve(scope)) => match self.admit_curve_scope(&scope,&cmd.op).await {
                                    Ok(()) => self.handle_op(cmd.op).await,
                                    Err(e) => Err(e),
                                },''',1)
needle='    /// Serialized Host-only action. The confirmation evidence and mutation share'
methods='''    async fn admit_curve_scope(&self,scope:&CurveRunScope,op:&Op)->Result<(),CoreError>{
        self.check_curve_scope_local(scope,op)?;
        // Read-only preflight; no scratch backup or write until the existing
        // handler. The command loop remains serialized throughout the awaits.
        tokio::time::timeout(Duration::from_millis(1500), self.read_curve_scope_wire(scope)).await
            .map_err(|_|curve_scope_error("device verification timed out"))??;
        self.check_curve_scope_local(scope,op)
    }
    fn check_curve_scope_local(&self,scope:&CurveRunScope,op:&Op)->Result<(),CoreError>{
        if !scope.belongs_to(&self.store){return Err(curve_scope_error("wrong store owner"));}
        self.admit_physical_identity(&scope.device)?;
        check_curve_scope(scope,op,self.control_observation(),now_ms())?;
        let guard=self.store.lock().unwrap_or_else(|p|p.into_inner());
        canonical_curve(&guard.data,&scope.curve)
    }
    async fn read_curve_scope_wire(&self,scope:&CurveRunScope)->Result<(),CoreError>{
        let dev=self.require_dev()?;
        if dev.family!=scope.device.family || dev.identity.serial!=scope.device.serial{return Err(curve_scope_error("transport identity changed"));}
        // Confirm profile/scratch preconditions without modifying either slot.
        self.control_wire_profile(&dev,&scope.active,&Op::Start{slot:Some(scope.active.slot)}).await?;
        if scope.active.slot!=CURVE_SLOT{self.control_wire_profile(&dev,&scope.scratch,&Op::Start{slot:Some(CURVE_SLOT)}).await?;}
        let chamber=dev.read_chamber_type().await?;
        let battery=dev.read_f("battery").await?;
        let temp=dev.read_f("user_temp").await?;
        let heater=if control_cutoff(&self.settings)?.is_some(){dev.read_f("heater_raw").await?}else{0.0};
        if matches!(chamber,ChamberType::Unknown|ChamberType::None)||!battery.is_finite()||!(12.0..=100.0).contains(&battery){return Err(curve_scope_error("battery or chamber unavailable"));}
        control_thermal(&self.settings,temp,heater,true)?;
        if dev.read_f("active_slot").await?!=scope.active.slot as f64 || !matches!(dev.read_state().await?,OpState::Idle|OpState::TempSelect){return Err(curve_scope_error("slot or operating state changed"));}
        Ok(())
    }

'''
assert needle in s;s=s.replace(needle,methods+needle,1)
(p/'engine.rs').write_bytes(s.encode())
