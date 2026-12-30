use std::sync::Arc;
use std::time::Duration;

use crate::codec::{self, f_to_c, Rgb, Value};
use crate::error::{CoreError, StartStage};
use crate::fields::*;
use crate::lantern::LanternFrame;
use crate::link::Link;
use crate::lorax::LoraxClient;
use crate::profile::{Profile, ProfileLighting, ProfileLightingFormat, SLOT_COLORS, SLOT_COUNT};
use crate::protocol::*;
use crate::snapshot::LedCaps;

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceIdentity {
    pub family: Family,
    pub fw_api: u32,
    pub fw_version: u32,
    pub serial: String,
    pub mac: String,
    pub hardware: String,
}

impl DeviceIdentity {
    pub fn fw_string(&self) -> String {
        let v = self.fw_version;
        if v == 0 {
            return "Unknown".into();
        }
        format!("{}.{}.{}", (v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff)
    }
    pub fn model_string(&self) -> String {
        match self.family {
            Family::Peak => "Peak Pro".into(),
            Family::Proxy => "Proxy".into(),
        }
    }
}

/// Only the two verified Lorax API families have native field and command registries.
/// Raw chamber 0/1 is shared across Peak and Proxy, so it is not identity evidence.
fn decode_firmware_family(raw: &[u8]) -> Result<(Family, u32), CoreError> {
    let bytes: [u8; 4] = raw.try_into().map_err(|_| CoreError::Protocol(
        "Device family could not be verified: invalid firmware API response length".into()
    ))?;
    let api = u32::from_le_bytes(bytes);
    let family = match api >> 16 {
        0 => Family::Peak,
        1 => Family::Proxy,
        series => return Err(CoreError::Unsupported(format!(
            "Unrecognized Lorax device family (firmware API series {series}); no compatible control registry is available."
        ))),
    };
    Ok((family, api))
}

const LANTERN_COLOR: &str = "/p/app/ltrn/colr";
const PROFILE_COLOR_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LanternWire {
    Compact,
    PeakCbor,
    ToadCbor,
}

pub struct PuffcoDevice {
    lantern_format: tokio::sync::OnceCell<LanternWire>,
    mood_rejected: std::sync::atomic::AtomicBool,
    pub client: Arc<LoraxClient>,
    pub family: Family,
    pub identity: DeviceIdentity,
    pub limits: Limits,
}

impl PuffcoDevice {
    /// Complete the Lorax handshake on an already-connected link and detect the device family.
    pub async fn open(link: Arc<dyn Link>) -> Result<Arc<Self>, CoreError> {
        let client = LoraxClient::spawn(link);
        let limits = client.fetch_limits().await.unwrap_or_default();
        if let Err(error) = client.unlock().await {
            client.shutdown().await;
            return Err(error);
        }

        // A family-specific chamber or write encoding cannot be selected from
        // an ambiguous chamber byte or the Bluetooth name. Request enough bytes
        // to distinguish an exact 32-bit firmware API field from an overlong one.
        let detected = match client.read("/p/sys/fw/api", 8).await {
            Ok(raw) => decode_firmware_family(&raw),
            Err(CoreError::Lorax(code)) => Err(CoreError::Unsupported(format!(
                "Device family could not be verified: firmware API read rejected (status {code:#04x}). Update the device with its official app before retrying."
            ))),
            Err(error) => Err(error),
        };
        let (family, fw_api) = match detected {
            Ok(identity) => identity,
            Err(error) => {
                client.shutdown().await;
                return Err(error);
            }
        };

        let dev = Arc::new(PuffcoDevice {
            lantern_format: Default::default(),
            mood_rejected: Default::default(),
            client,
            family,
            identity: DeviceIdentity {
                family,
                fw_api,
                fw_version: 0,
                serial: String::new(),
                mac: String::new(),
                hardware: String::new(),
            },
            limits,
        });

        let mut id = dev.identity.clone();
        id.fw_version = dev.read_f("fw_version").await.unwrap_or(0.0) as u32;
        id.serial = dev.read_str("serial").await.unwrap_or_default();
        id.mac = dev.read_str("mac").await.unwrap_or_default();
        id.hardware = dev.read_value("hw_version").await.ok().and_then(|v| v.as_i64()).map(|v| v.to_string()).unwrap_or_default();
        let dev = Arc::new(PuffcoDevice { identity: id, ..Arc::try_unwrap(dev).map_err(|_| CoreError::Other("refcount".into()))? });
        Ok(dev)
    }

    pub fn family(&self) -> Family {
        self.family
    }

    fn def(&self, key: &str) -> Result<&'static FieldDef, CoreError> {
        field(self.family, key).ok_or_else(|| CoreError::Invalid(format!("unknown field '{key}'")))
    }

    pub async fn read_value(&self, key: &str) -> Result<Value, CoreError> {
        let def = self.def(key)?;
        let limit = if def.path == LANTERN_COLOR { 512 } else { 64 };
        let raw = self.client.read(def.path, limit).await?;
        // Thermal admission must consume a whole scalar sample, not a
        // truncated or malformed read with extra bytes.
        if matches!(key, "user_temp" | "heater_raw" | "temp_override" | "time_override") && raw.len() != 4 {
            return Err(CoreError::Protocol(format!("invalid {key} numeric read length")));
        }
        codec::decode(def.kind, self.family, &raw)
            .map_err(|error| register_decode_error(error, key))
    }

    /// Read the actual secondary thermal register. Toad/Proxy's documented
    /// i32::MIN scalar is an unavailable sentinel, not a temperature. It is not
    /// substituted with the primary chamber sensor, an old sample, or zero.
    pub async fn read_heater_raw_temperature(&self) -> Result<Option<f64>, CoreError> {
        let def = self.def("heater_raw")?;
        let raw = self.client.read(def.path, 64).await?;
        decode_heater_raw_temperature(self.family, def.kind, &raw)
    }

    pub async fn read_f(&self, key: &str) -> Result<f64, CoreError> {
        self.read_value(key)
            .await?
            .as_f64()
            .ok_or_else(|| CoreError::Protocol(format!("field '{key}' is not numeric")))
    }

