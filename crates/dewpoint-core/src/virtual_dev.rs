use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::codec::*;
use crate::error::CoreError;
use crate::fields::*;
use crate::link::Link;
use crate::profile::{Profile, SLOT_COUNT};
use crate::protocol::*;

const TICK: Duration = Duration::from_millis(25);

const STATE_OFF: u8 = 3;
const STATE_SLEEP: u8 = 4;
const STATE_IDLE: u8 = 5;
const STATE_TEMP_SELECT: u8 = 6;
const STATE_PREHEAT: u8 = 7;
const STATE_ACTIVE: u8 = 8;

const ST_NOT_FOUND: u8 = 0x02;
const ST_FAILED: u8 = 0x01;
const ST_TOO_LARGE: u8 = 0x06;
const ST_NOT_AUTH: u8 = 0x0E;

static INSTANCE: AtomicU64 = AtomicU64::new(1);

struct VirtualLink {
    cmd_tx: mpsc::Sender<Vec<u8>>,
    out_rx: tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>,
}

#[async_trait]
impl Link for VirtualLink {
    async fn send(&self, data: Vec<u8>) -> Result<(), CoreError> {
        self.cmd_tx.send(data).await.map_err(|_| CoreError::NotConnected)
    }
    async fn recv(&self) -> Result<Vec<u8>, CoreError> {
        self.out_rx.lock().await.recv().await.ok_or(CoreError::NotConnected)
    }
}

/// Spawn a full in-process Lorax device with a physical thermal model, battery,
/// profiles and lantern. The app drives it through the exact same wire protocol as real hardware.
pub fn virtual_link(family: Family, display_name: &str) -> Arc<dyn Link> {
    virtual_link_from(VirtualDevice::new(family, display_name))
}

fn virtual_link_from(dev: VirtualDevice) -> Arc<dyn Link> {
    let (cmd_tx, cmd_rx) = mpsc::channel::<Vec<u8>>(32);
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(128);
    tokio::spawn(async move { dev.run(cmd_rx, out_tx).await });
    Arc::new(VirtualLink { cmd_tx, out_rx: tokio::sync::Mutex::new(out_rx) })
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) enum HeaterRegisterFixture {
    Missing,
    Raw(Vec<u8>),
}

/// Synthetic negative wire evidence only; the normal simulator continues
/// generating its distinct user and heater temperatures from its own model.
#[cfg(test)]
pub(crate) fn proxy_link_with_heater_fixture(fixture: HeaterRegisterFixture) -> Arc<dyn Link> {
    let mut dev = VirtualDevice::new(Family::Proxy, "Proxy thermal fixture");
    dev.heater_register_fixture = Some(fixture);
    dev.sync_dynamic();
    virtual_link_from(dev)
}

#[cfg(test)]
pub(crate) fn proxy_link_rejecting_time_override() -> Arc<dyn Link> {
    let mut dev = VirtualDevice::new(Family::Proxy, "Proxy override rejection fixture");
    dev.reject_time_override_write = true;
    virtual_link_from(dev)
}

struct VirtualDevice {
    family: Family,
    files: HashMap<String, Vec<u8>>,
    #[cfg(test)]
    heater_register_fixture: Option<HeaterRegisterFixture>,
    #[cfg(test)]
    reject_time_override_write: bool,
    unlocked: bool,
    seed: [u8; 16],
    rng: u64,
    now: f64,
    chamber_c: f64,
    heater_c: f64,
    target_c: f64,
    base_target_c: f64,
    override_temp_c: f64,
    override_time_s: f64,
    state: u8,
    elap: f64,
    preheat_t: f64,
    dur: f64,
    tott: f64,
    active_slot: u8,
    cycles: u32,
    soc: f64,
    lantern_on: bool,
    lantern_rem: f64,
    serial: String,
    max_payload: usize,
    color_upload: Option<(String, Vec<u8>)>,
}

impl VirtualDevice {
    fn new(family: Family, display_name: &str) -> Self {
        let inst = INSTANCE.fetch_add(1, Ordering::Relaxed);
        let mut rng = 0x9E3779B97F4A7C15u64 ^ inst.wrapping_mul(0xBF58476D1CE4E5B9);
        let name_hash: u64 = display_name.bytes().fold(1469598103934665603u64, |h, b| (h ^ b as u64).wrapping_mul(1099511628211));
        rng ^= name_hash;
        if rng == 0 {
            rng = 12345;
        }
        let mut seed = [0u8; 16];
        let mut r = rng;
        for b in seed.iter_mut() {
            r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (r >> 33) as u8;
        }

        let mut dev = VirtualDevice {
            family,
            files: HashMap::new(),
            #[cfg(test)]
            heater_register_fixture: None,
            #[cfg(test)]
            reject_time_override_write: false,
            unlocked: false,
            seed,
            rng,
            now: 0.0,
            chamber_c: 24.0,
            heater_c: 24.0,
            target_c: 250.0,
            base_target_c: 250.0,
            override_temp_c: 0.0,
            override_time_s: 0.0,
            state: STATE_IDLE,
            elap: 0.0,
            preheat_t: 0.0,
            dur: 45.0,
            tott: 0.0,
            active_slot: 0,
            cycles: 0,
            soc: 0.86,
            lantern_on: false,
            lantern_rem: 0.0,
            serial: String::new(),
            max_payload: 241,
            color_upload: None,
        };
        dev.populate(family, display_name);
        dev
    }

    fn is_proxy(&self) -> bool {
        self.family == Family::Proxy
    }

