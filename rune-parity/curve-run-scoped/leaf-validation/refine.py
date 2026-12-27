from pathlib import Path
p=Path(__file__).parent

def load(name):return (p/f'base-{name}.rs').read_text(encoding='utf-8')
def write(name,s):(p/f'{name}.rs').write_bytes(s.encode())
s=load('codec')
needle='/// Parse a CBOR colour map. Returns None when the bytes are not a CBOR map.'
addition='''/// For a recognized lamp wire header, require the entire bounded CBOR map.
/// This does not interpret an unknown mood or change its raw bytes.
pub(crate) fn complete_profile_lamp_if_recognized(b:&[u8])->bool {
    if !has_lamp_header(b) {return true;}
    let mut pos=0;
    matches!(cbor_read(b,&mut pos,0),Some(Cbor::Map(_))) && pos==b.len()
}

'''
assert needle in s;s=s.replace(needle,addition+needle,1);write('codec',s)
s=load('device');needle='    pub async fn write_leaf_f(&self, slot: u8, leaf: &str, v: f64) -> Result<(), CoreError> {'
addition='''    /// Scoped curve backup only: a variable-length name must have a complete
    /// stat/offset read; numeric fields are checked against their exact fixed
    /// wire representation by the caller. Verify the existing short-write
    /// restore path can hold each non-color raw value without writing it.
    pub(crate) async fn read_scoped_backup_leaf(&self,slot:u8,leaf:&str)->Result<Vec<u8>,CoreError>{
        if slot as usize>=SLOT_COUNT||profile_kind(leaf,self.family).is_none(){return Err(CoreError::Invalid("invalid profile leaf".into()));}
        let path=profile_path(slot,leaf);
        let raw=if leaf=="name"{self.client.read_complete(&path,120).await?}else{self.read_leaf_raw(slot,leaf).await?};
        if leaf!="colr"&&write_short_payload(&path,WRITE_FLAG_TRUNCATE,&raw).len()+3>self.limits.max_payload as usize{
            return Err(CoreError::Unsupported("profile backup does not fit existing restore write".into()));
        }
        Ok(raw)
    }

'''
assert needle in s;s=s.replace(needle,addition+needle,1);write('device',s)
s=load('engine')
needle='fn check_curve_scope(scope:&CurveRunScope,op:&Op,observed:ControlObservation'
addition='''/// Validate bytes without re-encoding: only this exact proven scratch image
/// may become the scoped vault. Unknown complete color bytes remain opaque.
fn check_curve_backup_leaf(family:Family,expected:&Profile,leaf:&str,raw:&[u8])->Result<(),CoreError>{
    use crate::profile::ProfileLightingFormat as F;
    let denied=||curve_scope_error("scratch/active profile wire leaf invalid or changed");
    if raw.is_empty(){return Err(denied());}
    match leaf {
        "name"=>{
            let text=std::str::from_utf8(raw).map_err(|_|denied())?.trim_end_matches('\\0');
            if text!=expected.name||text.trim().is_empty(){return Err(denied());}
        }
        "colr"=>{
            if !crate::codec::complete_profile_lamp_if_recognized(raw){return Err(denied());}
            let(format,color)=crate::codec::profile_lighting_format(raw);
            if format!=expected.lighting_format || matches!(format,F::Unknown)
                || color.is_some_and(|value|value!=expected.color){return Err(denied());}
            // Opaque is accepted as complete raw bytes, never normalized or
            // inferred from the tolerant display color. read_complete owns
            // its stat/offset/size checks and write_profile_color_raw restores
            // exact bytes (including valid unrecognized mood objects).
        }
        "temp"|"time"|"btmp"|"btim"|"intn"=>{
            // Actual profile numeric encoders emit one 32-bit scalar; the
            // tolerant decoder may otherwise substitute 0 for malformed boost
            // temperature/intensity. Reject invalid before decode.
            if raw.len()!=4 || (family==Family::Peak&&crate::codec::read_f32(raw).is_none())
                || (family==Family::Proxy&&crate::codec::read_i32(raw).is_none()){return Err(denied());}
            let want=match leaf{"temp"=>expected.temp_f,"time"=>expected.duration_s,"btmp"=>expected.boost_temp_f,
                "btim"=>expected.boost_time_s,_=>expected.intensity};
            let kind=crate::fields::profile_kind(leaf,family).ok_or_else(denied)?;
            let value=crate::codec::decode(kind,family,raw)?.as_f64().ok_or_else(denied)?;
            if !value.is_finite()||value!=want{return Err(denied());}
        }
        _=>return Err(denied()),
    }
    Ok(())
}

'''
assert needle in s;s=s.replace(needle,addition+needle,1)
old='''                                Some(ScopedAdmission::Curve(scope)) => match self.admit_curve_scope(&scope,&cmd.op).await {
                                    Ok(()) => self.handle_op(cmd.op).await,
                                    Err(e) => Err(e),
                                },'''