    pub async fn read_str(&self, key: &str) -> Result<String, CoreError> {
        self.read_value(key)
            .await?
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| CoreError::Protocol(format!("field '{key}' is not a string")))
    }

    pub async fn read_bytes(&self, key: &str) -> Result<Vec<u8>, CoreError> {
        let def = self.def(key)?;
        self.client.read(def.path, 64).await
    }

    pub async fn write_value(&self, key: &str, value: &Value) -> Result<(), CoreError> {
        let def = self.def(key)?;
        if !def.rw {
            return Err(CoreError::Invalid(format!("field '{key}' is read-only")));
        }
        let raw = codec::encode(def.kind, self.family, value)?;
        self.client.write(def.path, &raw, WRITE_FLAG_TRUNCATE).await
    }

    pub async fn write_f(&self, key: &str, v: f64) -> Result<(), CoreError> {
        self.write_value(key, &Value::F(v)).await
    }

    pub async fn write_bytes(&self, key: &str, bytes: &[u8]) -> Result<(), CoreError> {
        self.write_value(key, &Value::B(bytes.to_vec())).await
    }

    pub async fn write_raw(&self, path: &str, data: &[u8]) -> Result<(), CoreError> {
        self.client.write(path, data, WRITE_FLAG_TRUNCATE).await
    }

    pub async fn read_raw(&self, path: &str, max_len: u16) -> Result<Vec<u8>, CoreError> {
        self.client.read(path, max_len).await
    }

    // ---------------------------------------------------------------- state

    pub async fn read_state(&self) -> Result<OpState, CoreError> {
        let raw = self.client.read("/p/app/stat/id", 4).await?;
        let b = *raw.first().ok_or_else(|| CoreError::Protocol("empty state".into()))?;
        Ok(OpState::from_raw(self.family, b))
    }

    pub async fn read_chamber_type(&self) -> Result<ChamberType, CoreError> {
        let raw = self.client.read("/p/htr/chmt", 4).await?;
        Ok(if raw.len() == 1 {
            ChamberType::from_wire(self.family, raw[0])
        } else {
            ChamberType::Unknown
        })
    }

    // ---------------------------------------------------------------- profiles

    async fn read_leaf(&self, slot: u8, leaf: &str) -> Result<Value, CoreError> {
        let raw = self.client.read(&profile_path(slot, leaf), if leaf == "name" { 120 } else { 48 }).await?;
        codec::decode_profile_leaf(leaf, self.family, &raw)
            .map_err(|error| register_decode_error(error, &format!("profile slot {} {leaf}", slot + 1)))
    }

    pub async fn write_leaf_raw(&self, slot: u8, leaf: &str, raw: &[u8]) -> Result<(), CoreError> {
        if slot as usize >= SLOT_COUNT || profile_kind(leaf, self.family).is_none() {
            return Err(CoreError::Invalid("invalid profile leaf".into()));
        }
        let path = profile_path(slot, leaf);
        if leaf == "colr" {
            self.write_profile_color_raw(&path, raw).await
        } else {
            self.client.write(&path, raw, WRITE_FLAG_TRUNCATE).await
        }
    }

    pub async fn read_leaf_raw(&self, slot: u8, leaf: &str) -> Result<Vec<u8>, CoreError> {
        if slot as usize >= SLOT_COUNT || profile_kind(leaf, self.family).is_none() {
            return Err(CoreError::Invalid("invalid profile leaf".into()));
        }
        let path = profile_path(slot, leaf);
        if leaf == "colr" {
            self.client.read_complete(&path, PROFILE_COLOR_LIMIT).await
        } else {
            self.client.read(&path, 48).await
        }
    }

    /// Scoped curve backup only: a variable-length name must have a complete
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

    pub async fn write_leaf_f(&self, slot: u8, leaf: &str, v: f64) -> Result<(), CoreError> {
        let kind = profile_kind(leaf, self.family).ok_or_else(|| CoreError::Invalid(format!("unknown profile leaf {leaf}")))?;
        let raw = codec::encode(kind, self.family, &Value::F(v))?;
        self.client
            .write(&profile_path(slot, leaf), &raw, WRITE_FLAG_TRUNCATE)
            .await
    }

    pub async fn read_profile(&self, slot: u8) -> Result<Profile, CoreError> {
        if slot as usize >= SLOT_COUNT {
            return Err(CoreError::Invalid(format!("slot {slot} out of range")));
        }
        let fallback = Profile::default_slot(slot);
        let name = match self.read_leaf(slot, "name").await {
            Ok(v) => v.as_str().unwrap_or("").to_string(),
            Err(_) => fallback.name.clone(),
        };
        let temp_f = self.read_leaf(slot, "temp").await.ok().and_then(|v| v.as_f64()).unwrap_or(fallback.temp_f);
        let duration_s = self.read_leaf(slot, "time").await.ok().and_then(|v| v.as_f64()).unwrap_or(fallback.duration_s);
        let (lighting_format, display_color) = match self.read_leaf_raw(slot, "colr").await {
            Ok(raw) => self.profile_color_format(&raw),
            Err(_) => (ProfileLightingFormat::Unknown, None),
        };
        let color = display_color.unwrap_or(SLOT_COLORS[slot as usize]);
        let boost_temp_f = self.read_leaf(slot, "btmp").await.ok().and_then(|v| v.as_f64()).unwrap_or(10.0);
        let boost_time_s = self.read_leaf(slot, "btim").await.ok().and_then(|v| v.as_f64()).unwrap_or(15.0);
        let intensity = self.read_leaf(slot, "intn").await.ok().and_then(|v| v.as_f64()).unwrap_or(0.5);
        Ok(Profile {
            slot,
            name,
            temp_f,
            duration_s,
            color,
            lighting: ProfileLighting::Legacy,
            lighting_format,
            boost_temp_f,
            boost_time_s,
            intensity,
        })
    }

    /// Canonical readback: the required heat fields may not be replaced by defaults.
    /// Optional firmware-dependent boost/intensity and lighting display retain the
    /// tolerant ordinary read behavior; unknown lighting is marked explicitly.
    /// Every leaf is read exactly once, with no duplicate BLE round trips.
    pub async fn read_profile_verified(&self, slot: u8) -> Result<Profile, CoreError> {
        self.read_profile_verified_requiring(slot, &[]).await
    }

    /// Canonical readback plus exact finite decoding of the named optional heat
    /// leaves (e.g. intn for Start, btmp/btim for Boost) in the same single pass.
    pub(crate) async fn read_profile_verified_requiring(
        &self, slot: u8, exact_numeric: &[&str],
    ) -> Result<Profile, CoreError> {
        if slot as usize >= SLOT_COUNT {
            return Err(CoreError::Invalid(format!("slot {slot} out of range")));
        }
        let fallback = Profile::default_slot(slot);
        let (name, temperature, duration) = tokio::join!(biased;
            self.read_leaf(slot, "name"), self.read_leaf(slot, "temp"), self.read_leaf(slot, "time")
        );
        let name = name?.as_str().filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::Protocol("profile name readback invalid".into()))?.to_string();
        let numeric = |v: Value| v.as_f64().filter(|n| n.is_finite())
            .ok_or_else(|| CoreError::Protocol("profile numeric readback invalid".into()));
        let temp_f = numeric(temperature?)?;
        let duration_s = numeric(duration?)?;
        let (lighting_format, display_color) = match self.read_leaf_raw(slot, "colr").await {
            Ok(raw) => self.profile_color_format(&raw),
            Err(_) => (ProfileLightingFormat::Unknown, None),
        };
        let color = display_color.unwrap_or(SLOT_COLORS[slot as usize]);
        let optional = |leaf: &'static str, default: f64| {
            let exact = exact_numeric.contains(&leaf);
            let this = self;
            async move {
                match this.read_leaf(slot, leaf).await {
                    Ok(v) => match v.as_f64() {
                        Some(n) if !exact || n.is_finite() => Ok(n),
                        _ if exact => Err(CoreError::Protocol(
                            format!("profile slot {} {leaf}: profile numeric readback invalid", slot + 1),
                        )),
                        _ => Ok(default),
                    },
                    Err(e) if exact => Err(e),
                    Err(_) => Ok(default),
                }
            }
        };
        let (boost_temp, boost_time, intensity) = tokio::join!(biased;
            optional("btmp", fallback.boost_temp_f),
            optional("btim", fallback.boost_time_s),
            optional("intn", fallback.intensity)
        );
        Ok(Profile {
            slot,
            name,
            temp_f,
            duration_s,
            color,
            lighting: ProfileLighting::Legacy,
            lighting_format,
            boost_temp_f: boost_temp?,
            boost_time_s: boost_time?,
            intensity: intensity?,
        })
    }

    pub async fn read_profiles(&self) -> Vec<Profile> {
        let mut out = Vec::with_capacity(SLOT_COUNT);
        for slot in 0..SLOT_COUNT as u8 {
            match self.read_profile(slot).await {
                Ok(p) => out.push(p),
                Err(e) => {
                    tracing::debug!("profile {slot} read failed: {e}");
                }
            }
        }
        out
    }

    pub async fn write_profile(&self, p: &Profile) -> Result<(), CoreError> {
        p.validate_authored_temperature()?;
        let slot = p.slot;
        let preserve_xl = if p.intensity == PEAK_XL_INTENSITY && self.family == Family::Peak {
            // Validate all ordinary flash fields first. The draft itself is not
            // evidence of an existing XL setting or compatible chamber.
            p.validate_selection(self.family)?;
            let chamber = self.read_chamber_type().await.unwrap_or(ChamberType::Unknown);
            // Verify the current exact scalar before any unrelated flash write.
            let raw = self.read_leaf_raw(slot, "intn").await?;
            let existing = codec::read_f32(&raw).filter(|_| raw.len() == 4)
                .ok_or_else(|| CoreError::Protocol("Existing Peak intensity could not be verified".into()))? as f64;
            if !self.family.supports_profile_intensity(existing) {
                return Err(CoreError::Protocol("Existing Peak intensity outside supported levels".into()));
            }
            let mut previous = Profile::default_slot(slot);
            previous.intensity = existing;
            p.validate_save(self.family, chamber, Some(&previous))?;
            // Unchanged value is preserved even with a verified 3DXL chamber;
            // authoring a new XL always requires fresh chamber verification.
            existing == PEAK_XL_INTENSITY
        } else {
            p.validate()?;
            false
        };
        if p.intensity == PEAK_XL_INTENSITY && self.read_state().await? != OpState::Idle {
            return Err(CoreError::Invalid("Device became busy while verifying Peak XL profile; nothing was written.".into()));
        }
        // Lighting preflight and verified write precede all heat writes. A failed
        // mood assignment never silently publishes unrelated heat changes.
        self.write_profile_lighting(p).await?;
        self.write_raw(&profile_path(slot, "name"), p.name.as_bytes()).await?;
        self.write_leaf_f(slot, "temp", p.temp_f).await?;
        self.write_leaf_f(slot, "time", p.duration_s).await?;
        // Only vapor leaves this family exposes are written; readable leaves must be
        // acknowledged and verified. Hidden leaves (Proxy boost) stay untouched on flash.
        let caps = self.profile_caps();
        let mut optional = Vec::new();
        if !preserve_xl {
            optional.push(("intn", caps.quantize_intensity(p.intensity)));
        }
        if caps.boost {
            optional.push(("btmp", p.boost_temp_f));
            optional.push(("btim", p.boost_time_s));
        }
        for (leaf, value) in optional {
            if leaf == "intn" && p.intensity == PEAK_XL_INTENSITY {
                if self.read_chamber_type().await? != ChamberType::Xl {
                    return Err(CoreError::Invalid("3DXL chamber could not be confirmed before writing XL intensity.".into()));
                }
                self.write_leaf_f(slot, leaf, value).await?;
                self.verify_profile_number(slot, leaf, value).await?;
                continue;
            }
            let readable = self.read_leaf(slot, leaf).await;
            if readable.is_ok() {
                self.write_leaf_f(slot, leaf, value).await?;
                self.verify_profile_number(slot, leaf, value).await?;
            }
        }
        if preserve_xl {
            self.verify_profile_number(slot, "intn", PEAK_XL_INTENSITY).await?;
        }
        // Required fields are verified against their wire-quantized expected values.
        if self.read_leaf(slot, "name").await?.as_str() != Some(p.name.as_str()) {
            return Err(CoreError::Protocol("profile name readback mismatch".into()));
        }
        for (leaf, value) in [("temp", p.temp_f), ("time", p.duration_s)] {
            self.verify_profile_number(slot, leaf, value).await?;
        }
        Ok(())
    }

    pub(crate) async fn verify_profile_number(&self, slot: u8, leaf: &str, value: f64) -> Result<f64, CoreError> {
        let kind = profile_kind(leaf, self.family).ok_or_else(|| CoreError::Protocol("profile field missing".into()))?;
        let raw = codec::encode(kind, self.family, &Value::F(value))?;
        let expected = codec::decode_profile_leaf(leaf, self.family, &raw)?.as_f64();
        let observed = self.read_leaf(slot, leaf).await?.as_f64();
        match (expected, observed) {
            (Some(a), Some(b)) if a.is_finite() && b.is_finite() && (a - b).abs() < 0.00001 => Ok(b),
            _ => Err(CoreError::Protocol(format!("profile {leaf} readback mismatch"))),
        }
    }

    async fn write_profile_color_raw(&self, path: &str, raw: &[u8]) -> Result<(), CoreError> {
        if raw.is_empty() || raw.len() > PROFILE_COLOR_LIMIT {
            return Err(CoreError::Unsupported("profile color size outside safe bounds".into()));
        }
        if write_short_payload(path, WRITE_FLAG_TRUNCATE, raw).len() + 3 <= self.limits.max_payload as usize {
            self.client.write(path, raw, WRITE_FLAG_TRUNCATE).await?;
        } else {
            self.upload_color(path, raw).await?;
        }
        let confirmed = self.client.read_complete(path, PROFILE_COLOR_LIMIT).await?;
        if confirmed != raw { return Err(CoreError::Protocol("profile color readback mismatch".into())); }
        Ok(())
    }

    fn profile_color_format(&self, raw: &[u8]) -> (ProfileLightingFormat, Option<Rgb>) {
        use ProfileLightingFormat::*;
        let (format, rgb) = codec::profile_lighting_format(raw);
        match (self.family, format) {
            // Known Toad API3 must never authorize compact V2 writes from
            // a stale/previously malformed profile, while unknown legacy
            // firmware requires actual full format evidence.
            (Family::Proxy, Compact) if self.identity.fw_api != 0 => (Opaque, None),
            (Family::Proxy, CborColor | CborMood) => (Opaque, None),
            (Family::Peak, ToadCborColor | ToadCborMood) => (Opaque, None),
            _ => (format, rgb),
        }
    }

    /// For scratch/profile edits use the exact observed register format,
    /// never infer an LED generation from product family alone.
    pub(crate) fn encode_profile_color_for(&self, current_raw: &[u8], color: &Rgb) -> Result<Vec<u8>, CoreError> {
        use ProfileLightingFormat::*;
        match self.profile_color_format(current_raw).0 {
            Compact => Ok(codec::encode_rgb(color)),
            CborColor | CborMood if self.family == Family::Peak => Ok(codec::encode_color_cbor(color)),
            ToadCborColor | ToadCborMood if self.family == Family::Proxy && color.anim == codec::ANIM_STEADY =>
                Ok(codec::encode_toad_steady(color)),
            _ => Err(CoreError::Unsupported("Unverified profile lighting wire format; existing lighting preserved".into())),
        }
    }

    async fn write_profile_lighting(&self, p: &Profile) -> Result<(), CoreError> {
        use ProfileLighting::*;
        use ProfileLightingFormat as F;
        if p.lighting == Preserve { return Ok(()); }
        let path = profile_path(p.slot, "colr");
        let current = match self.read_leaf_raw(p.slot, "colr").await {
            Ok(raw) => raw,
            Err(_) if p.lighting == Legacy => return Ok(()),
            Err(e) => return Err(e),
        };
        let (format, rgb) = self.profile_color_format(&current);
        if p.lighting == Legacy && (!matches!(format, F::Compact | F::CborColor | F::ToadCborColor) || rgb == Some(p.color)) {
            return Ok(());
        }
        let raw = match &p.lighting {
            Color | Legacy => self.encode_profile_color_for(&current, &p.color)?,
            Mood { kind, params } => {
                if !format.supports_native_mood(self.family) {
                    return Err(CoreError::Unsupported("native mood requires recognized device-specific LED3 profile format".into()));
                }
                let mood = crate::lantern::mood(*kind, p.color, &params.normalized())
                    .ok_or_else(|| CoreError::Unsupported("this mood needs desktop playback; cannot save it in flash".into()))?;
                if self.family == Family::Proxy {
                    codec::encode_toad_mood(*kind, &mood)
                        .ok_or_else(|| CoreError::Unsupported("This effect needs desktop animation on Proxy; cannot save it in flash".into()))?
                } else { codec::encode_mood(&mood) }
            }
            Preserve => return Ok(()),
        };
        if current == raw { return Ok(()); }
        if let Err(e) = self.write_profile_color_raw(&path, &raw).await {
            // Long transfers can leave a truncated register after an interruption.
            // Restore the exact original when possible, and fail loudly otherwise.
            if let Err(restore) = self.write_profile_color_raw(&path, &current).await {
                return Err(CoreError::Protocol(format!("profile lighting update failed ({e}); original lighting could not be restored ({restore})")));
            }
            return Err(e);
        }
        Ok(())
    }

    // ---------------------------------------------------------------- control

    async fn mode_cmd(&self, cmd: u8) -> Result<(), CoreError> {
        self.client.write("/p/app/mc", &[cmd], WRITE_FLAG_TRUNCATE).await
    }

    pub async fn select_slot(&self, slot: u8) -> Result<(), CoreError> {
        if slot as usize >= SLOT_COUNT {
            return Err(CoreError::Invalid(format!("slot {slot} out of range")));
        }
        self.client.write("/p/app/hcs", &[slot], 0).await
    }

    /// Wake from off/sleep to idle.
    pub async fn wake(&self) -> Result<(), CoreError> {
        self.mode_cmd(2).await
    }

    pub async fn start_session(&self, slot: u8) -> Result<(), CoreError> {
        self.start_session_checked(slot, || Ok(())).await
    }

    pub(crate) async fn start_session_checked(
        &self, slot: u8, before_heat: impl FnOnce() -> Result<(), CoreError>,
    ) -> Result<(), CoreError> {
        if slot as usize >= SLOT_COUNT {
            return Err(CoreError::Invalid(format!("slot {slot} out of range")));
        }
        self.select_slot(slot).await.map_err(|e| e.at_start_stage(StartStage::SelectProfile))?;
        tokio::time::sleep(Duration::from_millis(30)).await;
        before_heat()?;
        self.mode_cmd(7).await.map_err(|e| e.at_start_stage(StartStage::StartCommand))
    }

    pub async fn stop_session(&self) -> Result<(), CoreError> {
        self.mode_cmd(8).await?;
        tokio::time::sleep(Duration::from_millis(45)).await;
        // Official app also returns the unit to idle; tolerate a rejection here.
        let _ = self.mode_cmd(2).await;
        Ok(())
    }

    pub async fn boost(&self, temp_delta_c: f64, time_delta_s: f64) -> Result<(), CoreError> {
        codec::relative_override_wire(self.family, temp_delta_c, time_delta_s)?;
        // UI/API adjustments are deltas, but the official registers hold
        // cumulative values. Read only the axes being adjusted; an error or
        // invalid current value prevents any subsequent write.
        let mut temp = None;
        let mut time = None;
        if temp_delta_c != 0.0 {
            let current = self.read_f("temp_override").await?;
            codec::absolute_override_wire(self.family, current, 0.0)?;
            temp = Some(current + temp_delta_c);
        }
        if time_delta_s != 0.0 {
            let current = self.read_f("time_override").await?;
            codec::absolute_override_wire(self.family, 0.0, current)?;
            time = Some(current + time_delta_s);
        }
        self.set_absolute_overrides(temp, time).await
    }

    /// Set only explicitly supplied cumulative axes. Values are engineering
    /// Celsius differences and seconds. No automatic retries or zeroing of
    /// an unrelated override register.
    pub(crate) async fn set_absolute_overrides(&self, temp_c: Option<f64>, time_s: Option<f64>) -> Result<(), CoreError> {
        let (temp_wire, time_wire) = codec::absolute_override_wire(self.family, temp_c.unwrap_or(0.0), time_s.unwrap_or(0.0))?;
        // Decode the exact wire forms up front. Readback comparisons are
        // against these quantized values, never an unquantized float request.
        let decode = |key, bytes: &[u8]| -> Result<f64, CoreError> {
            let def = self.def(key)?;
            codec::decode(def.kind, self.family, bytes)?.as_f64()
                .filter(|v| v.is_finite()).ok_or_else(|| CoreError::Protocol("Invalid override encoding".into()))
        };
        let expected_temp = decode("temp_override", &temp_wire)?;
        let expected_time = decode("time_override", &time_wire)?;
        if temp_c.is_some() {
            self.client.write("/p/app/tmpo", &temp_wire, WRITE_FLAG_TRUNCATE).await?;
            if self.read_f("temp_override").await? != expected_temp {
                return Err(CoreError::Protocol("Temperature override readback mismatch".into()));
            }
        }
        if time_s.is_some() {
            let time_result = async {
                self.client.write("/p/app/timo", &time_wire, WRITE_FLAG_TRUNCATE).await?;
                if self.read_f("time_override").await? != expected_time {
                    return Err(CoreError::Protocol("Time override readback mismatch".into()));
                }
                Ok(())
            }.await;
            if let Err(e) = time_result {
                return Err(if temp_c.is_some() {
                    CoreError::Protocol(format!("Temperature override confirmed; time override not confirmed: {e}"))
                } else { e });
            }
        }
        Ok(())
    }

    pub async fn power_off(&self) -> Result<(), CoreError> {
        let _ = self.client.write("/p/app/ltrn/cmd", &[0], WRITE_FLAG_TRUNCATE).await;
        self.mode_cmd(0).await
    }

    pub async fn sleep(&self) -> Result<(), CoreError> {
        self.mode_cmd(1).await
    }

    pub(crate) async fn lantern_cbor(&self) -> Result<bool, CoreError> {
        Ok(self.lantern_wire().await? != LanternWire::Compact)
    }

    pub(crate) fn lantern_encoding_label(&self) -> &'static str {
        match self.lantern_format.get() {
            Some(LanternWire::ToadCbor) => "Proxy LED3 numeric CBOR",
            Some(LanternWire::PeakCbor) => "Peak LED3 textual CBOR",
            Some(LanternWire::Compact) => "Verified compact RGB",
            None => "Unverified LED format",
        }
    }

    async fn lantern_wire(&self) -> Result<LanternWire, CoreError> {
        self.lantern_format.get_or_try_init(|| async {
            if self.family == Family::Proxy {
                let raw = self.client.read_complete(LANTERN_COLOR, PROFILE_COLOR_LIMIT).await?;
                // Official Toad API series 1 maps the lantern register to
                // LED3 across its defined versions (minimum X*=0). A previous
                // incompatible write may have corrupted the old value: a
                // readable register plus known series permits correct recovery.
                if self.identity.fw_api >> 16 == 1 || codec::decode_toad_rgb(&raw).is_some() {
                    return Ok(LanternWire::ToadCbor);
                }
                if self.identity.fw_api == 0 && codec::is_compact_lantern_color(&raw) {
                    return Ok(LanternWire::Compact);
                }
                return Err(CoreError::Unsupported("Unverified Proxy lantern wire format".into()));
            }
            let header = self.read_raw(LANTERN_COLOR, 16).await?;
            if codec::has_lamp_header(&header) {
                Ok(LanternWire::PeakCbor)
            } else if header.len() >= 8 && header[3] <= 1 {
                Ok(LanternWire::Compact)
            } else {
                Err(CoreError::Unsupported("Unknown lantern color format".into()))
            }
        }).await.copied()
    }

    async fn upload_color(&self, path: &str, data: &[u8]) -> Result<(), CoreError> {
        let cap = self.limits.max_payload as usize;
        if cap < path.len() + 4 || cap <= 7 || data.len() > u16::MAX as usize {
            return Err(CoreError::Unsupported("Color transfer size".into()));
        }
        let mut open = vec![WRITE_FLAG_TRUNCATE];
        open.extend(path.as_bytes());
        let handle = self.client.request(0x20, open).await?;
        let fd = handle.get(..2).ok_or_else(|| CoreError::Protocol("Missing lantern handle".into()))?;
        let chunk_len = cap - 7;
        let mut result = Ok(());
        for (index, chunk) in data.chunks(chunk_len).enumerate() {
            let mut packet = fd.to_vec();
            packet.extend(((index * chunk_len) as u16).to_le_bytes());
            packet.extend(chunk);
            if let Err(e) = self.client.request(0x22, packet).await {
                result = Err(e);
                break;
            }
        }
        let close = self.client.request(0x26, fd.to_vec()).await;
        close?;
        result
    }

    pub(crate) async fn try_mood(&self, mood: &crate::lantern::Mood) -> Result<bool, CoreError> {
        use std::sync::atomic::Ordering;
        if self.lantern_wire().await? == LanternWire::ToadCbor {
            // Peak's 20-offset native projector is not a Toad projector.
            // Only the official single-color steady shape is directly
            // representable here; all other effects use the existing local
            // animation loop with valid Toad color frames.
            if mood.len == 32 && mood.anim == codec::ANIM_STEADY && mood.phase == (0, 1) {
                let c = Rgb::steady(mood.colors[0], mood.colors[1], mood.colors[2]);
                self.set_lantern_frame(&codec::encode_toad_steady(&c)).await?;
                return Ok(true);
            }
            return Ok(false);
        }
        if self.mood_rejected.load(Ordering::Relaxed) || !self.lantern_cbor().await? {
            return Ok(false);
        }
        match self.upload_color(LANTERN_COLOR, &codec::encode_mood(mood)).await {
            Ok(()) => Ok(true),
            Err(CoreError::Lorax(_) | CoreError::Unsupported(_)) => {
                self.mood_rejected.store(true, Ordering::Relaxed);
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    async fn lantern_rgb(&self, color: &Rgb) -> Result<(), CoreError> {
        let data = match self.lantern_wire().await? {
            LanternWire::ToadCbor => codec::encode_toad_steady(color),
            LanternWire::PeakCbor => codec::encode_color_cbor(&Rgb::steady(color.r, color.g, color.b)),
            LanternWire::Compact => codec::encode_rgb(color),
        };
        self.set_lantern_frame(&data).await
    }

    pub async fn lantern_on(&self, color: &Rgb) -> Result<(), CoreError> {
        self.lantern_rgb(color).await?;
        self.start_lantern_timer().await
    }

    pub(crate) async fn start_lantern_timer(&self) -> Result<(), CoreError> {
        self.client.write("/p/app/ltrn/cmd", &[1], WRITE_FLAG_TRUNCATE).await?;
        self.write_f("lantern_time", 7200.0).await
    }

    pub async fn lantern_off(&self) -> Result<(), CoreError> {
        self.client.write("/p/app/ltrn/cmd", &[0], WRITE_FLAG_TRUNCATE).await
    }

    pub async fn set_lantern_frame(&self, frame: &[u8]) -> Result<(), CoreError> {
        if self.family == Family::Proxy {
            let valid = match self.lantern_wire().await? {
                LanternWire::ToadCbor => codec::decode_toad_rgb(frame).is_some(),
                LanternWire::Compact => codec::is_compact_lantern_color(frame),
                LanternWire::PeakCbor => false,
            };
            if !valid {
                return Err(CoreError::Protocol("Lantern frame does not match verified Proxy LED format".into()));
            }
        }
        self.client.write(LANTERN_COLOR, frame, WRITE_FLAG_TRUNCATE).await
    }

    /// Flash-profile capabilities for this device family.
    pub fn profile_caps(&self) -> crate::profile::ProfileCaps {
        self.family.profile_caps()
    }

    /// LED capabilities for this device family.
    pub fn led_caps(&self) -> LedCaps {
        match self.family {
            Family::Peak => LedCaps {
                family: "peak".into(),
                brightness_channels: 4,
                min_brightness: 38,
                supports_raw_animation: false,
                animations: crate::profile::PROFILE_ANIMATIONS.to_vec(),
            },
            Family::Proxy => LedCaps {
                family: "proxy".into(),
                brightness_channels: 1,
                min_brightness: 38,
                supports_raw_animation: self.lantern_format.get() == Some(&LanternWire::Compact),
                animations: if self.lantern_format.get() == Some(&LanternWire::Compact) { crate::profile::PROFILE_ANIMATIONS.to_vec() } else { Vec::new() },
            },
        }
    }

    /// Push one computed LED frame to the lantern colour register. Does not touch lantern cmd/time.
    pub async fn set_led_frame(&self, frame: &LanternFrame) -> Result<(), CoreError> {
        self.lantern_rgb(&frame.rgb).await
    }

    pub async fn set_brightness(&self, level: u8) -> Result<(), CoreError> {
        let level = level.clamp(38, 255);
        let payload: Vec<u8> = match self.family {
            Family::Peak => vec![level, level, level, level],
            Family::Proxy => codec::encode_proxy_brightness(level).to_vec(),
        };
        self.client.write("/u/app/ui/lbrt", &payload, WRITE_FLAG_TRUNCATE).await
    }

    pub async fn set_stealth(&self, on: bool) -> Result<(), CoreError> {
        self.client.write("/u/app/ui/stlm", &[on as u8], WRITE_FLAG_TRUNCATE).await
    }

    pub async fn set_ready_slot(&self, slot: Option<u8>) -> Result<(), CoreError> {
        if self.family != Family::Peak {
            return Err(CoreError::Unsupported("Ready mode is not supported by the Proxy register map".into()));
        }
        let v: f32 = match slot {
            Some(s) if s < SLOT_COUNT as u8 => s as f32,
            _ => -1.0,
        };
        self.client.write("/u/app/rdym/hc", &v.to_le_bytes(), WRITE_FLAG_TRUNCATE).await
    }

    pub async fn set_device_name(&self, name: &str) -> Result<(), CoreError> {
        let trimmed: String = name.trim().chars().take(29).collect();
        if trimmed.is_empty() {
            return Err(CoreError::Invalid("name cannot be empty".into()));
        }
        self.client.write("/u/sys/name", trimmed.as_bytes(), WRITE_FLAG_TRUNCATE).await
    }

    // ---------------------------------------------------------------- curve helpers

    /// Read the raw live session target register (used to learn its encoding).
    pub async fn read_live_target_raw(&self) -> Result<Vec<u8>, CoreError> {
        self.client.read("/p/app/thc/temp", 16).await
    }

    pub async fn read_live_target_f(&self) -> Result<Option<f64>, CoreError> {
        let raw = self.read_live_target_raw().await?;
        Ok(if raw.len() == 4 { codec::decode_temp_f(&raw, self.family) } else { None })
    }

    /// Write the live session base target in the device's own temperature encoding.
    pub async fn write_live_target_f(&self, temp_f: f64) -> Result<(), CoreError> {
        if !temp_f.is_finite() || !(SAFE_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&temp_f) {
            return Err(CoreError::Invalid("Live target outside safe temperature bounds".into()));
        }
        let raw = codec::encode_temp_c(f_to_c(temp_f), self.family);
        self.client.write("/p/app/thc/temp", &raw, WRITE_FLAG_TRUNCATE).await
    }

    pub async fn heater_cmd_f(&self) -> Result<f64, CoreError> {
        self.read_f("heater_cmd").await
    }
}

fn decode_heater_raw_temperature(
    family: Family, kind: Kind, raw: &[u8],
) -> Result<Option<f64>, CoreError> {
    if raw.len() != 4 {
        return Err(CoreError::Protocol("invalid heater_raw numeric read length".into()));
    }
    if family == Family::Proxy && raw == i32::MIN.to_le_bytes().as_slice() {
        return Ok(None);
    }
    let value = codec::decode(kind, family, raw)
        .map_err(|error| register_decode_error(error, "heater_raw"))?
        .as_f64().filter(|value| value.is_finite())
        .ok_or_else(|| CoreError::Protocol("heater_raw: bad temp".into()))?;
    Ok(Some(value))
}

/// Keep non-decode transport/rejection errors unchanged. A failed numeric
/// decode must identify its source so strict control admission never reports
/// an ambiguous “bad temp” that could mean chamber, heater, or profile.
fn register_decode_error(error: CoreError, register: &str) -> CoreError {
    match error {
        CoreError::Protocol(message) => CoreError::Protocol(format!("{register}: {message}")),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_family_requires_exact_supported_series() {
        assert_eq!(decode_firmware_family(&0x0000_0001u32.to_le_bytes()).unwrap(), (Family::Peak, 1));
        assert_eq!(decode_firmware_family(&0x0001_0420u32.to_le_bytes()).unwrap(), (Family::Proxy, 0x0001_0420));
        for api in [0x0002_0001u32, 0x0012_0000, u32::MAX] {
            assert!(matches!(decode_firmware_family(&api.to_le_bytes()), Err(CoreError::Unsupported(_))));
        }
        for raw in [&[][..], &[1][..], &[1, 0, 0][..], &[1, 0, 0, 0, 1][..]] {
            assert!(matches!(decode_firmware_family(raw), Err(CoreError::Protocol(_))));
        }
    }

    /// Exercise the real open path against a virtual Lorax device while
    /// overriding only its read-only firmware identity response.
    struct FirmwareFamilyFixture {
        inner: Arc<dyn Link>,
        response: Vec<u8>,
        status: u8,
        pending: std::sync::Mutex<Option<Vec<u8>>>,
        chamber_reads: std::sync::atomic::AtomicUsize,
        writes: std::sync::atomic::AtomicUsize,
        disconnected: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl Link for FirmwareFamilyFixture {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            use std::sync::atomic::Ordering::Relaxed;
            if packet.get(2) == Some(&OP_READ_SHORT) {
                if packet.get(7..) == Some(b"/p/sys/fw/api".as_slice()) {
                    let mut reply = vec![packet[0], packet[1], self.status];
                    reply.extend_from_slice(&self.response);
                    *self.pending.lock().unwrap() = Some(reply);
                    return Ok(());
                }
                if packet.get(7..) == Some(b"/p/htr/chmt".as_slice()) {
                    self.chamber_reads.fetch_add(1, Relaxed);
                }
            }
            if packet.get(2) == Some(&OP_WRITE_SHORT) {
                self.writes.fetch_add(1, Relaxed);
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            if let Some(reply) = self.pending.lock().unwrap().take() { return Ok(reply); }
            self.inner.recv().await
        }
        async fn disconnect(&self) {
            self.disconnected.store(true, std::sync::atomic::Ordering::Relaxed);
            self.inner.disconnect().await;
        }
    }

    #[tokio::test]
    async fn unknown_firmware_closes_connection_without_chamber_guess_or_write() {
        use std::sync::atomic::Ordering::Relaxed;
        for (response, status) in [(2u32.wrapping_shl(16).to_le_bytes().to_vec(), 0),
            (vec![1, 0, 0], 0), (vec![1, 0, 0, 0, 1], 0), (Vec::new(), 2)] {
            let fixture = Arc::new(FirmwareFamilyFixture {
                inner: crate::virtual_dev::virtual_link(Family::Proxy, "Family fixture"),
                response, status, pending: Default::default(), chamber_reads: Default::default(),
                writes: Default::default(), disconnected: Default::default(),
            });
            assert!(PuffcoDevice::open(fixture.clone()).await.is_err());
            assert_eq!(fixture.chamber_reads.load(Relaxed), 0);
            assert_eq!(fixture.writes.load(Relaxed), 0);
            assert!(fixture.disconnected.load(Relaxed));
        }
        for family in [Family::Peak, Family::Proxy] {
            let dev = PuffcoDevice::open(crate::virtual_dev::virtual_link(family, "Family fixture")).await.unwrap();
            assert_eq!(dev.family(), family);
            assert_eq!(dev.identity.fw_api >> 16, family.series());
            dev.client.shutdown().await;
        }
    }

    #[test]
    fn exact_proxy_sentinel_is_distinct_from_bad_thermal_data() {
        let proxy = |raw: &[u8]| decode_heater_raw_temperature(Family::Proxy, Kind::TempF, raw);
        let sentinel = i32::MIN.to_le_bytes();
        assert_eq!(proxy(&sentinel).unwrap(), None);
        assert!(proxy(&sentinel[..3]).is_err());
        assert!(proxy(&(i32::MIN + 1).to_le_bytes()).is_err());
        assert!(proxy(&[0, 0, 0, 128, 0]).is_err());
        assert_eq!(proxy(&252i32.to_le_bytes()).unwrap(), Some(codec::c_to_f(25.2)));
        assert!(decode_heater_raw_temperature(Family::Peak, Kind::TempF, &sentinel).is_err());
    }

    #[test]
    fn register_decode_diagnostics_preserve_protocol_and_transport_errors() {
        for key in ["user_temp", "heater_raw", "profile slot 1 temp"] {
            let error = register_decode_error(CoreError::Protocol("bad temp".into()), key);
            assert!(matches!(error, CoreError::Protocol(_)));
            assert_eq!(crate::engine::friendly_error(&error), format!("protocol: {key}: bad temp"));
        }
        assert!(matches!(register_decode_error(CoreError::Timeout, "heater_raw"), CoreError::Timeout));
        assert!(matches!(register_decode_error(CoreError::Lorax(2), "heater_raw"), CoreError::Lorax(2)));
    }

    #[tokio::test]
    async fn proxy_overrides_are_typed_cumulative_independent_and_readback_verified() {
        let dev = PuffcoDevice::open(crate::virtual_dev::virtual_link(Family::Proxy, "Override fixture")).await.unwrap();
        dev.boost(2.5, 3.25).await.unwrap();
        dev.boost(1.0, 0.0).await.unwrap();
        assert_eq!(dev.read_raw("/p/app/tmpo", 4).await.unwrap(), 35i32.to_le_bytes());
        assert_eq!(dev.read_raw("/p/app/timo", 4).await.unwrap(), 650i32.to_le_bytes());
        dev.set_absolute_overrides(Some(-1.5), None).await.unwrap();
        assert_eq!(dev.read_f("temp_override").await.unwrap(), -1.5);
        assert_eq!(dev.read_f("time_override").await.unwrap(), 3.25);
        dev.boost(0.0, 1.25).await.unwrap();
        assert_eq!(dev.read_raw("/p/app/timo", 4).await.unwrap(), 900i32.to_le_bytes());
        assert_eq!(dev.read_f("temp_override").await.unwrap(), -1.5);
        assert!(dev.boost(f64::NAN, 1.0).await.is_err());
        assert!(dev.write_raw("/p/app/tmpo", &2.0f32.to_le_bytes()).await.is_err());
        assert!(dev.write_raw("/p/app/timo", &[1, 0]).await.is_err());
        assert_eq!(dev.read_f("time_override").await.unwrap(), 4.5);
        assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
        assert!(dev.set_ready_slot(None).await.is_err());
        dev.client.shutdown().await;
    }

    #[tokio::test]
    async fn dual_override_second_failure_reports_confirmed_first_without_retry() {
        let dev = PuffcoDevice::open(crate::virtual_dev::proxy_link_rejecting_time_override()).await.unwrap();
        let failure = dev.boost(2.5, 3.25).await.unwrap_err();
        assert!(failure.to_string().contains("Temperature override confirmed; time override not confirmed"));
        assert_eq!(dev.read_f("temp_override").await.unwrap(), 2.5);
        assert_eq!(dev.read_f("time_override").await.unwrap(), 0.0);
        assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
        dev.client.shutdown().await;
    }

    struct XlProfileFixtureLink {
        inner: Arc<dyn Link>,
        chamber: std::sync::atomic::AtomicU8,
        intensity_writes: std::sync::atomic::AtomicUsize,
        reply: std::sync::Mutex<Option<Vec<u8>>>,
    }
    #[async_trait::async_trait]
    impl Link for XlProfileFixtureLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            use std::sync::atomic::Ordering::Relaxed;
            if packet.get(2) == Some(&OP_READ_SHORT)
                && packet.get(7..) == Some(b"/p/htr/chmt".as_slice()) {
                *self.reply.lock().unwrap() = Some(vec![packet[0],packet[1],0,self.chamber.load(Relaxed)]);
                return Ok(());
            }
            if packet.get(2) == Some(&OP_WRITE_SHORT)
                && packet.get(6..).is_some_and(|body| body.windows(5).any(|w| w == b"intn\0")) {
                self.intensity_writes.fetch_add(1,Relaxed);
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            if let Some(reply) = self.reply.lock().unwrap().take() { return Ok(reply); }
            self.inner.recv().await
        }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn peak_xl_profile_save_preserves_existing_leaf_and_rejects_new_on_other_chamber() {
        use std::sync::atomic::{AtomicU8,AtomicUsize,Ordering::Relaxed};
        let link = Arc::new(XlProfileFixtureLink {
            inner: crate::virtual_dev::virtual_link(Family::Peak,"XL profile fixture"),
            chamber: AtomicU8::new(2), intensity_writes: AtomicUsize::new(0),
            reply: std::sync::Mutex::default(),
        });
        let dev = PuffcoDevice::open(link.clone()).await.unwrap();
        let mut xl = dev.read_profile_verified(0).await.unwrap();
        xl.intensity = PEAK_XL_INTENSITY;
        dev.write_profile(&xl).await.unwrap();
        assert_eq!(link.intensity_writes.load(Relaxed),1);
        assert_eq!(dev.read_leaf_raw(0,"intn").await.unwrap(),1.5f32.to_le_bytes());

        // Chamber changes to ordinary 3D. Unrelated edit must preserve exact
        // existing intensity bytes without issuing another intn write.
        link.chamber.store(3,Relaxed);
        xl.name = "Saved XL profile".into();
        dev.write_profile(&xl).await.unwrap();
        assert_eq!(link.intensity_writes.load(Relaxed),1);
        assert_eq!(dev.read_profile_verified(0).await.unwrap().intensity,PEAK_XL_INTENSITY);
        assert_eq!(dev.read_profile_verified(0).await.unwrap().name,"Saved XL profile");

        let before = dev.read_profile_verified(1).await.unwrap();
        let mut new = before.clone();
        new.name = "Reject this".into();
        new.intensity = PEAK_XL_INTENSITY;
        assert!(dev.write_profile(&new).await.is_err());
        assert_eq!(dev.read_profile_verified(1).await.unwrap(),before);
        assert_eq!(link.intensity_writes.load(Relaxed),1);
        assert_eq!(dev.read_state().await.unwrap(),OpState::Idle);
        dev.client.shutdown().await;
    }

    struct ProfileReadCountingLink {
        inner: Arc<dyn Link>,
        profile_reads: std::sync::atomic::AtomicUsize,
    }
    #[async_trait::async_trait]
    impl Link for ProfileReadCountingLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            if packet.get(2) == Some(&OP_READ_SHORT)
                && packet.get(7..).is_some_and(|path| path.starts_with(b"/u/app/hc/0/"))
            {
                self.profile_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn verified_profile_read_single_pass_and_exact_leaf_gate() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let link = Arc::new(ProfileReadCountingLink {
            inner: crate::virtual_dev::virtual_link(Family::Peak, "Profile read fixture"),
            profile_reads: AtomicUsize::new(0),
        });
        let dev = PuffcoDevice::open(link.clone()).await.unwrap();
        let baseline = dev.read_profile(0).await.unwrap();
        link.profile_reads.store(0, SeqCst);
        let verified = dev.read_profile_verified(0).await.unwrap();
        assert_eq!(link.profile_reads.load(SeqCst), 7, "one device read per profile leaf");
        assert_eq!(verified, baseline);
        link.profile_reads.store(0, SeqCst);
        let exact = dev.read_profile_verified_requiring(0, &["intn"]).await.unwrap();
        assert_eq!(link.profile_reads.load(SeqCst), 7, "exact heat leaf shares the single pass");
        assert_eq!(exact, baseline);

        // Malformed optional heat leaf: tolerant read keeps fallback, Start's
        // exact requirement rejects without a second device round trip.
        dev.write_raw("/u/app/hc/0/intn", &[1, 2]).await.unwrap();
        let tolerant = dev.read_profile_verified(0).await.unwrap();
        assert_eq!(tolerant.intensity, Profile::default_slot(0).intensity);
        assert!(dev.read_profile_verified_requiring(0, &["intn"]).await.is_err());

        dev.write_raw("/u/app/hc/0/temp", &[1, 2]).await.unwrap();
        assert!(dev.read_profile_verified(0).await.is_err());
        dev.client.shutdown().await;
    }

    #[tokio::test]
    async fn profile_save_respects_family_vapor_capabilities() {
        let proxy = PuffcoDevice::open(crate::virtual_dev::virtual_link(Family::Proxy, "proxy caps"))
            .await
            .unwrap();
        assert!(!proxy.profile_caps().boost);
        let mut p = proxy.read_profile(0).await.unwrap();
        let before_boost = (p.boost_temp_f, p.boost_time_s);
        p.name = "Proxy slot".into();
        // Hidden leaves are ignored even if a draft carries other values.
        p.boost_temp_f = 33.0;
        p.boost_time_s = 55.0;
        p.intensity = 0.337;
        proxy.write_profile(&p).await.unwrap();
        let after = proxy.read_profile(0).await.unwrap();
        assert_eq!((after.boost_temp_f, after.boost_time_s), before_boost);
        assert_eq!(after.intensity, 86.0 / 256.0);

        let peak = PuffcoDevice::open(crate::virtual_dev::virtual_link(Family::Peak, "peak caps"))
            .await
            .unwrap();
        assert!(peak.profile_caps().boost);
        let mut q = peak.read_profile(0).await.unwrap();
        q.name = "Peak slot".into();
        q.boost_temp_f = 20.0;
        q.boost_time_s = 30.0;
        q.intensity = 0.337;
        peak.write_profile(&q).await.unwrap();
        let got = peak.read_profile(0).await.unwrap();
        assert!((got.boost_temp_f - 20.0).abs() < 0.01);
        assert!((got.boost_time_s - 30.0).abs() < 0.01);
        assert!((got.intensity - 0.337).abs() < 0.0001);
    }
}