    fn noise(&mut self) -> f64 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.rng >> 33) as f64 / (1u64 << 31) as f64) - 0.5
    }

    fn store_field(&mut self, key: &str, v: f64) {
        if let Some(def) = field(self.family, key) {
            if let Ok(bytes) = encode(def.kind, self.family, &Value::F(v)) {
                self.files.insert(def.path.to_string(), bytes);
            }
        }
    }

    fn time_div(&self) -> f32 {
        if self.is_proxy() {
            200.0
        } else {
            0.0
        }
    }

    fn encode_seconds(&self, secs: f64) -> Vec<u8> {
        if self.is_proxy() {
            ((secs * 200.0).round() as i32).to_le_bytes().to_vec()
        } else {
            (secs as f32).to_le_bytes().to_vec()
        }
    }

    fn populate(&mut self, family: Family, display_name: &str) {
        let (serial, mac, hw, fw, model, chamber, name) = match family {
            Family::Peak => ("PPX2-0443-7A19", "C4:7D:4F:02:10:5A", 2u32, 0x010308u32, 0x504B0002u32, 2u8, "Peak Pro"),
            Family::Proxy => ("PRX-02105-9F3C", "C4:7D:4F:02:10:5B", 1u32, 0x01020Au32, 0x50525801u32, 1u8, "Proxy"),
        };
        self.serial = serial.to_string();
        let device_name = if display_name.trim().is_empty() { name } else { display_name.trim() };
        let mut s = |path: &str, v: &str| {
            self.files.insert(path.to_string(), v.as_bytes().to_vec());
        };
        s("/u/sys/name", device_name);
        s("/p/sys/hw/ser", serial);
        s("/p/sys/fw/gith", "a1b2c3d");
        let mac_bytes: Vec<u8> = mac.split(':').filter_map(|p| u8::from_str_radix(p, 16).ok()).collect::<Vec<u8>>().into_iter().rev().collect();
        self.files.insert("/p/sys/bt/mac".to_string(), mac_bytes);
        let dtot_bytes = encode(Kind::U32 { div: self.proxy_div(256.0) }, family, &Value::F(443.0)).unwrap();
        let lantern_time = self.encode_seconds(7200.0);
        let b = &mut self.files;
        b.insert("/p/sys/fw/api".into(), ((family.series() << 16) | 1).to_le_bytes().to_vec());
        b.insert("/p/sys/fw/ver".into(), fw.to_le_bytes().to_vec());
        b.insert("/p/sys/hw/ver".into(), hw.to_le_bytes().to_vec());
        b.insert("/p/sys/hw/mdcd".into(), model.to_le_bytes().to_vec());
        b.insert("/u/sys/bday".into(), 1704067200u32.to_le_bytes().to_vec());
        b.insert("/p/htr/chmt".into(), vec![chamber]);
        b.insert("/p/app/stat/id".into(), vec![STATE_IDLE]);
        b.insert("/p/app/hcs".into(), vec![0u8]);
        b.insert("/p/app/mc".into(), vec![0u8]);
        if family == Family::Peak {
            b.insert("/p/app/odom/1/nc".into(), 37f32.to_le_bytes().to_vec());
        } else {
            b.insert("/p/app/odom/1/nc".into(), 37u32.to_le_bytes().to_vec());
        }
        if family == Family::Peak {
            b.insert("/u/app/rdym/hc".into(), (-1f32).to_le_bytes().to_vec());
        }
        b.insert("/p/app/ltrn/cmd".into(), vec![0u8]);
        b.insert("/p/app/ltrn/time".into(), lantern_time);
        b.insert("/p/app/ltrn/remt".into(), 0f32.to_le_bytes().to_vec());
        b.insert("/u/app/ui/stlm".into(), vec![0u8]);
        if family == Family::Peak {
            b.insert("/u/bat/msoc".into(), 100f32.to_le_bytes().to_vec());
            b.insert("/u/app/lbws".into(), 10f32.to_le_bytes().to_vec());
        } else {
            b.insert("/u/bat/msoc".into(), 10000i32.to_le_bytes().to_vec());
            b.insert("/u/app/lbws".into(), 2000i32.to_le_bytes().to_vec());
        }
        b.insert("/u/app/ui/lbrt".into(), if family == Family::Peak { vec![200, 200, 200, 200] } else { vec![200, 0, 0, 0] });
        b.insert("/p/htr/pwr".into(), 0f32.to_le_bytes().to_vec());
        b.insert("/p/app/htr/tcmd".into(), 0f32.to_le_bytes().to_vec());
        // Independent simulated wire registry, not derived from the client's
        // field mapping: old wrong Proxy path must actually return ENOENT.
        let heater_path = if family == Family::Proxy { "/p/htr/tcrt" } else { "/p/htr/temp" };
        b.insert(heater_path.into(), encode_temp_c(24.0, family));
        b.insert("/p/app/thc/temp".into(), encode_temp_c(200.0, family));
        b.insert("/p/app/info/dtot".into(), dtot_bytes);
        if family == Family::Peak {
            b.insert("/p/app/odom/0/nc".into(), 443f32.to_le_bytes().to_vec());
            b.insert("/p/app/odom/0/tm".into(), 20821f32.to_le_bytes().to_vec());
        } else {
            b.insert("/p/app/odom/0/nc".into(), 443u32.to_le_bytes().to_vec());
            b.insert("/p/app/odom/0/tm".into(), 20821u32.to_le_bytes().to_vec());
        }

        self.lantern_set_default_color();
        for slot in 0..SLOT_COUNT as u8 {
            let p = Profile::default_slot(slot);
            self.write_default_profile(&p);
        }
        let t0 = self.profile_temp_c(0).unwrap_or(200.0);
        self.base_target_c = t0;
        self.target_c = t0;
        self.cycles = 443;
        self.tott = 0.0;
        self.dur = 45.0;
        self.sync_dynamic();
    }

    fn proxy_div(&self, v: f32) -> f32 {
        if self.is_proxy() { v } else { 0.0 }
    }

    fn lantern_set_default_color(&mut self) {
        let c = Rgb::default();
        // The Toad simulator models the official numeric-key LED3 register;
        // the independent fixture byte sequence catches a client using Peak
        // textual CBOR or compact V2 bytes.
        let lantern = if self.family == Family::Proxy {
            let mut raw = vec![0xa1, 0, 0xa2, 0, 0, 1, 0xa8, 0, 0x18, 255,
                1, 0x19, 4, 0, 2, 1, 3, 0, 4, 1, 5, 0x8c];
            raw.extend([0u8; 12]);
            raw.extend([6, 0x43, c.r, c.g, c.b, 7, 0x18, 32]);
            raw
        } else { encode_rgb(&c) };
        self.files.insert("/p/app/ltrn/colr".into(), lantern);
    }

    fn write_default_profile(&mut self, p: &Profile) {
        let slot = p.slot;
        self.files.insert(profile_path(slot, "name"), p.name.as_bytes().to_vec());
        let temp = encode_temp_c(f_to_c(p.temp_f), self.family);
        self.files.insert(profile_path(slot, "temp"), temp);
        let time = self.encode_seconds(p.duration_s);
        self.files.insert(profile_path(slot, "time"), time);
        let raw = if self.family == Family::Proxy {
            // Independent known Toad projector fixture, not the production encoder.
            let mut raw = vec![0xa1, 0, 0xa2, 0, 0, 1, 0xa8, 0, 0x18, 255,
                1, 0x19, 4, 0, 2, 1, 3, 0, 4, 1, 5, 0x8c];
            raw.extend([0u8; 12]);
            raw.extend([6, 0x43, p.color.r, p.color.g, p.color.b, 7, 0x18, 32]);
            raw
        } else { encode_rgb(&p.color) };
        self.files.insert(profile_path(slot, "colr"), raw);
        for (leaf, kind) in [
            ("btmp", Kind::TempDelta { div: self.proxy_div(10.0) }),
            ("btim", Kind::Seconds { div: self.proxy_div(200.0) }),
            ("intn", Kind::Intensity { div: self.proxy_div(256.0) }),
        ] {
            let v = match leaf {
                "btmp" => p.boost_temp_f,
                "btim" => p.boost_time_s,
                _ => p.intensity,
            };
            if let Ok(bytes) = encode(kind, self.family, &Value::F(v)) {
                self.files.insert(profile_path(slot, leaf), bytes);
            }
        }
    }

    fn profile_temp_c(&self, slot: u8) -> Option<f64> {
        self.files
            .get(&profile_path(slot.min(3), "temp"))
            .and_then(|b| decode_temp_c_auto(b))
    }

    fn profile_time_s(&self, slot: u8) -> Option<f64> {
        self.files
            .get(&profile_path(slot.min(3), "time"))
            .and_then(|b| decode_seconds(b, self.time_div()))
    }

    fn heating(&self) -> bool {
        self.state == STATE_PREHEAT || self.state == STATE_ACTIVE
    }

    fn reset_overrides(&mut self) {
        self.override_temp_c = 0.0;
        self.override_time_s = 0.0;
    }

    fn cancel_session(&mut self) {
        self.reset_overrides();
        self.elap = 0.0;
        self.preheat_t = 0.0;
        self.target_c = self.base_target_c;
        if self.heating() {
            self.state = STATE_IDLE;
        }
    }

    fn finish_session(&mut self) {
        self.tott += self.elap;
        self.elap = 0.0;
        self.preheat_t = 0.0;
        self.state = STATE_IDLE;
        self.cycles = self.cycles.saturating_add(1);
        self.reset_overrides();
        self.target_c = self.base_target_c;
    }

    fn start_session(&mut self) -> Result<(), u8> {
        if self.state != STATE_IDLE && self.state != STATE_TEMP_SELECT {
            return Err(ST_FAILED);
        }
        let slot = self.active_slot.min(3);
        let tc = self.profile_temp_c(slot).ok_or(ST_FAILED)?;
        let ts = self.profile_time_s(slot).unwrap_or(45.0);
        if !(60.0..=360.0).contains(&tc) {
            return Err(ST_FAILED);
        }
        self.base_target_c = tc;
        self.reset_overrides();
        self.target_c = tc;
        self.dur = ts.clamp(5.0, 600.0);
        self.elap = 0.0;
        self.preheat_t = 0.0;
        self.state = STATE_PREHEAT;
        Ok(())
    }

    fn mode_cmd(&mut self, cmd: u8) -> Result<(), u8> {
        match cmd {
            0 => {
                self.cancel_session();
                self.lantern_on = false;
                self.lantern_rem = 0.0;
                self.files.insert("/p/app/ltrn/cmd".into(), vec![0]);
                self.state = STATE_OFF;
                Ok(())
            }
            1 => {
                self.cancel_session();
                self.state = STATE_SLEEP;
                Ok(())
            }
            2 => {
                self.cancel_session();
                self.state = STATE_IDLE;
                Ok(())
            }
            6 => {
                self.state = STATE_IDLE;
                Ok(())
            }
            7 => self.start_session(),
            8 => {
                self.cancel_session();
                Ok(())
            }
            9 => {
                if !self.heating() {
                    return Err(ST_FAILED);
                }
                let slot = self.active_slot.min(3);
                let btmp = self
                    .files
                    .get(&profile_path(slot, "btmp"))
                    .and_then(|b| decode(Kind::TempDelta { div: self.proxy_div(10.0) }, self.family, b).ok())
                    .and_then(|v| v.as_f64())
                    .unwrap_or(18.0);
                let btim = self
                    .files
                    .get(&profile_path(slot, "btim"))
                    .and_then(|b| decode(Kind::Seconds { div: self.proxy_div(200.0) }, self.family, b).ok())
                    .and_then(|v| v.as_f64())
                    .unwrap_or(15.0);
                self.override_temp_c += btmp * 5.0 / 9.0;
                self.override_time_s += btim;
                self.target_c = self.base_target_c + self.override_temp_c;
                self.dur += btim;
                Ok(())
            }
            5 | 3 | 4 | 10 | 11 => Ok(()),
            _ => Err(ST_FAILED),
        }
    }

    fn handle_write(&mut self, path: &str, data: &[u8], flags: u8) -> Result<(), u8> {
        // Side effects keyed on the path being written.
        match path {
            "/p/app/mc" => {
                let cmd = *data.first().ok_or(ST_FAILED)?;
                self.mode_cmd(cmd)?;
                self.files.insert(path.into(), vec![cmd]);
                self.sync_dynamic();
                return Ok(());
            }
            "/p/app/hcs" => {
                if flags != 0 || data.len() != 1 { return Err(ST_FAILED); }
                let slot = data[0] as i8;
                if !(0..4).contains(&slot) {
                    return Err(ST_FAILED);
                }
                self.active_slot = slot as u8;
                self.files.insert(path.into(), vec![slot as u8]);
                if !self.heating() {
                    if let Some(tc) = self.profile_temp_c(self.active_slot) {
                        self.base_target_c = tc;
                        self.target_c = tc;
                    }
                }
                self.sync_dynamic();
                return Ok(());
            }
            "/p/app/tmpo" => {
                if data.len() != 4 { return Err(ST_FAILED); }
                let d = if self.is_proxy() { read_i32(data).ok_or(ST_FAILED)? as f64 / 10.0 }
                    else { read_f32(data).ok_or(ST_FAILED)? as f64 };
                if d.abs() > 134.0 { return Err(ST_FAILED); }
                self.files.insert(path.into(), data.to_vec());
                self.override_temp_c = d;
                if self.heating() {
                    self.target_c = self.base_target_c + self.override_temp_c;
                }
                self.sync_dynamic();
                return Ok(());
            }
            "/p/app/timo" => {
                #[cfg(test)]
                if self.reject_time_override_write { return Err(ST_NOT_FOUND); }
                if data.len() != 4 { return Err(ST_FAILED); }
                let d = if self.is_proxy() { read_i32(data).ok_or(ST_FAILED)? as f64 / 200.0 }
                    else { read_f32(data).ok_or(ST_FAILED)? as f64 };
                if d.abs() > 120.0 { return Err(ST_FAILED); }
                self.files.insert(path.into(), data.to_vec());
                let prior = self.override_time_s;
                self.override_time_s = d;
                if self.heating() {
                    self.dur += d - prior;
                }
                self.sync_dynamic();
                return Ok(());
            }
            "/p/app/thc/temp" => {
                let c = decode_temp_c_auto(data).ok_or(ST_FAILED)?;
                self.files.insert(path.into(), data.to_vec());
                self.base_target_c = c.clamp(60.0, 360.0);
                if self.heating() {
                    self.target_c = self.base_target_c + self.override_temp_c;
                }
                self.sync_dynamic();
                return Ok(());
            }
            "/p/app/ltrn/cmd" => {
                let on = data.first().copied().unwrap_or(0) != 0;
                self.lantern_on = on;
                if on {
                    let dur = self
                        .files
                        .get("/p/app/ltrn/time")
                        .and_then(|b| decode_seconds(b, self.time_div()))
                        .unwrap_or(7200.0);
                    self.lantern_rem = dur.max(1.0);
                } else {
                    self.lantern_rem = 0.0;
                }
                self.files.insert(path.into(), vec![on as u8]);
                self.store_field("lantern_rem", self.lantern_rem);
                return Ok(());
            }
            "/p/app/ltrn/time" => {
                let t = decode_seconds(data, self.time_div()).ok_or(ST_FAILED)?;
                self.files.insert(path.into(), data.to_vec());
                if self.lantern_on {
                    self.lantern_rem = t;
                }
                return Ok(());
            }
            "/p/app/ltrn/colr" => {
                if data.len() < 8 || (self.family == Family::Proxy && crate::codec::decode_toad_rgb(data).is_none()) {
                    return Err(ST_FAILED);
                }
                self.files.insert(path.into(), data.to_vec());
                return Ok(());
            }
            "/u/sys/name" => {
                let s = String::from_utf8_lossy(data);
                let trimmed: String = s.trim().chars().take(29).collect();
                if trimmed.is_empty() {
                    return Err(ST_FAILED);
                }
                self.files.insert(path.into(), trimmed.into_bytes());
                return Ok(());
            }
            "/u/app/ui/stlm" => {
                let on = data.first().copied().unwrap_or(0);
                self.files.insert(path.into(), vec![on.min(1)]);
                return Ok(());
            }
            "/u/app/ui/lbrt" => {
                if data.is_empty() {
                    return Err(ST_FAILED);
                }
                let stored = if self.is_proxy() {
                    let raw = i32::from_le_bytes(data.try_into().map_err(|_| ST_FAILED)?);
                    if !(38..=256).contains(&raw) { return Err(ST_FAILED); }
                    data.to_vec()
                } else {
                    let v = data[0].max(38);
                    vec![v, v, v, v]
                };
                self.files.insert(path.into(), stored);
                return Ok(());
            }
            "/u/app/rdym/hc" => {
                if self.is_proxy() { return Err(ST_NOT_FOUND); }
                let v = read_f32(data).ok_or(ST_FAILED)?;
                self.files.insert(path.into(), v.to_le_bytes().to_vec());
                return Ok(());
            }
            _ => {}
        }

        // Proxy quirk: rewriting profile storage while a session is live resets the session.
        if self.is_proxy() && path.starts_with("/u/app/hc/") && path.ends_with("/colr")
            && crate::codec::decode_toad_rgb(data).is_none() {
            return Err(ST_FAILED);
        }
        if self.is_proxy() && self.heating() && path.starts_with("/u/app/hc/") {
            self.cancel_session();
        }

        if flags & WRITE_FLAG_TRUNCATE != 0 {
            self.files.insert(path.to_string(), data.to_vec());
        } else if let Some(existing) = self.files.get_mut(path) {
            existing.clear();
            existing.extend_from_slice(data);
        } else if flags & WRITE_FLAG_CREATE != 0 || path.starts_with("/u/app/hc/") {
            self.files.insert(path.to_string(), data.to_vec());
        } else {
            return Err(ST_NOT_FOUND);
        }
        Ok(())
    }

    fn handle_frame(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        if frame.len() < 3 {
            return None;
        }
        let seq = u16::from_le_bytes([frame[0], frame[1]]);
        let opcode = frame[2];
        let payload = &frame[3..];
        let reply = |status: u8, data: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(3 + data.len());
            out.extend_from_slice(&seq.to_le_bytes());
            out.push(status);
            out.extend_from_slice(data);
            out
        };

        let unlocked = self.unlocked;
        let res: Result<Vec<u8>, u8> = match opcode {
            OP_GET_ACCESS_SEED => Ok(self.seed.to_vec()),
            OP_UNLOCK_ACCESS => {
                let ok = payload.len() >= 16 && auth_token(&self.seed).map(|t| t[..] == payload[..16]).unwrap_or(false);
                if ok {
                    self.unlocked = true;
                    Ok(Vec::new())
                } else {
                    Err(ST_NOT_AUTH)
                }
            }
            OP_GET_LIMITS => {
                let mut d = Vec::with_capacity(6);
                d.extend_from_slice(&(self.max_payload as u16).to_le_bytes());
                d.extend_from_slice(&36u16.to_le_bytes());
                d.extend_from_slice(&8u16.to_le_bytes());
                Ok(d)
            }
            _ if !unlocked => Err(ST_NOT_AUTH),
            OP_ACK_EVENTS => Ok(Vec::new()),
            OP_READ_SHORT => {
                if payload.len() < 4 {
                    Err(ST_FAILED)
                } else {
                    let offset = u16::from_le_bytes([payload[0], payload[1]]) as usize;
                    let max_len = u16::from_le_bytes([payload[2], payload[3]]) as usize;
                    let path = String::from_utf8_lossy(&payload[4..]);
                    match self.files.get(path.as_ref()) {
                        Some(data) => {
                            if offset >= data.len() {
                                Ok(Vec::new())
                            } else {
                                let end = (offset + max_len.min(self.max_payload - 3)).min(data.len());
                                Ok(data[offset..end].to_vec())
                            }
                        }
                        None => Err(ST_NOT_FOUND),
                    }
                }
            }
            OP_WRITE_SHORT => {
                if payload.len() < 4 {
                    Err(ST_FAILED)
                } else {
                    let offset = u16::from_le_bytes([payload[0], payload[1]]) as usize;
                    let flags = payload[2];
                    let rest = &payload[3..];
                    match rest.iter().position(|&b| b == 0) {
                        Some(nul) => {
                            let path = String::from_utf8_lossy(&rest[..nul]).to_string();
                            let data = &rest[nul + 1..];
                            if path.len() + data.len() + 4 > self.max_payload {
                                Err(ST_TOO_LARGE)
                            } else if offset != 0 {
                                // Non-zero offset appended write.
                                let entry = self.files.entry(path).or_default();
                                if entry.len() < offset {
                                    entry.resize(offset, 0);
                                }
                                entry.truncate(offset);
                                entry.extend_from_slice(data);
                                Ok(Vec::new())
                            } else {
                                self.handle_write(&path, data, flags).map(|_| Vec::new())
                            }
                        }
                        None => Err(ST_FAILED),
                    }
                }
            }
            0x20 if self.color_upload.is_none() => {
                let path = String::from_utf8_lossy(payload.get(1..).unwrap_or_default()).to_string();
                if payload.first() == Some(&WRITE_FLAG_TRUNCATE)
                    && path.starts_with("/u/app/hc/") && path.ends_with("/colr")
                    && self.files.contains_key(&path) {
                    self.color_upload = Some((path, Vec::new()));
                    Ok(1u16.to_le_bytes().to_vec())
                } else { Err(ST_FAILED) }
            }
            0x22 => {
                if let (Some((_, data)), Some(header)) = (self.color_upload.as_mut(), payload.get(..4)) {
                    if header[..2] == [1, 0] && u16::from_le_bytes([header[2], header[3]]) as usize == data.len()
                        && data.len() + payload.len() - 4 <= 4096 && payload.len() + 3 <= self.max_payload {
                        data.extend_from_slice(&payload[4..]);
                        Ok(Vec::new())
                    } else { Err(ST_FAILED) }
                } else { Err(ST_FAILED) }
            }
            0x26 if payload == [1, 0] => {
                if let Some((path, data)) = self.color_upload.take() {
                    self.handle_write(&path, &data, WRITE_FLAG_TRUNCATE).map(|_| Vec::new())
                } else { Err(ST_FAILED) }
            }
            OP_STAT_SHORT => {
                let path = String::from_utf8_lossy(payload);
                match self.files.get(path.as_ref()) {
                    Some(d) => Ok((d.len() as u32).to_le_bytes().to_vec()),
                    None => Err(ST_NOT_FOUND),
                }
            }
            _ => Err(ST_FAILED),
        };
        Some(match res {
            Ok(data) => reply(0, &data),
            Err(st) => reply(st, &[]),
        })
    }

    fn tick(&mut self, dt: f64) {
        self.now += dt;
        let ambient = 24.0;
        if self.lantern_on {
            self.lantern_rem -= dt;
            if self.lantern_rem <= 0.0 {
                self.lantern_on = false;
                self.lantern_rem = 0.0;
                self.files.insert("/p/app/ltrn/cmd".into(), vec![0]);
            }
        }
        let heating = self.heating();
        if heating {
            self.soc = (self.soc - 0.00022 * dt).max(0.0);
        } else if self.soc < 1.0 {
            self.soc = (self.soc + 0.00035 * dt).min(1.0);
        }
        let n = self.noise();
        if heating {
            let tgt = self.target_c;
            self.heater_c += (tgt - self.heater_c) * (1.0 - (-dt / 0.42).exp());
            self.chamber_c += (self.heater_c - self.chamber_c) * (1.0 - (-dt / 0.58).exp());
            self.chamber_c += n * 0.05 + (self.now * 1.9).sin() * 0.02;
            match self.state {
                STATE_PREHEAT => {
                    self.preheat_t += dt;
                    if self.chamber_c >= tgt - 5.0 || self.preheat_t >= 4.5 {
                        self.state = STATE_ACTIVE;
                        self.elap = 0.0;
                    }
                }
                STATE_ACTIVE => {
                    self.elap += dt;
                    let dur = self.dur;
                    if self.elap >= dur {
                        self.finish_session();
                    }
                }
                _ => {}
            }
        } else {
            self.heater_c += (ambient - self.heater_c) * (1.0 - (-dt / 1.4).exp());
            self.chamber_c += (self.heater_c - self.chamber_c) * (1.0 - (-dt / 16.0).exp());
            self.chamber_c += n * 0.01;
            if (self.chamber_c - ambient).abs() < 0.05 {
                self.chamber_c = ambient;
            }
        }
        self.sync_dynamic();
    }

    fn sync_dynamic(&mut self) {
        let heating = self.heating();
        let user_temp_c = self.chamber_c;
        let raw_heater_c = self.heater_c;
        let power = if heating { ((self.target_c - self.chamber_c) / 40.0 + 0.35).clamp(0.0, 1.0) } else { 0.0 };
        let tcmd = if heating { self.target_c } else { 0.0 };
        let state = self.state;
        let elap = if self.state == STATE_PREHEAT { 0.0 } else { self.elap };
        let tott = self.tott + self.elap;
        let base = self.base_target_c;
        self.store_field("user_temp", c_to_f(user_temp_c));
        self.store_field("heater_cmd", c_to_f(tcmd));
        let heater_path = if self.family == Family::Proxy { "/p/htr/tcrt" } else { "/p/htr/temp" };
        self.files.insert(heater_path.into(), encode_temp_c(raw_heater_c, self.family));
        #[cfg(test)]
        match &self.heater_register_fixture {
            Some(HeaterRegisterFixture::Missing) => { self.files.remove(heater_path); }
            Some(HeaterRegisterFixture::Raw(bytes)) => { self.files.insert(heater_path.into(), bytes.clone()); }
            None => {}
        }
        self.store_field("heater_power", power);
        self.files.insert("/p/app/stat/id".into(), vec![state]);
        self.store_field("elapsed", elap);
        self.store_field("total_time", tott);
        self.store_field("session_target", c_to_f(base));
        self.store_field("temp_override", self.override_temp_c);
        self.store_field("time_override", self.override_time_s);

        // Battery
        let charging = self.soc < 0.995;
        let chg_stat = if self.soc >= 0.995 { 2.0 } else if self.soc > 0.8 { 1.0 } else { 0.0 };
        self.store_field("battery", self.soc * 100.0);
        self.store_field("charge_state", chg_stat);
        self.store_field("charge_source", if charging { 2.0 } else { 3.0 });
        self.store_field("charge_eta", if charging { 1800.0 } else { 0.0 });
        self.store_field("batt_volt", 4.05);
        self.store_field("batt_curr", if charging { 0.42 } else { -0.35 });
        self.store_field("batt_temp", c_to_f(31.0));
        self.store_field("batt_cap", 4.2);

        // Counters
        let dabc = self.cycles as f64;
        self.store_field("odom_cycles", dabc);
        self.store_field("odom_time", 20821.0 + self.tott);
        self.store_field("dabs_total", dabc);
        self.store_field("dabs_per_day", 4.0);
        self.store_field("dabs_remaining", 450.0 + (self.cycles as f64 - 443.0).max(0.0));
        self.store_field("uptime", self.now);
        self.store_field("device_time", 1_766_700_000.0 + self.now);
        self.store_field("lantern_rem", self.lantern_rem);
        self.store_field("lantern_cmd", if self.lantern_on { 1.0 } else { 0.0 });
    }

    async fn run(mut self, mut cmd_rx: mpsc::Receiver<Vec<u8>>, out_tx: mpsc::Sender<Vec<u8>>) {
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last = tokio::time::Instant::now();
        loop {
            tokio::select! {
                maybe = cmd_rx.recv() => {
                    match maybe {
                        Some(frame) => {
                            if let Some(reply) = self.handle_frame(&frame) {
                                if out_tx.send(reply).await.is_err() {
                                    break;
                                }
                            }
                        }
                        None => break,
                    }
                }
                _ = ticker.tick() => {
                    let now = tokio::time::Instant::now();
                    let dt = (now - last).as_secs_f64().clamp(0.0, 0.25);
                    last = now;
                    self.tick(dt);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::PuffcoDevice;

    async fn open_demo(family: Family) -> Arc<PuffcoDevice> {
        let link = virtual_link(family, "Test Unit");
        PuffcoDevice::open(link).await.unwrap()
    }

    #[tokio::test]
    async fn proxy_dashboard_minimum_decodes_only_the_exact_profile_code() {
        let dev = open_demo(Family::Proxy).await;
        dev.write_leaf_f(0, "temp", 400.0).await.unwrap();
        let raw = dev.read_leaf_raw(0, "temp").await.unwrap();
        assert_eq!(raw, 2044_i32.to_le_bytes());
        let sensor = crate::codec::decode_temp_f(&raw, Family::Proxy).unwrap();
        assert!((sensor - 399.92).abs() < 1e-9);
        let p = dev.read_profile_verified(0).await.unwrap();
        assert_eq!(p.temp_f, 400.0);
        assert_eq!(p, dev.read_profile(0).await.unwrap());
        p.validate().unwrap();
        for code in [2043_i32, 2045] {
            let bytes = code.to_le_bytes();
            dev.write_leaf_raw(0, "temp", &bytes).await.unwrap();
            let other = dev.read_profile_verified(0).await.unwrap();
            assert_eq!(other.temp_f, crate::codec::decode_temp_f(&bytes, Family::Proxy).unwrap());
            assert_eq!(other.validate_selection(Family::Proxy).is_ok(), code > 2044);
        }
    }

    #[tokio::test]
    async fn proxy_first_slot_selection_keeps_hidden_zero_boost_leaves_and_exact_index() {
        let dev = open_demo(Family::Proxy).await;
        dev.write_leaf_f(0, "btmp", 0.0).await.unwrap();
        dev.write_leaf_f(0, "btim", 0.0).await.unwrap();
        let p = dev.read_profile_verified(0).await.unwrap();
        assert_eq!(p.slot, 0);
        assert_eq!(p.boost_temp_f, 0.0);
        assert_eq!(p.boost_time_s, 0.0);
        assert!(p.validate_selection(Family::Proxy).is_ok());
        assert!(p.validate_selection(Family::Peak).is_err());
        assert!(p.validate().is_err(), "do not admit invalid boost/start/save profile");
        dev.select_slot(1).await.unwrap();
        assert_eq!(dev.read_f("active_slot").await.unwrap(), 1.0);
        dev.select_slot(0).await.unwrap();
        assert_eq!(dev.read_f("active_slot").await.unwrap(), 0.0);
        assert_eq!(dev.read_leaf_raw(0, "btmp").await.unwrap(), [0; 4]);
        assert_eq!(dev.read_leaf_raw(0, "btim").await.unwrap(), [0; 4]);
    }

    #[tokio::test]
    async fn profile_native_mood_readback_preserve_clear_and_fail_closed() {
        use crate::profile::{ProfileLighting, ProfileLightingFormat};
        use crate::lantern::{LanternKind, LedParams};
        let dev = open_demo(Family::Peak).await;
        // Explicit newer-Peak CBOR fixture; default virtual Peak remains compact.
        let seed = encode_color_cbor(&Rgb::steady(10, 20, 30));
        dev.write_leaf_raw(0, "colr", &seed).await.unwrap();
        let mut p = dev.read_profile(0).await.unwrap();
        assert_eq!(p.lighting_format, ProfileLightingFormat::CborColor);
        p.lighting = ProfileLighting::Mood { kind: LanternKind::Aurora, params: LedParams::default() };
        dev.write_profile(&p).await.unwrap();
        let saved = dev.read_leaf_raw(0, "colr").await.unwrap();
        assert!(saved.len() > 96);
        let mut p = dev.read_profile_verified(0).await.unwrap();
        assert_eq!(p.lighting_format, ProfileLightingFormat::CborMood);
        p.temp_f = 490.0;
        dev.write_profile(&p).await.unwrap(); // Legacy edit preserves native program.
        assert_eq!(dev.read_leaf_raw(0, "colr").await.unwrap(), saved);
        p.lighting = ProfileLighting::Color;
        p.color = Rgb::steady(5, 6, 7);
        dev.write_profile(&p).await.unwrap();
        assert_eq!(dev.read_leaf_raw(0, "colr").await.unwrap(), encode_color_cbor(&p.color));
        let mut p = dev.read_profile(1).await.unwrap();
        assert_eq!(p.lighting_format, ProfileLightingFormat::Compact);
        let original = p.temp_f;
        p.temp_f = 490.0;
        p.lighting = ProfileLighting::Mood { kind: LanternKind::Aurora, params: LedParams::default() };
        assert!(dev.write_profile(&p).await.is_err());
        assert_eq!(dev.read_profile(1).await.unwrap().temp_f, original);
        let opaque = [0x12; 200];
        dev.write_leaf_raw(1, "colr", &opaque).await.unwrap();
        let mut p = dev.read_profile(1).await.unwrap();
        assert_eq!(p.lighting_format, ProfileLightingFormat::Opaque);
        p.name = "Keep native data".into();
        dev.write_profile(&p).await.unwrap();
        assert_eq!(dev.read_leaf_raw(1, "colr").await.unwrap(), opaque);
        p.lighting = ProfileLighting::Color;
        assert!(dev.write_profile(&p).await.is_err());
        assert_eq!(dev.read_leaf_raw(1, "colr").await.unwrap(), opaque);
    }

    #[tokio::test]
    async fn proxy_numeric_profile_mood_preserve_and_clear() {
        use crate::profile::{ProfileLighting, ProfileLightingFormat};
        use crate::lantern::{LanternKind, LedParams};
        let dev = open_demo(Family::Proxy).await;
        let mut p = dev.read_profile(0).await.unwrap();
        assert_eq!(p.lighting_format, ProfileLightingFormat::ToadCborColor);
        assert!(dev.write_leaf_raw(0, "colr", &encode_rgb(&p.color)).await.is_err());
        p.lighting = ProfileLighting::Mood { kind: LanternKind::Rainbow, params: LedParams::default() };
        dev.write_profile(&p).await.unwrap();
        let saved = dev.read_leaf_raw(0, "colr").await.unwrap();
        let mut p = dev.read_profile_verified(0).await.unwrap();
        assert_eq!(p.lighting_format, ProfileLightingFormat::ToadCborMood);
        p.name = "Preserve native".into();
        dev.write_profile(&p).await.unwrap();
        assert_eq!(dev.read_leaf_raw(0, "colr").await.unwrap(), saved);
        p.lighting = ProfileLighting::Mood { kind: LanternKind::Breathing, params: LedParams::default() };
        assert!(dev.write_profile(&p).await.is_err());
        assert_eq!(dev.read_leaf_raw(0, "colr").await.unwrap(), saved);
        p.lighting = ProfileLighting::Color;
        p.color = Rgb::steady(17, 18, 19);
        dev.write_profile(&p).await.unwrap();
        assert_eq!(dev.read_profile_verified(0).await.unwrap().lighting_format, ProfileLightingFormat::ToadCborColor);
        assert_eq!(dev.read_leaf_raw(0, "colr").await.unwrap(), crate::codec::encode_toad_steady(&p.color));
    }

    #[tokio::test]
    async fn peak_end_to_end() {
        let dev = open_demo(Family::Peak).await;
        assert_eq!(dev.family, Family::Peak);
        assert_eq!(dev.identity.fw_string(), "1.3.8");
        assert_eq!(dev.identity.serial, "PPX2-0443-7A19");

        let prof = dev.read_profile(0).await.unwrap();
        assert_eq!(prof.name, "Low & Slow");
        assert!((prof.temp_f - 480.0).abs() < 0.01);
        assert!((prof.duration_s - 50.0).abs() < 0.01);

        dev.write_profile(&Profile { temp_f: 500.0, duration_s: 40.0, ..prof }).await.unwrap();
        let prof2 = dev.read_profile(0).await.unwrap();
        assert!((prof2.temp_f - 500.0).abs() < 0.05);
        assert!((prof2.duration_s - 40.0).abs() < 0.05);

        assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
        dev.start_session(0).await.unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(dev.read_state().await.unwrap(), OpState::Preheat);

        // wait for active
        let mut active = false;
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if dev.read_state().await.unwrap() == OpState::Active {
                active = true;
                break;
            }
        }
        assert!(active, "device never reached active");
        let temp = dev.read_f("user_temp").await.unwrap();
        assert!(temp > 400.0, "chamber should be hot, got {temp}");
        let target = dev.read_f("session_target").await.unwrap();
        assert!((target - 500.0).abs() < 0.5, "target {target}");

        // live target
        dev.write_live_target_f(470.0).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        let cmd = dev.heater_cmd_f().await.unwrap();
        assert!((cmd - 470.0).abs() < 0.5, "heater cmd {cmd}");

        // stop
        dev.stop_session().await.unwrap();
        assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
    }

    #[tokio::test]
    async fn proxy_codecs_and_lantern() {
        let dev = open_demo(Family::Proxy).await;
        assert_eq!(dev.family, Family::Proxy);
        assert_eq!(dev.identity.fw_string(), "1.2.10");
        let soc = dev.read_f("battery").await.unwrap();
        assert!((soc - 86.0).abs() < 1.0, "soc {soc}");
        let ctype = dev.read_chamber_type().await.unwrap();
        assert_eq!(ctype, ChamberType::Toad);

        let prof = dev.read_profile(1).await.unwrap();
        assert_eq!(prof.name, "Balanced");
        assert!((prof.temp_f - 505.0).abs() < 0.5);
        assert!((prof.duration_s - 45.0).abs() < 0.05);
        let _ = dev.read_f("odom_cycles").await.unwrap();

        let color = Rgb { r: 0, g: 200, b: 255, anim: ANIM_CIRCLING };
        dev.lantern_on(&color).await.unwrap();
        assert_eq!(dev.read_raw("/p/app/ltrn/time", 4).await.unwrap(), 1_440_000i32.to_le_bytes());
        assert!((7195.0..=7200.0).contains(&dev.read_f("lantern_rem").await.unwrap()));
        let raw = dev.read_bytes("lantern_color").await.unwrap();
        assert_eq!(decode_rgb(&raw), Rgb::steady(0, 200, 255));
        assert_eq!(raw, vec![
            0xa1, 0, 0xa2, 0, 0, 1, 0xa8, 0, 0x18, 255,
            1, 0x19, 4, 0, 2, 1, 3, 0, 4, 1, 5, 0x8c,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            6, 0x43, 0, 200, 255, 7, 0x18, 32,
        ]);
        assert!(dev.set_lantern_frame(&encode_rgb(&color)).await.is_err());
        // Simulated firmware itself also refuses obsolete bytes, even if the
        // safe route were bypassed by a fixture.
        assert!(dev.write_raw("/p/app/ltrn/colr", &encode_rgb(&color)).await.is_err());
        assert_eq!(dev.read_f("lantern_cmd").await.unwrap() as i64, 1);
        dev.set_brightness(120).await.unwrap();
        assert_eq!(dev.read_bytes("brightness").await.unwrap(), vec![120, 0, 0, 0]);
        dev.set_brightness(255).await.unwrap();
        assert_eq!(dev.read_bytes("brightness").await.unwrap(), 256u32.to_le_bytes());
        dev.set_stealth(true).await.unwrap();
        assert_eq!(dev.read_f("stealth").await.unwrap() as i64, 1);
        assert!(dev.set_ready_slot(Some(2)).await.is_err());
        assert!(dev.read_f("ready_slot").await.is_err());
        dev.set_device_name("My Proxy").await.unwrap();
        assert_eq!(dev.read_str("device_name").await.unwrap(), "My Proxy");
    }

    #[tokio::test]
    async fn boost_extends_target_and_time() {
        let dev = open_demo(Family::Peak).await;
        dev.start_session(0).await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        dev.boost(10.0, 15.0).await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        let cmd = dev.heater_cmd_f().await.unwrap();
        // 480 F + 10 C (18 F) = 498 F
        assert!((cmd - 498.0).abs() < 0.6, "cmd {cmd}");
        dev.stop_session().await.unwrap();
    }

    async fn wait_until(dev: &Arc<PuffcoDevice>, secs: u64, mut pred: impl FnMut(OpState) -> bool) -> OpState {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            let st = dev.read_state().await.unwrap();
            if pred(st) {
                return st;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("timed out waiting for device state, last {st:?}");
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }

    #[tokio::test]
    async fn proxy_live_target_boost_and_session_end_counters() {
        let dev = open_demo(Family::Proxy).await;
        let mut prof = Profile::default_slot(2);
        prof.temp_f = 480.0;
        prof.duration_s = 30.0;
        dev.write_profile(&prof).await.unwrap();
        dev.start_session(2).await.unwrap();
        wait_until(&dev, 8, |st| st == OpState::Active).await;

        // Live target write (Proxy int tenths-C) reads back as the commanded heater target.
        dev.write_live_target_f(470.0).await.unwrap();
        let cmd = dev.heater_cmd_f().await.unwrap();
        assert!((cmd - 470.0).abs() < 0.4, "proxy live target {cmd}");
        // Curve range floor (350 F) is also encodable and readable.
        dev.write_live_target_f(360.0).await.unwrap();
        let cmd = dev.heater_cmd_f().await.unwrap();
        assert!((cmd - 360.0).abs() < 0.4, "proxy low live target {cmd}");
        let st = dev.read_f("session_target").await.unwrap();
        assert!((st - 360.0).abs() < 0.4, "session target {st}");

        // Boost with a negative temp delta lowers the target by 18 F and reports the override.
        dev.boost(-10.0, 0.0).await.unwrap();
        let cmd = dev.heater_cmd_f().await.unwrap();
        assert!((cmd - 342.0).abs() < 0.6, "after negative boost {cmd}");
        let ov = dev.read_f("temp_override").await.unwrap();
        assert!((ov + 10.0).abs() < 0.05, "temp override {ov}");
        // Time override extends the running session and is reported immediately.
        dev.boost(0.0, 5.0).await.unwrap();
        let tov = dev.read_f("time_override").await.unwrap();
        assert!((tov - 5.0).abs() < 0.05, "time override {tov}");
        assert_eq!(dev.read_state().await.unwrap(), OpState::Active);

        // A large negative time override ends the session on the next device tick.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let cycles_before = dev.read_f("odom_cycles").await.unwrap();
        dev.boost(0.0, -60.0).await.unwrap();
        wait_until(&dev, 3, |st| st == OpState::Idle).await;
        assert!(dev.read_f("elapsed").await.unwrap().abs() < 0.001, "elapsed resets on session end");
        assert!(dev.read_f("total_time").await.unwrap() > 0.3, "total time accumulates");
        let cycles_after = dev.read_f("odom_cycles").await.unwrap();
        assert!((cycles_after - cycles_before - 1.0).abs() < 0.001, "cycles {cycles_before} -> {cycles_after}");
        assert!(dev.read_f("temp_override").await.unwrap().abs() < 0.001, "temp override resets");
        assert!(dev.read_f("time_override").await.unwrap().abs() < 0.001, "time override resets");
        let idle_cmd = dev.heater_cmd_f().await.unwrap();
        // Idle target is 0 C, which reads as 32 F.
        assert!((idle_cmd - 32.0).abs() < 0.01, "heater off in idle, got {idle_cmd}");
        assert!((dev.read_f("session_target").await.unwrap() - 360.0).abs() < 0.4);
    }

    #[tokio::test]
    async fn proxy_profile_write_cancels_live_session_but_boost_and_target_do_not() {
        let dev = open_demo(Family::Proxy).await;
        dev.start_session(1).await.unwrap();
        wait_until(&dev, 4, |st| st == OpState::Preheat).await;
        // The Proxy quirk: rewriting any /u/app/hc/ leaf while heating cancels the session.
        dev.write_leaf_raw(0, "name", b"Touched").await.unwrap();
        wait_until(&dev, 2, |st| st == OpState::Idle).await;
        assert!(dev.read_f("elapsed").await.unwrap().abs() < 0.001);

        // Restart and prove the curve driver's writes are safe mid-session.
        dev.select_slot(1).await.unwrap();
        dev.start_session(1).await.unwrap();
        wait_until(&dev, 8, |st| st == OpState::Active).await;
        dev.write_live_target_f(465.0).await.unwrap();
        dev.boost(5.0, 3.0).await.unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(
            dev.read_state().await.unwrap(),
            OpState::Active,
            "live target and boost writes must not cancel a Proxy session"
        );
        let cmd = dev.heater_cmd_f().await.unwrap();
        assert!((cmd - 474.0).abs() < 0.5, "465 F + 5 C (9 F) = 474 F, got {cmd}");
        assert!((dev.read_f("time_override").await.unwrap() - 3.0).abs() < 0.05);
        dev.stop_session().await.unwrap();
        assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
    }

    async fn scratch_profile_round_trip(family: Family) {
        let dev = open_demo(family).await;
        let before = dev.read_profile(3).await.unwrap();
        assert_eq!(before.name, "Cloud Machine");
        // Same leaf sequence the curve governor uses for its scratch slot, starting below 400 F.
        let initial_f = 365.0;
        let duration = 15.0;
        let color = Rgb { r: 255, g: 107, b: 44, anim: ANIM_CIRCLING };
        dev.write_leaf_raw(3, "name", b"Dewpoint Curve").await.unwrap();
        dev.write_leaf_f(3, "temp", initial_f).await.unwrap();
        dev.write_leaf_f(3, "time", duration).await.unwrap();
        let color = if family == Family::Proxy { Rgb::steady(color.r, color.g, color.b) } else { color };
        let raw = dev.read_leaf_raw(3, "colr").await.unwrap();
        let raw = if family == Family::Proxy { dev.encode_profile_color_for(&raw, &color).unwrap() } else { encode_rgb_for(family, &color) };
        dev.write_leaf_raw(3, "colr", &raw).await.unwrap();
        dev.write_leaf_f(3, "btmp", 10.0).await.unwrap();
        dev.write_leaf_f(3, "btim", 15.0).await.unwrap();
        dev.write_leaf_f(3, "intn", 0.5).await.unwrap();
        let scratch = dev.read_profile(3).await.unwrap();
        assert_eq!(scratch.name, "Dewpoint Curve");
        assert!((scratch.temp_f - initial_f).abs() < 0.3, "{family:?} temp {}", scratch.temp_f);
        assert!((scratch.duration_s - duration).abs() < 0.02, "{family:?} duration {}", scratch.duration_s);
        assert_eq!(scratch.color.anim, color.anim);
        assert!((scratch.boost_temp_f - 10.0).abs() < 0.6, "{family:?} btmp {}", scratch.boost_temp_f);
        assert!((scratch.boost_time_s - 15.0).abs() < 0.02);
        assert!((scratch.intensity - 0.5).abs() < 0.02);

        dev.select_slot(3).await.unwrap();
        dev.start_session(3).await.unwrap();
        wait_until(&dev, 8, |st| st == OpState::Active).await;
        let target = dev.read_f("session_target").await.unwrap();
        assert!((target - initial_f).abs() < 0.3, "{family:?} target {target}");
        dev.write_live_target_f(365.0).await.unwrap();
        assert!((dev.heater_cmd_f().await.unwrap() - 365.0).abs() < 0.4, "{family:?} live target");
        dev.stop_session().await.unwrap();

        // Raw vault restore puts the original slot 3 profile back.
        let name_raw = before.name.clone().into_bytes();
        dev.write_leaf_raw(3, "name", &name_raw).await.unwrap();
        dev.write_leaf_f(3, "temp", before.temp_f).await.unwrap();
        dev.write_leaf_f(3, "time", before.duration_s).await.unwrap();
        let restored = dev.read_profile(3).await.unwrap();
        assert_eq!(restored.name, "Cloud Machine");
        assert!((restored.temp_f - before.temp_f).abs() < 0.3);
        assert!((restored.duration_s - before.duration_s).abs() < 0.02);
    }

    #[tokio::test]
    async fn curve_scratch_profile_round_trips_on_peak_and_proxy() {
        scratch_profile_round_trip(Family::Peak).await;
        scratch_profile_round_trip(Family::Proxy).await;
    }
}
