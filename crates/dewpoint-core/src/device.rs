use std::sync::Arc;
use std::time::Duration;

use crate::codec::{self, c_to_f, f_to_c, Rgb, Value};
use crate::error::CoreError;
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

const LANTERN_COLOR: &str = "/p/app/ltrn/colr";
const PROFILE_COLOR_LIMIT: usize = 4096;

pub struct PuffcoDevice {
    lantern_format: tokio::sync::OnceCell<bool>,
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
        client.unlock().await?;

        let (family, fw_api) = match client.read("/p/sys/fw/api", 4).await {
            Ok(raw) if raw.len() >= 4 => {
                let v = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
                (Family::from_series(v >> 16), v)
            }
            _ => {
                // No api register: fall back to the chamber type (Toad = Proxy).
                let fam = match client.read("/p/htr/chmt", 4).await {
                    Ok(raw) if raw.first() == Some(&4) => Family::Proxy,
                    _ => Family::Peak,
                };
                (fam, 0)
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
        codec::decode(def.kind, self.family, &raw)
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
        Ok(ChamberType::from_raw(*raw.first().unwrap_or(&0xff)))
    }

    // ---------------------------------------------------------------- profiles

    async fn read_leaf(&self, slot: u8, leaf: &str) -> Result<Value, CoreError> {
        let kind = profile_kind(leaf, self.family).ok_or_else(|| CoreError::Invalid(format!("unknown profile leaf {leaf}")))?;
        let raw = self.client.read(&profile_path(slot, leaf), if leaf == "name" { 120 } else { 48 }).await?;
        codec::decode(kind, self.family, &raw)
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
            Ok(raw) => codec::profile_lighting_format(&raw),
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
    pub async fn read_profile_verified(&self, slot: u8) -> Result<Profile, CoreError> {
        let mut p = self.read_profile(slot).await?;
        let name = self.read_leaf(slot, "name").await?;
        p.name = name.as_str().filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::Protocol("profile name readback invalid".into()))?.to_string();
        let numeric = |v: Value| v.as_f64().filter(|n| n.is_finite())
            .ok_or_else(|| CoreError::Protocol("profile numeric readback invalid".into()));
        p.temp_f = numeric(self.read_leaf(slot, "temp").await?)?;
        p.duration_s = numeric(self.read_leaf(slot, "time").await?)?;
        Ok(p)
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
        p.validate()?;
        let slot = p.slot;
        // Lighting preflight and verified write precede all heat writes. A failed
        // mood assignment never silently publishes unrelated heat changes.
        self.write_profile_lighting(p).await?;
        self.write_raw(&profile_path(slot, "name"), p.name.as_bytes()).await?;
        self.write_leaf_f(slot, "temp", p.temp_f).await?;
        self.write_leaf_f(slot, "time", p.duration_s).await?;
        // Only vapor leaves this family exposes are written; readable leaves must be
        // acknowledged and verified. Hidden leaves (Proxy boost) stay untouched on flash.
        let caps = self.profile_caps();
        let mut optional = vec![("intn", caps.quantize_intensity(p.intensity))];
        if caps.boost {
            optional.push(("btmp", p.boost_temp_f));
            optional.push(("btim", p.boost_time_s));
        }
        for (leaf, value) in optional {
            if self.read_leaf(slot, leaf).await.is_ok() {
                self.write_leaf_f(slot, leaf, value).await?;
                self.verify_profile_number(slot, leaf, value).await?;
            }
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

    async fn verify_profile_number(&self, slot: u8, leaf: &str, value: f64) -> Result<(), CoreError> {
        let kind = profile_kind(leaf, self.family).ok_or_else(|| CoreError::Protocol("profile field missing".into()))?;
        let raw = codec::encode(kind, self.family, &Value::F(value))?;
        let expected = codec::decode(kind, self.family, &raw)?.as_f64();
        let observed = self.read_leaf(slot, leaf).await?.as_f64();
        if !matches!((expected, observed), (Some(a), Some(b)) if a.is_finite() && b.is_finite() && (a-b).abs() < 0.00001) {
            return Err(CoreError::Protocol(format!("profile {leaf} readback mismatch")));
        }
        Ok(())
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
        let (format, rgb) = codec::profile_lighting_format(&current);
        if p.lighting == Legacy && (!matches!(format, F::Compact | F::CborColor) || rgb == Some(p.color)) {
            return Ok(());
        }
        let raw = match &p.lighting {
            Color | Legacy => match format {
                F::Compact => codec::encode_rgb(&p.color),
                F::CborColor | F::CborMood if self.family == Family::Peak => codec::encode_color_cbor(&p.color),
                _ => return Err(CoreError::Unsupported("unknown profile color format; existing lighting preserved".into())),
            },
            Mood { kind, params } => {
                if !format.supports_native_mood(self.family) {
                    return Err(CoreError::Unsupported("native mood requires a recognized Peak CBOR profile".into()));
                }
                let mood = crate::lantern::mood(*kind, p.color, &params.normalized())
                    .ok_or_else(|| CoreError::Unsupported("this mood needs desktop playback; cannot save it in flash".into()))?;
                codec::encode_mood(&mood)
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
        self.client.write("/p/app/hcs", &[slot], WRITE_FLAG_TRUNCATE).await
    }

    /// Wake from off/sleep to idle.
    pub async fn wake(&self) -> Result<(), CoreError> {
        self.mode_cmd(2).await
    }

    pub async fn start_session(&self, slot: u8) -> Result<(), CoreError> {
        if slot as usize >= SLOT_COUNT {
            return Err(CoreError::Invalid(format!("slot {slot} out of range")));
        }
        self.select_slot(slot).await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
        self.mode_cmd(7).await
    }

    pub async fn stop_session(&self) -> Result<(), CoreError> {
        self.mode_cmd(8).await?;
        tokio::time::sleep(Duration::from_millis(45)).await;
        // Official app also returns the unit to idle; tolerate a rejection here.
        let _ = self.mode_cmd(2).await;
        Ok(())
    }

    pub async fn boost(&self, temp_delta_c: f64, time_delta_s: f64) -> Result<(), CoreError> {
        self.client
            .write("/p/app/tmpo", &(temp_delta_c as f32).to_le_bytes(), WRITE_FLAG_TRUNCATE)
            .await?;
        self.client
            .write("/p/app/timo", &(time_delta_s as f32).to_le_bytes(), WRITE_FLAG_TRUNCATE)
            .await
    }

    pub async fn power_off(&self) -> Result<(), CoreError> {
        let _ = self.client.write("/p/app/ltrn/cmd", &[0], WRITE_FLAG_TRUNCATE).await;
        self.mode_cmd(0).await
    }

    pub async fn sleep(&self) -> Result<(), CoreError> {
        self.mode_cmd(1).await
    }

    pub(crate) async fn lantern_cbor(&self) -> Result<bool, CoreError> {
        self.lantern_format.get_or_try_init(|| async {
            if self.family == Family::Proxy { return Ok(false) }
            let header = self.read_raw(LANTERN_COLOR, 16).await?;
            if codec::has_lamp_header(&header) {
                Ok(true)
            } else if header.len() >= 8 && header[3] <= 1 {
                Ok(false)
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
        let data = if self.lantern_cbor().await? {
            codec::encode_color_cbor(&Rgb::steady(color.r, color.g, color.b))
        } else {
            codec::encode_rgb(color)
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
                supports_raw_animation: true,
                animations: crate::profile::PROFILE_ANIMATIONS.to_vec(),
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
            Family::Proxy => vec![level, 0, 0, 0],
        };
        self.client.write("/u/app/ui/lbrt", &payload, WRITE_FLAG_TRUNCATE).await
    }

    pub async fn set_stealth(&self, on: bool) -> Result<(), CoreError> {
        self.client.write("/u/app/ui/stlm", &[on as u8], WRITE_FLAG_TRUNCATE).await
    }

    pub async fn set_ready_slot(&self, slot: Option<u8>) -> Result<(), CoreError> {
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
        Ok(codec::decode_temp_c_auto(&raw).map(c_to_f))
    }

    /// Write the live session base target in the device's own temperature encoding.
    pub async fn write_live_target_f(&self, temp_f: f64) -> Result<(), CoreError> {
        let raw = codec::encode_temp_c(f_to_c(temp_f), self.family);
        self.client.write("/p/app/thc/temp", &raw, WRITE_FLAG_TRUNCATE).await
    }

    pub async fn heater_cmd_f(&self) -> Result<f64, CoreError> {
        self.read_f("heater_cmd").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