new='''                                Some(ScopedAdmission::Curve(scope)) => match self.admit_curve_scope(&scope,&cmd.op).await {
                                    Ok(backup) => self.op_run_curve_with_backup(&scope.curve.id,Some(backup)).await,
                                    Err(e) => Err(e),
                                },'''
assert old in s;s=s.replace(old,new,1)
start=s.index('    async fn admit_curve_scope(');end=s.index('    /// Serialized Host-only action.',start)
old=s[start:end]
new='''    async fn admit_curve_scope(&self,scope:&CurveRunScope,op:&Op)->Result<(u8,Vec<(String,Vec<u8>)>),CoreError>{
        self.check_curve_scope_local(scope,op)?;
        // Retain the validated image instead of making the legacy handler
        // reread an unvalidated backup after admission.
        let backup=tokio::time::timeout(Duration::from_millis(1500), self.read_curve_scope_wire(scope)).await
            .map_err(|_|curve_scope_error("device verification timed out"))??;
        self.check_curve_scope_local(scope,op)?;
        Ok((scope.active.slot,backup))
    }
    fn check_curve_scope_local(&self,scope:&CurveRunScope,op:&Op)->Result<(),CoreError>{
        if !scope.belongs_to(&self.store){return Err(curve_scope_error("wrong store owner"));}
        self.admit_physical_identity(&scope.device)?;
        check_curve_scope(scope,op,self.control_observation(),now_ms())?;
        let guard=self.store.lock().unwrap_or_else(|p|p.into_inner());
        canonical_curve(&guard.data,&scope.curve)
    }
    async fn read_curve_backup_profile(&self,dev:&PuffcoDevice,expected:&Profile)->Result<Vec<(String,Vec<u8>)>,CoreError>{
        let mut leaves=Vec::new();
        for leaf in ["name","temp","time","colr","btmp","btim","intn"] {
            let raw=dev.read_scoped_backup_leaf(expected.slot,leaf).await?;
            check_curve_backup_leaf(dev.family,expected,leaf,&raw)?;
            leaves.push((leaf.to_string(),raw));
        }
        Ok(leaves)
    }
    async fn read_curve_scope_wire(&self,scope:&CurveRunScope)->Result<Vec<(String,Vec<u8>)>,CoreError>{
        let dev=self.require_dev()?;
        if dev.family!=scope.device.family || dev.identity.serial!=scope.device.serial{return Err(curve_scope_error("transport identity changed"));}
        // A single pass over each distinct profile minimizes round trips.
        if scope.active.slot!=CURVE_SLOT{self.read_curve_backup_profile(&dev,&scope.active).await?;}
        let scratch=self.read_curve_backup_profile(&dev,&scope.scratch).await?;
        let chamber=dev.read_chamber_type().await?;
        let battery=dev.read_f("battery").await?;
        let temp=dev.read_f("user_temp").await?;
        let heater=if control_cutoff(&self.settings)?.is_some(){dev.read_f("heater_raw").await?}else{0.0};
        if matches!(chamber,ChamberType::Unknown|ChamberType::None)||!battery.is_finite()||!(12.0..=100.0).contains(&battery){return Err(curve_scope_error("battery or chamber unavailable"));}
        control_thermal(&self.settings,temp,heater,true)?;
        if dev.read_f("active_slot").await?!=scope.active.slot as f64 || !matches!(dev.read_state().await?,OpState::Idle|OpState::TempSelect){return Err(curve_scope_error("slot or operating state changed"));}
        Ok(scratch)
    }

'''
s=s[:start]+new+s[end:]
needle='    async fn op_run_curve(&mut self, id: &str) -> Result<(), CoreError> {\n'
replacement='''    async fn op_run_curve(&mut self, id: &str) -> Result<(), CoreError> {
        self.op_run_curve_with_backup(id,None).await
    }
    async fn op_run_curve_with_backup(&mut self,id:&str,scoped_backup:Option<(u8,Vec<(String,Vec<u8>)>)>)->Result<(),CoreError>{
'''
assert needle in s;s=s.replace(needle,replacement,1)
start=s.index('        if !matches!(self.live.state, OpState::Idle | OpState::TempSelect) {',s.index('    async fn op_run_curve_with_backup'))
end=s.index('        let backup = VaultBackup',start)
old=s[start:end]
# Preserve old path byte-for-byte aside from wrapper indentation; scoped path has no recovery or repoll.
new='''        let (original_slot,leaves)=if let Some(backup)=scoped_backup{
            // Serialized scoped admission just captured exact bytes + active
            // slot and denied outstanding vault/unknown/busy state. Do not
            // apply legacy pending-vault recovery or tolerant re-read here.
            backup
        }else{
'''+''.join('    '+line if line.strip() else line for line in old.splitlines(keepends=True))+'''            (original_slot,leaves)
        };
'''
s=s[:start]+new+s[end:]
needle='    #[test]fn stale_identity_and_nonphysical_devices_denied(){'
addition='''    #[test]fn malformed_backup_leaves_denied_and_opaque_bytes_preserved(){
        use crate::profile::ProfileLightingFormat as F;
        let mut profile=Profile::default_slot(3); profile.lighting_format=F::Compact;
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"name",profile.name.as_bytes()).is_ok());
        for raw in [&[][..],b"wrong",&[0xff,0x00]]{assert!(check_curve_backup_leaf(Family::Peak,&profile,"name",raw).is_err());}
        // A zero fallback from a short or NaN intensity field is not proof.
        profile.intensity=0.0;
        for raw in [&[][..],&[0,0,0],&[0,0,0,0,0],&f32::NAN.to_le_bytes()]{assert!(check_curve_backup_leaf(Family::Peak,&profile,"intn",raw).is_err());}
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"intn",&0f32.to_le_bytes()).is_ok());
        assert!(check_curve_backup_leaf(Family::Proxy,&profile,"intn",&0i32.to_le_bytes()).is_ok());
        let raw=crate::codec::encode_rgb(&profile.color); assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&raw).is_ok());
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&raw[..5]).is_err());
        // Known lamp truncation is not accepted even when rendered as opaque.
        profile.lighting_format=F::Opaque;
        let cbor=crate::codec::encode_color_cbor(&profile.color);
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&cbor[..cbor.len()-1]).is_err());
        let mut opaque=cbor.clone();let name_pos=opaque.windows(5).position(|x|x==b"solid");
        // A recognized but unfamiliar complete CBOR lamp may still round-trip raw.
        if let Some(pos)=name_pos{opaque[pos..pos+5].copy_from_slice(b"other");}
        else{let pos=opaque.windows(8).position(|x|x==b"circling").unwrap_or(0);if pos>0{opaque[pos..pos+8].copy_from_slice(b"unknown1");}}
        // Arbitrary non-lamp opaque raw payload remains byte preserving; its
        // actual bounded complete read & writeability are device responsibilities.
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",b"opaque native mood").is_ok());
    }
'''
assert needle in s;s=s.replace(needle,addition+needle,1);write('engine',s)
