use crate::error::CoreError;
use crate::fields::{Family, Kind};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum Value {
    F(f64),
    I(i64),
    S(String),
    B(Vec<u8>),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::F(v) => Some(*v),
            Value::I(v) => Some(*v as f64),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::I(v) => Some(*v),
            Value::F(v) => Some(*v as i64),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::S(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::B(b) => Some(b),
            _ => None,
        }
    }
}

pub fn c_to_f(c: f64) -> f64 {
    c * 9.0 / 5.0 + 32.0
}

pub fn f_to_c(f: f64) -> f64 {
    (f - 32.0) * 5.0 / 9.0
}

pub fn read_f32(b: &[u8]) -> Option<f32> {
    if b.len() < 4 {
        return None;
    }
    let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    if v.is_finite() {
        Some(v)
    } else {
        None
    }
}

pub fn read_i32(b: &[u8]) -> Option<i32> {
    if b.len() < 4 {
        return None;
    }
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn read_u32(b: &[u8]) -> Option<u32> {
    if b.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn need4(b: &[u8]) -> Result<[u8; 4], CoreError> {
    if b.len() < 4 {
        return Err(CoreError::Protocol(format!("expected 4 bytes, got {}", b.len())));
    }
    Ok([b[0], b[1], b[2], b[3]])
}

/// Decode a temperature in Celsius from raw device bytes, tolerant of float °C or int tenths °C.
pub fn decode_temp_c_auto(b: &[u8]) -> Option<f64> {
    if b.len() < 4 {
        return None;
    }
    let f = read_f32(b)? as f64;
    // Tiny subnormals are the integer encoding being misread as a float.
    if f.abs() >= 0.01 && (-90.0..=560.0).contains(&f) {
        return Some(f);
    }
    let i = read_i32(b)? as f64;
    if (-900.0..=5600.0).contains(&i) {
        return Some(i / 10.0);
    }
    None
}

pub fn encode_temp_c(c: f64, family: Family) -> Vec<u8> {
    match family {
        Family::Peak => (c as f32).to_le_bytes().to_vec(),
        Family::Proxy => ((c * 10.0).round() as i32).to_le_bytes().to_vec(),
    }
}

pub fn decode_temp_f(b: &[u8], family: Family) -> Option<f64> {
    let c = match family {
        Family::Peak => {
            let v = read_f32(b)? as f64;
            if v.abs() < 0.01 || !(-90.0..=560.0).contains(&v) {
                return None;
            }
            v
        }
        Family::Proxy => {
            let v = read_i32(b)? as f64 / 10.0;
            if !(-90.0..=560.0).contains(&v) {
                return None;
            }
            v
        }
    };
    Some(c_to_f(c))
}

pub fn decode_percent(b: &[u8], family: Family) -> Option<f64> {
    match family {
        Family::Peak => {
            if b.len() == 1 {
                return Some(b[0] as f64);
            }
            let f = read_f32(b)? as f64;
            if f.is_finite() && f > 0.0 && f <= 1.0 {
                Some(f * 100.0)
            } else if f.is_finite() && f > 1.0 && f <= 100.5 {
                Some(f.min(100.0))
            } else if let Some(i) = read_i32(b) {
                let iv = i as f64;
                if (0.0..=100.0).contains(&iv) {
                    Some(iv)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Family::Proxy => {
            if b.len() == 1 {
                return Some(b[0] as f64);
            }
            let i = read_i32(b)? as f64;
            Some((i / 100.0).clamp(0.0, 100.0))
        }
    }
}

pub fn decode_seconds(b: &[u8], div: f32) -> Option<f64> {
    if div <= 0.0 {
        read_f32(b).map(|v| v as f64)
    } else {
        read_i32(b).map(|v| v as f64 / div as f64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub anim: u8,
}

impl Default for Rgb {
    fn default() -> Self {
        Rgb { r: 196, g: 130, b: 255, anim: 1 }
    }
}

impl Rgb {
    pub const fn steady(r: u8, g: u8, b: u8) -> Self {
        Rgb { r, g, b, anim: ANIM_STEADY }
    }
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        if s.len() < 6 {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(Rgb { r, g, b, anim: ANIM_STEADY })
    }
}

pub const ANIM_PRESERVE: u8 = 0;
pub const ANIM_STEADY: u8 = 1;
pub const ANIM_BREATHING: u8 = 5;
pub const ANIM_RISING: u8 = 6;
pub const ANIM_CIRCLING: u8 = 7;
pub const ANIM_CIRCLING_SLOW: u8 = 21;

pub fn anim_name(anim: u8) -> &'static str {
    match anim {
        ANIM_STEADY => "Steady",
        ANIM_BREATHING => "Breathing",
        ANIM_RISING => "Rising",
        ANIM_CIRCLING => "Circling",
        ANIM_CIRCLING_SLOW => "Circling slow",
        _ => "Preserve",
    }
}

/// Tolerant RGB decoder: newer Peak Pro firmware stores colours as a CBOR map
/// ({"lamp":{"name":"solid","param":{"color": h'RRGGBB'}}}), while Proxy and the virtual
/// device use the compact 8-byte [r,g,b,0,anim,0,0,0] form.
pub fn decode_rgb(b: &[u8]) -> Rgb {
    if let Some(c) = decode_color_cbor(b) {
        return c;
    }
    if has_lamp_header(b) { return Rgb::default() }
    if b.len() >= 5 {
        Rgb { r: b[0], g: b[1], b: b[2], anim: if b[4] == 0 { ANIM_STEADY } else { b[4] } }
    } else if b.len() >= 3 {
        Rgb { r: b[0], g: b[1], b: b[2], anim: ANIM_STEADY }
    } else {
        Rgb::default()
    }
}

pub fn encode_rgb(c: &Rgb) -> Vec<u8> {
    vec![c.r, c.g, c.b, 0, c.anim, 0, 0, 0]
}

/// Encode a colour in the wire format the given device family expects.
pub fn encode_rgb_for(family: Family, c: &Rgb) -> Vec<u8> {
    match family {
        Family::Peak => encode_color_cbor(c),
        Family::Proxy => encode_rgb(c),
    }
}

fn anim_wire_name(anim: u8) -> &'static str {
    match anim {
        ANIM_BREATHING => "breathing",
        ANIM_RISING => "rising",
        ANIM_CIRCLING => "circling",
        ANIM_CIRCLING_SLOW => "circlingSlow",
        _ => "solid",
    }
}

fn anim_from_wire_name(name: &str) -> u8 {
    match name.to_ascii_lowercase().as_str() {
        "breathing" | "breath" => ANIM_BREATHING,
        "rising" | "rise" => ANIM_RISING,
        "circling" | "circle" => ANIM_CIRCLING,
        "circlingslow" | "circling_slow" => ANIM_CIRCLING_SLOW,
        _ => ANIM_STEADY,
    }
}

pub(crate) fn encode_mood(m: &crate::lantern::Mood) -> Vec<u8> {
    fn uint(out: &mut Vec<u8>, n: u32) {
        match n {
            0..=23 => out.push(n as u8),
            24..=255 => out.extend([0x18, n as u8]),
            256..=65535 => {
                out.push(0x19);
                out.extend((n as u16).to_be_bytes());
            }
            _ => {
                out.push(0x1a);
                out.extend(n.to_be_bytes());
            }
        }
    }
    let mut out = b"\xa2dlamp\xa2dnamehpikaled2eparam\xa8".to_vec();
    for (key, value) in [
        ("bright", 255), ("speed", m.speed), ("anim", m.anim),
        ("plNum", m.phase.0), ("plDenom", m.phase.1),
    ] {
        out.push(0x60 + key.len() as u8);
        out.extend(key.as_bytes());
        uint(&mut out, value.into());
    }
    out.extend(b"foffset\x94");
    for offset in m.offsets { uint(&mut out, offset); }
    out.extend(b"ecolor\x58\x60");
    out.extend(m.colors);
    out.extend(b"hcolorLen");
    uint(&mut out, m.len.into());
    out.extend(b"dmeta");
    if m.len == 0 {
        out.extend(b"\xa2dnamejParty Modectag\x78\x21pikaled2-classic-disco-mood-light");
    } else {
        let count = if m.len == 32 { 1 } else { m.len / 5 };
        out.extend(b"\xa1juserColors");
        out.push(0x80 + count);
        for stop in m.colors.chunks(15).take(count as usize) {
            out.push(0x43);
            out.extend(&stop[..3]);
        }
    }
    out
}

pub(crate) fn has_lamp_header(data: &[u8]) -> bool {
    matches!(data.first(), Some(0xa1..=0xb7)) && data[1..].starts_with(b"dlamp\xa2")
}

/// CBOR colour object used by newer Peak Pro firmware.
pub fn encode_color_cbor(c: &Rgb) -> Vec<u8> {
    let name = anim_wire_name(c.anim);
    let mut out = Vec::with_capacity(40);
    out.push(0xa1);
    out.extend_from_slice(&[0x64, b'l', b'a', b'm', b'p']);
    out.push(0xa2);
    out.extend_from_slice(&[0x64, b'n', b'a', b'm', b'e']);
    if name.len() <= 23 {
        out.push(0x60 | name.len() as u8);
    } else {
        out.push(0x78);
        out.push(name.len() as u8);
    }
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&[0x65, b'p', b'a', b'r', b'a', b'm']);
    out.push(0xa1);
    out.extend_from_slice(&[0x65, b'c', b'o', b'l', b'o', b'r']);
    out.extend_from_slice(&[0x43, c.r, c.g, c.b]);
    out
}

#[derive(Debug, Clone)]
enum Cbor {
    U(u64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Other,
}

fn cbor_read(b: &[u8], pos: &mut usize, depth: u8) -> Option<Cbor> {
    cbor_read_mode(b,pos,depth,false)
}
fn cbor_read_mode(b:&[u8],pos:&mut usize,depth:u8,strict:bool)->Option<Cbor>{
    if depth > 12 { return None }
    let head = *b.get(*pos)?;
    *pos += 1;
    let major = head >> 5;
    let ai = head & 0x1f;
    let len: u64 = match ai {
        0..=23 => ai as u64,
        24 => { let v = *b.get(*pos)? as u64; *pos += 1; v }
        25 => { let v = u16::from_be_bytes([*b.get(*pos)?, *b.get(*pos + 1)?]) as u64; *pos += 2; v }
        26 => { let v = u32::from_be_bytes([*b.get(*pos)?, *b.get(*pos + 1)?, *b.get(*pos + 2)?, *b.get(*pos + 3)?]) as u64; *pos += 4; v }
        27 => {
            let mut a = [0u8; 8];
            for x in a.iter_mut() { *x = *b.get(*pos)?; *pos += 1; }
            u64::from_be_bytes(a)
        }
        _ => return None,
    };
    match major {
        0 => Some(Cbor::U(len)),
        1 => Some(Cbor::U(0)),
        2 | 3 => {
            let l = usize::try_from(len).ok()?;
            if l > b.len().saturating_sub(*pos) { return None; }
            let slice = &b[*pos..*pos + l];
            *pos += l;
            if major == 2 { Some(Cbor::Bytes(slice.to_vec())) } else if strict { Some(Cbor::Text(std::str::from_utf8(slice).ok()?.to_string())) } else { Some(Cbor::Text(String::from_utf8_lossy(slice).to_string())) }
        }
        4 => {
            let mut items = Vec::new();
            let count=if strict { if len>b.len().saturating_sub(*pos) as u64{return None;} len }else{len.min(64)};
            for _ in 0..count { items.push(cbor_read_mode(b,pos,depth+1,strict)?); }
            Some(Cbor::Array(items))
        }
        5 => {
            let mut items = Vec::new();
            let count=if strict { if len>(b.len().saturating_sub(*pos)/2) as u64{return None;} len }else{len.min(64)};
            for _ in 0..count {
                let k = cbor_read_mode(b,pos,depth+1,strict)?;
                let v = cbor_read_mode(b,pos,depth+1,strict)?;
                items.push((k, v));
            }
            Some(Cbor::Map(items))
        }
        7 => Some(Cbor::Other),
        _ if strict => None,
        _ => Some(Cbor::Other),
    }
}

fn cbor_get<'a>(m: &'a [(Cbor, Cbor)], key: &str) -> Option<&'a Cbor> {
    m.iter().find_map(|(k, v)| match k { Cbor::Text(t) if t == key => Some(v), _ => None })
}

/// For a recognized lamp wire header, require the entire bounded CBOR map.
/// This does not interpret an unknown mood or change its raw bytes.
pub(crate) fn complete_profile_lamp_if_recognized(b:&[u8])->bool {
    if !has_lamp_header(b) {return true;}
    let mut pos=0;
    matches!(cbor_read_mode(b,&mut pos,0,true),Some(Cbor::Map(_))) && pos==b.len()
}

/// Parse a CBOR colour map. Returns None when the bytes are not a CBOR map.
pub fn decode_color_cbor(b: &[u8]) -> Option<Rgb> {
    if b.is_empty() {
        return None;
    }
    let major = b[0] >> 5;
    if major != 5 {
        return None;
    }
    let mut pos = 0usize;
    let Cbor::Map(top) = cbor_read(b, &mut pos, 0)? else { return None };
    let lamp = cbor_get(&top, "lamp")?;
    let Cbor::Map(lamp) = lamp else { return None };
    let name = match cbor_get(lamp, "name") {
        Some(Cbor::Text(t)) => anim_from_wire_name(t),
        _ => ANIM_STEADY,
    };
    let param = cbor_get(lamp, "param")?;
    let Cbor::Map(param) = param else { return None };
    let name = match cbor_get(param, "anim") {
        Some(Cbor::U(v)) => u8::try_from(*v).ok()?,
        _ => name,
    };
    let color = cbor_get(param, "color")?;
    match color {
        Cbor::Bytes(bytes) if bytes.len() >= 3 => Some(Rgb { r: bytes[0], g: bytes[1], b: bytes[2], anim: name }),
        Cbor::Array(items) if items.len() >= 3 => {
            let ch = |c: &Cbor| match c { Cbor::U(v) => (*v).min(255) as u8, _ => 0 };
            Some(Rgb { r: ch(&items[0]), g: ch(&items[1]), b: ch(&items[2]), anim: name })
        }
        _ => None,
    }
}

/// Strict classification used for flash writes, unlike the tolerant display decoder.
/// Never mistake a palette table (including a CBOR pikaled2) for simple RGB.
pub(crate) fn profile_lighting_format(b: &[u8]) -> (crate::profile::ProfileLightingFormat, Option<Rgb>) {
    use crate::profile::ProfileLightingFormat::*;
    let known_anim = |a| matches!(a, ANIM_STEADY | ANIM_BREATHING | ANIM_RISING | ANIM_CIRCLING | ANIM_CIRCLING_SLOW);
    if b.len() == 8 && b[3] == 0 && b[5..] == [0, 0, 0] && known_anim(b[4]) {
        return (Compact, Some(decode_rgb(b)));
    }
    let mut pos = 0;
    if let Some(Cbor::Map(top)) = cbor_read(b, &mut pos, 0) {
        if pos == b.len() {
            if let Some(Cbor::Map(lamp)) = cbor_get(&top, "lamp") {
                if let (Some(Cbor::Text(name)), Some(Cbor::Map(param))) =
                    (cbor_get(lamp, "name"), cbor_get(lamp, "param")) {
                    if name == "pikaled2" && matches!(cbor_get(param, "color"), Some(Cbor::Bytes(v)) if v.len() == 96)
                        && matches!(cbor_get(param, "offset"), Some(Cbor::Array(v)) if v.len() == 20)
                        && ["bright", "speed", "anim", "plNum", "plDenom", "colorLen"].iter().all(|k| matches!(cbor_get(param, k), Some(Cbor::U(_)))) {
                        return (CborMood, decode_color_cbor(b));
                    }
                    if top.len() == 1 && lamp.len() == 2 && param.len() == 1
                        && matches!(name.as_str(), "solid" | "breathing" | "rising" | "circling" | "circlingSlow")
                        && matches!(cbor_get(param, "color"), Some(Cbor::Bytes(v)) if v.len() == 3) {
                        return (CborColor, decode_color_cbor(b));
                    }
                }
            }
        }
    }
    (Opaque, None)
}

fn decode_mac(b: &[u8]) -> String {
    if b.len() >= 6 {
        let mut s = String::new();
        for (i, byte) in b[..6].iter().rev().enumerate() {
            if i > 0 { s.push(':'); }
            s.push_str(&format!("{byte:02X}"));
        }
        s
    } else {
        String::from_utf8_lossy(b).trim_end_matches('\0').to_string()
    }
}

fn encode_mac(s: &str) -> Option<Vec<u8>> {
    let parts: Vec<u8> = s.split(':').filter_map(|p| u8::from_str_radix(p.trim(), 16).ok()).collect();
    if parts.len() != 6 {
        return None;
    }
    Some(parts.into_iter().rev().collect())
}

/// Animation step for lantern effects: payload 8 bytes.
pub fn encode_lantern_frame(c: &Rgb) -> Vec<u8> {
    encode_rgb(c)
}

pub fn decode(kind: Kind, family: Family, raw: &[u8]) -> Result<Value, CoreError> {
    let v = match kind {
        Kind::F32 { div } => {
            let f = read_f32(raw).ok_or_else(|| CoreError::Protocol("bad f32".into()))? as f64;
            Value::F(if div > 0.0 { f / div as f64 } else { f })
        }
        Kind::I32 { div } => {
            let i = read_i32(raw).ok_or_else(|| CoreError::Protocol("bad i32".into()))? as f64;
            Value::F(if div > 0.0 { i / div as f64 } else { i })
        }
        Kind::U32 { div } => {
            let i = read_u32(raw).ok_or_else(|| CoreError::Protocol("bad u32".into()))? as f64;
            Value::F(if div > 0.0 { i / div as f64 } else { i })
        }
        Kind::U16 => {
            if raw.len() < 2 {
                return Err(CoreError::Protocol("bad u16".into()));
            }
            Value::I(u16::from_le_bytes([raw[0], raw[1]]) as i64)
        }
        Kind::U8 => Value::I(*raw.first().ok_or_else(|| CoreError::Protocol("bad u8".into()))? as i64),
        Kind::I8 => Value::I(*raw.first().ok_or_else(|| CoreError::Protocol("bad i8".into()))? as i8 as i64),
        Kind::TempF => Value::F(decode_temp_f(raw, family).ok_or_else(|| CoreError::Protocol("bad temp".into()))?),
        Kind::Seconds { div } => Value::F(decode_seconds(raw, div).ok_or_else(|| CoreError::Protocol("bad seconds".into()))?),
        Kind::Percent => Value::F(decode_percent(raw, family).ok_or_else(|| CoreError::Protocol("bad percent".into()))?),
        Kind::TempDelta { div } => {
            let c = match family {
                Family::Peak => read_f32(raw).map(|v| v as f64).unwrap_or(0.0),
                Family::Proxy => read_i32(raw).map(|v| v as f64 / if div > 0.0 { div as f64 } else { 10.0 }).unwrap_or(0.0),
            };
            Value::F(c * 9.0 / 5.0)
        }
        Kind::Intensity { div } => {
            let v = match family {
                Family::Peak => read_f32(raw).map(|v| v as f64).unwrap_or(0.0),
                Family::Proxy => read_i32(raw).map(|v| v as f64 / if div > 0.0 { div as f64 } else { 1.0 }).unwrap_or(0.0),
            };
            Value::F(v)
        }
        Kind::Str => {
            let s = String::from_utf8_lossy(raw);
            Value::S(s.trim_end_matches('\0').to_string())
        }
        Kind::Mac => Value::S(decode_mac(raw)),
        Kind::Bytes => Value::B(raw.to_vec()),
        Kind::Rgb => {
            let c = if has_lamp_header(raw) {
                decode_color_cbor(raw).ok_or_else(|| CoreError::Protocol("Incomplete lamp color".into()))?
            } else {
                decode_rgb(raw)
            };
            Value::B(encode_rgb(&c))
        }
    };
    Ok(v)
}

pub fn encode(kind: Kind, family: Family, value: &Value) -> Result<Vec<u8>, CoreError> {
    let num = value
        .as_f64()
        .ok_or_else(|| CoreError::Invalid("expected a number".into()))?;
    let out = match kind {
        Kind::F32 { div } => {
            let f = if div > 0.0 { num * div as f64 } else { num };
            (f as f32).to_le_bytes().to_vec()
        }
        Kind::I32 { div } => {
            let i = if div > 0.0 { (num * div as f64).round() as i32 } else { num.round() as i32 };
            i.to_le_bytes().to_vec()
        }
        Kind::U32 { div } => {
            let i = if div > 0.0 { (num * div as f64).round().max(0.0) as u32 } else { num.round().max(0.0) as u32 };
            i.to_le_bytes().to_vec()
        }
        Kind::U16 => {
            let i = num.round().clamp(0.0, u16::MAX as f64) as u16;
            i.to_le_bytes().to_vec()
        }
        Kind::U8 => vec![num.round().clamp(0.0, 255.0) as u8],
        Kind::I8 => vec![(num.round().clamp(-128.0, 127.0) as i8) as u8],
        Kind::TempF => encode_temp_c(f_to_c(num), family),
        Kind::Seconds { div } => {
            if div <= 0.0 {
                (num as f32).to_le_bytes().to_vec()
            } else {
                ((num * div as f64).round() as i32).to_le_bytes().to_vec()
            }
        }
        Kind::Percent => match family {
            Family::Peak => ((num / 100.0) as f32).to_le_bytes().to_vec(),
            Family::Proxy => ((num * 100.0).round() as i32).to_le_bytes().to_vec(),
        },
        Kind::TempDelta { div } => {
            let c = num * 5.0 / 9.0;
            match family {
                Family::Peak => (c as f32).to_le_bytes().to_vec(),
                Family::Proxy => ((c * if div > 0.0 { div as f64 } else { 10.0 }).round() as i32).to_le_bytes().to_vec(),
            }
        }
        Kind::Intensity { div } => match family {
            Family::Peak => (num as f32).to_le_bytes().to_vec(),
            Family::Proxy => ((num * if div > 0.0 { div as f64 } else { 1.0 }).round() as i32).to_le_bytes().to_vec(),
        },
        Kind::Str => {
            let s = value.as_str().ok_or_else(|| CoreError::Invalid("expected a string".into()))?;
            s.as_bytes().to_vec()
        }
        Kind::Mac => {
            let s = value.as_str().ok_or_else(|| CoreError::Invalid("expected a MAC string".into()))?;
            encode_mac(s).ok_or_else(|| CoreError::Invalid("MAC must look like AA:BB:CC:DD:EE:FF".into()))?
        }
        Kind::Bytes => value
            .as_bytes()
            .ok_or_else(|| CoreError::Invalid("expected bytes".into()))?
            .to_vec(),
        Kind::Rgb => {
            let raw = value.as_bytes().ok_or_else(|| CoreError::Invalid("expected bytes".into()))?;
            let c = decode_rgb(raw);
            encode_rgb_for(family, &c)
        }
    };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_codecs_per_family() {
        let peak = encode_temp_c(250.0, Family::Peak);
        assert_eq!(peak.len(), 4);
        assert!((decode_temp_f(&peak, Family::Peak).unwrap() - 482.0).abs() < 0.01);
        let proxy = encode_temp_c(250.0, Family::Proxy);
        assert_eq!(proxy, 2500i32.to_le_bytes().to_vec());
        assert!((decode_temp_f(&proxy, Family::Proxy).unwrap() - 482.0).abs() < 0.01);
        assert_eq!(decode_temp_c_auto(&peak).unwrap(), 250.0);
        assert_eq!(decode_temp_c_auto(&proxy).unwrap(), 250.0);
    }

    #[test]
    fn percent_codecs() {
        assert!((decode_percent(&0.86f32.to_le_bytes(), Family::Peak).unwrap() - 86.0).abs() < 0.01);
        assert!((decode_percent(&8600i32.to_le_bytes(), Family::Proxy).unwrap() - 86.0).abs() < 0.1);
        assert!((decode_percent(&[86u8], Family::Peak).unwrap() - 86.0).abs() < 0.01);
    }

    #[test]
    fn rgb_codec() {
        let c = Rgb { r: 10, g: 20, b: 30, anim: ANIM_CIRCLING };
        let b = encode_rgb(&c);
        assert_eq!(b, vec![10, 20, 30, 0, 7, 0, 0, 0]);
        assert_eq!(decode_rgb(&b), c);
        assert_eq!(Rgb::from_hex("#ff6b2c").unwrap().r, 255);
    }

    #[test]
    fn temp_delta_accepts_i64_from_json() {
        // JSON numbers without fraction deserialize as I; make sure encode handles it.
        let v = Value::I(10);
        let b = encode(Kind::TempDelta { div: 10.0 }, Family::Proxy, &v).unwrap();
        let back = decode(Kind::TempDelta { div: 10.0 }, Family::Proxy, &b).unwrap();
        assert!((back.as_f64().unwrap() - 10.0).abs() < 0.15);
    }
}

#[cfg(test)]
mod wire_tests {
    use super::*;

    #[test]
    fn cbor_color_roundtrip_and_real_bytes() {
        let real = [
            0xa1, 0x64, b'l', b'a', b'm', b'p', 0xa2, 0x64, b'n', b'a', b'm', b'e', 0x65, b's', b'o', b'l', b'i', b'd', 0x65, b'p', b'a', b'r',
            b'a', b'm', 0xa1, 0x65, b'c', b'o', b'l', b'o', b'r', 0x43, 0xff, 0xff, 0xff,
        ];
        let c = decode_rgb(&real);
        assert_eq!((c.r, c.g, c.b, c.anim), (255, 255, 255, ANIM_STEADY));
        assert_eq!(encode_rgb_for(Family::Peak, &c), real.to_vec());
        let proxy = encode_rgb_for(Family::Proxy, &c);
        assert_eq!(proxy.len(), 8);
        assert_eq!((proxy[0], proxy[4]), (255, ANIM_STEADY));
        let breathing = Rgb { r: 10, g: 20, b: 30, anim: ANIM_BREATHING };
        let back = decode_rgb(&encode_color_cbor(&breathing));
        assert_eq!(back, breathing);
        // Plain 8-byte frames still decode.
        assert_eq!(decode_rgb(&[1, 2, 3, 0, 5, 0, 0, 0]), Rgb { r: 1, g: 2, b: 3, anim: 5 });
    }

    #[test]
    fn mood_cbor_uses_projector_numbers_and_rgb_bytes() {
        use crate::lantern::{mood, LanternKind, LedParams};
        let p = LedParams::default();
        let b = Rgb::steady(11, 22, 33);
        let bytes = encode_mood(&mood(LanternKind::Disco, b, &p).unwrap());
        assert!(bytes.starts_with(b"\xa2dlamp\xa2dnamehpikaled2eparam\xa8fbright\x18\xffespeed\x18\x20danim\x01eplNum\x00gplDenom\x00foffset\x94\x1a\x00\x01\x80\x00"));
        assert!(bytes.ends_with(b"pikaled2-classic-disco-mood-light"));
        assert!(decode(Kind::Rgb, Family::Peak, &bytes[..64]).is_err());
        let mut pos = 0;
        let Cbor::Map(root) = cbor_read(&bytes, &mut pos, 0).unwrap() else { panic!("lamp map") };
        assert_eq!(pos, bytes.len());
        let Some(Cbor::Map(meta)) = cbor_get(&root, "meta") else { panic!("party metadata") };
        assert!(matches!(cbor_get(meta, "name"), Some(Cbor::Text(name)) if name == "Party Mode"));
        let spin = encode_mood(&mood(LanternKind::Meteor, b, &p).unwrap());
        assert_eq!(decode_color_cbor(&spin), Some(Rgb { anim: ANIM_CIRCLING, ..b }));
        let breath = encode_mood(&mood(LanternKind::Breathing, b, &p).unwrap());
        assert_eq!(decode_color_cbor(&breath), Some(Rgb { anim: ANIM_BREATHING, ..b }));
    }

    #[test]
    fn mac_codec_and_firmware_percent_values() {
        let raw = [0x8c, 0x05, 0x51, 0x4e, 0xad, 0xf0];
        assert_eq!(decode_mac(&raw), "F0:AD:4E:51:05:8C");
        assert_eq!(encode_mac("F0:AD:4E:51:05:8C").unwrap(), raw.to_vec());
        let soc = 2.7254f32.to_le_bytes();
        assert!((decode_percent(&soc, Family::Peak).unwrap() - 2.7254).abs() < 0.01);
        let frac = 0.86f32.to_le_bytes();
        assert!((decode_percent(&frac, Family::Peak).unwrap() - 86.0).abs() < 0.01);
    }
}

#[cfg(test)]
mod scoped_lamp_wire_tests {
    use super::*;
    #[test]fn declared_container_count_cannot_be_silently_truncated(){
        // a1 64'lamp' a2 64'name' 65'other' 65'param' 98 41 (65 items), only 64 present
        let mut lamp=b"\xa1dlamp\xa2dnameeothereparam\x98\x41".to_vec();
        lamp.extend(std::iter::repeat(0u8).take(64));
        assert!(!complete_profile_lamp_if_recognized(&lamp));
        lamp.push(0);
        assert!(complete_profile_lamp_if_recognized(&lamp));
    }
}
