use crate::error::CoreError;
use crate::fields::{Family, Kind, SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F};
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

/// Exact relative-control wire values from the two official registries.
/// Validate both requests before either register can be written. The bounds
/// match the existing Host's maximum individual adjustment.
pub(crate) fn relative_override_wire(family: Family, temp_c: f64, time_s: f64)
    -> Result<([u8; 4], [u8; 4]), CoreError>
{
    if !temp_c.is_finite() || !time_s.is_finite()
        || temp_c.abs() > 60.0 * 5.0 / 9.0 || time_s.abs() > 120.0
    {
        return Err(CoreError::Invalid("Relative control outside supported bounds".into()));
    }
    absolute_override_wire(family, temp_c, time_s)
}

/// Overrides are cumulative, not incremental commands. A previously
/// accumulated value may span the permitted temperature range; validate
/// before serializing the exact family-specific register values.
pub(crate) fn absolute_override_wire(family: Family, temp_c: f64, time_s: f64)
    -> Result<([u8;4], [u8;4]), CoreError>
{
    if !temp_c.is_finite() || !time_s.is_finite()
        || temp_c.abs() > (SAFE_TEMP_MAX_F - SAFE_TEMP_MIN_F) * 5.0 / 9.0
        || time_s.abs() > 120.0
    {
        return Err(CoreError::Invalid("Cumulative override outside supported bounds".into()));
    }
    Ok(match family {
        Family::Peak => ((temp_c as f32).to_le_bytes(), (time_s as f32).to_le_bytes()),
        Family::Proxy => (((temp_c * 10.0).round() as i32).to_le_bytes(),
            ((time_s * 200.0).round() as i32).to_le_bytes()),
    })
}

pub(crate) fn quantized_relative_override(family: Family, temp_c: f64, time_s: f64)
    -> Result<(f64, f64), CoreError>
{
    let (t, s) = relative_override_wire(family, temp_c, time_s)?;
    Ok(match family {
        Family::Peak => (f32::from_le_bytes(t) as f64, f32::from_le_bytes(s) as f64),
        Family::Proxy => (i32::from_le_bytes(t) as f64 / 10.0, i32::from_le_bytes(s) as f64 / 200.0),
    })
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

/// Toad LED brightness is signed int32 at 256 units per full-scale 1.0.
/// Map the UI's full 0..255 byte scale without losing the 100% endpoint.
pub(crate) fn encode_proxy_brightness(level: u8) -> [u8; 4] {
    ((u32::from(level) * 256 + 127) / 255).to_le_bytes()
}

pub(crate) fn decode_proxy_brightness(raw: &[u8]) -> Option<u8> {
    let n = i32::from_le_bytes(raw.try_into().ok()?);
    if !(0..=256).contains(&n) { return None; }
    Some(((n * 255 + 128) / 256) as u8)
}

/// Toad LED3 single-color no-animation projector, independently derived from
/// the official Toad projector and numeric-key/scale serialization tables.
/// The speed is 64 * 16, phase (0,1), twelve zero offsets, a three-byte RGB
/// buffer and colorLen=32. Never substitute Peak's textual CBOR or V2 RGB.
pub(crate) fn encode_toad_steady(c: &Rgb) -> Vec<u8> {
    let mut out = vec![
        0xa1, 0, 0xa2, 0, 0, 1, 0xa8,
        0, 0x18, 255, 1, 0x19, 4, 0, 2, 1, 3, 0, 4, 1, 5, 0x8c,
    ];
    out.extend([0; 12]);
    out.extend([6, 0x43, c.r, c.g, c.b, 7, 0x18, 32]);
    out
}

/// Toad's documented twelve-element projector geometry. The supplied color
/// table is Dewpoint's own generated waveform, not a Peak geometry transplant.
fn toad_effect_offsets(kind: crate::lantern::LanternKind, mood: &crate::lantern::Mood) -> Option<[u32; 12]> {
    use crate::lantern::LanternKind::*;
    match kind {
        Static => Some([0; 12]),
        Rainbow | Aurora | Flicker | Campfire | Pulse | Tide => Some([0; 12]), // official Fade topology
        Meteor if mood.anim == ANIM_CIRCLING => Some([0; 12]), // official Spin topology
        Disco if mood.len != 0 && mood.len % 5 == 0 && (2..=6).contains(&(mood.len / 5)) => {
            let n = u32::from(mood.len / 5);
            Some([18773,17067,15360,13653,11947,10240,8533,6827,5120,3413,1707,0].map(|v| v * n))
        }
        Waterfall => Some([5973,10240,14507,18087,20480,18087,14507,10240,5973,2393,0,2393]),
        _ => None, // undocumented native shapes remain desktop-only
    }
}

pub(crate) fn encode_toad_mood(kind: crate::lantern::LanternKind, mood: &crate::lantern::Mood) -> Option<Vec<u8>> {
    use crate::lantern::LanternKind;
    let offsets = toad_effect_offsets(kind, mood)?;
    if kind == LanternKind::Static {
        return Some(encode_toad_steady(&Rgb::steady(mood.colors[0], mood.colors[1], mood.colors[2])));
    }
    if !(1..=32).contains(&mood.len) || !matches!(mood.anim, ANIM_STEADY | ANIM_CIRCLING) {
        return None;
    }
    fn uint(out: &mut Vec<u8>, n: u32) {
        match n {
            0..=23 => out.push(n as u8),
            24..=255 => out.extend([0x18, n as u8]),
            256..=65535 => { out.push(0x19); out.extend((n as u16).to_be_bytes()); }
            _ => { out.push(0x1a); out.extend(n.to_be_bytes()); }
        }
    }
    let mut out = vec![0xa1, 0, 0xa2, 0, 0, 1, 0xa8];
    for (key, value) in [(0, 255), (1, u32::from(mood.speed) * 16), (2, mood.anim.into()),
        (3, mood.phase.0.into()), (4, mood.phase.1.into())]
    {
        out.push(key); uint(&mut out, value);
    }
    out.extend([5, 0x8c]);
    for offset in offsets { uint(&mut out, offset); }
    let len = usize::from(mood.len) * 3;
    out.push(6);
    if len <= 23 { out.push(0x40 | len as u8); }
    else { out.extend([0x58, len as u8]); }
    out.extend(&mood.colors[..len]);
    out.push(7); uint(&mut out, mood.len.into());
    Some(out)
}

pub(crate) fn is_compact_lantern_color(b: &[u8]) -> bool {
    b.len() == 8 && b[3] == 0 && b[5..] == [0; 3]
        && matches!(b[4], ANIM_PRESERVE | ANIM_STEADY | ANIM_BREATHING | ANIM_RISING | ANIM_CIRCLING | ANIM_CIRCLING_SLOW)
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
        1 => Some(if strict { Cbor::Other } else { Cbor::U(0) }),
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

fn cbor_get_num(m: &[(Cbor, Cbor)], key: u64) -> Option<&Cbor> {
    let mut matches = m.iter().filter_map(|(k, v)| match k { Cbor::U(n) if *n == key => Some(v), _ => None });
    let v = matches.next()?;
    matches.next().is_none().then_some(v)
}

/// Recognize only complete, structurally valid Toad numeric RGB projectors.
/// Color data is used for display/format evidence, not an inferred effect.
pub(crate) fn decode_toad_rgb(b: &[u8]) -> Option<Rgb> {
    let mut pos = 0;
    let Cbor::Map(root) = cbor_read_mode(b, &mut pos, 0, true)? else { return None };
    if pos != b.len() || !(1..=2).contains(&root.len()) { return None; }
    if root.len() == 2 && !matches!(cbor_get_num(&root, 1), Some(Cbor::Map(_))) { return None; }
    let Cbor::Map(lamp) = cbor_get_num(&root, 0)? else { return None };
    if lamp.len() != 2 { return None; }
    let Cbor::U(id) = cbor_get_num(lamp, 0)? else { return None };
    let Cbor::Map(params) = cbor_get_num(lamp, 1)? else { return None };
    let (color, anim) = match *id {
        1 if params.len() == 1 => (cbor_get_num(params, 0)?, ANIM_STEADY),
        0 => {
            if !(8..=11).contains(&params.len()) || !params.iter().all(|(k, _)| matches!(k, Cbor::U(v) if *v <= 10)) { return None; }
            for key in [0, 1, 2, 3, 4, 7] {
                if !matches!(cbor_get_num(params, key), Some(Cbor::U(_))) { return None; }
            }
            for key in [8, 9, 10] {
                if params.iter().any(|(k, _)| matches!(k, Cbor::U(v) if *v == key))
                    && !matches!(cbor_get_num(params, key), Some(Cbor::U(_))) { return None; }
            }
            let Cbor::U(anim) = cbor_get_num(params, 2)? else { return None };
            let Cbor::Array(offsets) = cbor_get_num(params, 5)? else { return None };
            if offsets.len() != 12 || !offsets.iter().all(|v| matches!(v, Cbor::U(_))) { return None; }
            (cbor_get_num(params, 6)?, u8::try_from(*anim).ok()?)
        }
        _ => return None,
    };
    let Cbor::Bytes(color) = color else { return None };
    if color.len() < 3 || color.len() > 96 || color.len() % 3 != 0 || (*id == 1 && color.len() != 3) { return None; }
    Some(Rgb { r: color[0], g: color[1], b: color[2], anim })
}

/// For a recognized lamp wire header, require the entire bounded CBOR map.
/// This does not interpret an unknown mood or change its raw bytes.
pub(crate) fn complete_profile_lamp_if_recognized(b:&[u8])->bool {
    let numeric_header = matches!(b.first(), Some(0xa1 | 0xa2)) && b.get(1..4) == Some(&[0, 0xa2, 0]);
    if !has_lamp_header(b) && !numeric_header {return true;}
    let mut pos=0;
    matches!(cbor_read_mode(b,&mut pos,0,true),Some(Cbor::Map(_))) && pos==b.len()
}

/// Parse a CBOR colour map. Returns None when the bytes are not a CBOR map.
pub fn decode_color_cbor(b: &[u8]) -> Option<Rgb> {
    if let Some(rgb) = decode_toad_rgb(b) { return Some(rgb); }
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
    if let Some(rgb) = decode_toad_rgb(b) {
        let format = if b == encode_toad_steady(&rgb) { ToadCborColor } else { ToadCborMood };
        return (format, Some(rgb));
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

pub(crate) fn decode_profile_leaf(leaf: &str, family: Family, raw: &[u8]) -> Result<Value, CoreError> {
    use crate::fields::{UI_TEMP_MIN_F, profile_kind};
    let kind = profile_kind(leaf, family)
        .ok_or_else(|| CoreError::Invalid(format!("unknown profile leaf {leaf}")))?;
    if leaf == "temp" && family == Family::Proxy
        && raw == encode_temp_c(f_to_c(UI_TEMP_MIN_F), family)
    {
        return Ok(Value::F(UI_TEMP_MIN_F));
    }
    decode(kind, family, raw)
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
            if raw.len() != 4 { return Err(CoreError::Protocol("bad temperature delta length".into())); }
            let c = match family {
                Family::Peak => read_f32(raw).map(|v| v as f64),
                Family::Proxy => read_i32(raw).map(|v| v as f64 / if div > 0.0 { div as f64 } else { 10.0 }),
            }.filter(|v| v.is_finite()).ok_or_else(|| CoreError::Protocol("bad temperature delta".into()))?;
            Value::F(c * 9.0 / 5.0)
        }
        Kind::Intensity { div } => {
            if raw.len() != 4 { return Err(CoreError::Protocol("bad intensity length".into())); }
            let v = match family {
                Family::Peak => read_f32(raw).map(|v| v as f64),
                Family::Proxy => read_i32(raw).map(|v| v as f64 / if div > 0.0 { div as f64 } else { 1.0 }),
            }.filter(|v| v.is_finite()).ok_or_else(|| CoreError::Protocol("bad intensity".into()))?;
            Value::F(v)
        }
        Kind::Str => {
            let s = String::from_utf8_lossy(raw);
            Value::S(s.trim_end_matches('\0').to_string())
        }
        Kind::Mac => Value::S(decode_mac(raw)),
        Kind::Bytes => Value::B(raw.to_vec()),
        Kind::Rgb => {
            let c = if family == Family::Proxy && !is_compact_lantern_color(raw)
                && raw.first().is_some_and(|b| b >> 5 == 5) {
                decode_toad_rgb(raw).ok_or_else(|| CoreError::Protocol("Incomplete or unsupported Toad lamp color".into()))?
            } else if has_lamp_header(raw) {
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
        Kind::Intensity { div } => {
            // Preserve the exact observed Peak XL level while refusing
            // unsupported authoring or quantization into an accepted value.
            // Device/profile admission separately verifies chamber eligibility.
            if !family.supports_profile_intensity(num) {
                return Err(CoreError::Invalid("unsupported family profile intensity".into()));
            }
            match family {
                Family::Peak => (num as f32).to_le_bytes().to_vec(),
                Family::Proxy => ((num * if div > 0.0 { div as f64 } else { 1.0 }).round() as i32).to_le_bytes().to_vec(),
            }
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
    #[test]
    fn toad_profile_projectors_are_numeric_and_source_mapped() {
        use crate::lantern::{LanternKind, LedParams};
        use crate::profile::ProfileLightingFormat;
        let color = Rgb::steady(11, 22, 33);
        let params = LedParams::default();
        for kind in [LanternKind::Rainbow, LanternKind::Aurora, LanternKind::Flicker,
            LanternKind::Campfire, LanternKind::Pulse, LanternKind::Tide, LanternKind::Meteor,
            LanternKind::Waterfall] {
            let mood = crate::lantern::mood(kind, color, &params).unwrap();
            let raw = encode_toad_mood(kind, &mood).unwrap();
            assert!(decode_toad_rgb(&raw).is_some(), "{kind:?}");
            assert_eq!(profile_lighting_format(&raw).0, ProfileLightingFormat::ToadCborMood);
            let mut pos = 0;
            let Cbor::Map(root) = cbor_read_mode(&raw, &mut pos, 0, true).unwrap() else { panic!("root") };
            let Cbor::Map(lamp) = cbor_get_num(&root, 0).unwrap() else { panic!("lamp") };
            let Cbor::Map(fields) = cbor_get_num(lamp, 1).unwrap() else { panic!("params") };
            assert!(matches!(cbor_get_num(fields,1), Some(Cbor::U(v)) if *v == u64::from(mood.speed) * 16));
            assert!(matches!(cbor_get_num(fields,5), Some(Cbor::Array(v)) if v.len()==12));
            assert!(!complete_profile_lamp_if_recognized(&raw[..raw.len()-1]));
        }
        let breathing = crate::lantern::mood(LanternKind::Breathing, color, &params).unwrap();
        assert!(encode_toad_mood(LanternKind::Breathing, &breathing).is_none());
        let party = crate::lantern::mood(LanternKind::Disco, color, &params).unwrap();
        assert!(encode_toad_mood(LanternKind::Disco, &party).is_none());
    }

    #[test]
    fn toad_brightness_roundtrip_uses_full_256_endpoint_and_rejects_invalid_raw() {
        for level in 0..=u8::MAX {
            assert_eq!(decode_proxy_brightness(&encode_proxy_brightness(level)), Some(level));
        }
        assert_eq!(encode_proxy_brightness(255), 256u32.to_le_bytes());
        for raw in [i32::MIN, -1, 257, i32::MAX] {
            assert!(decode_proxy_brightness(&raw.to_le_bytes()).is_none());
        }
        assert!(decode_proxy_brightness(&[255]).is_none());
    }
    #[test]
    fn toad_numeric_steady_matches_official_projector_and_rejects_wrong_formats() {
        let color = Rgb::steady(17, 33, 49);
        let raw = encode_toad_steady(&color);
        let expected = [
            0xa1, 0, 0xa2, 0, 0, 1, 0xa8, 0, 0x18, 255,
            1, 0x19, 4, 0, 2, 1, 3, 0, 4, 1, 5, 0x8c,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            6, 0x43, 17, 33, 49, 7, 0x18, 32,
        ];
        assert_eq!(raw, expected);
        assert_eq!(decode_toad_rgb(&raw), Some(color));
        assert_eq!(decode_rgb(&raw), color);
        assert!(decode_toad_rgb(&encode_rgb(&color)).is_none());
        assert!(decode_toad_rgb(&encode_color_cbor(&color)).is_none());
        for end in 0..raw.len() { assert!(decode_toad_rgb(&raw[..end]).is_none()); }
        let mut trailing = raw.clone(); trailing.push(0);
        assert!(decode_toad_rgb(&trailing).is_none());
        let mut wrong_offsets = raw.clone(); wrong_offsets[21] = 0x94;
        assert!(decode_toad_rgb(&wrong_offsets).is_none());
    }
    #[test]
    fn malformed_profile_numeric_leaves_are_not_synthetic_zero() {
        use crate::fields::profile_kind;
        for family in [Family::Peak, Family::Proxy] {
            for leaf in ["btmp", "intn"] {
                let kind = profile_kind(leaf, family).unwrap();
                for raw in [&[][..], &[0][..], &[0, 0, 0][..], &[0; 5][..]] {
                    assert!(decode(kind, family, raw).is_err(), "{family:?} {leaf} {raw:?}");
                }
                // An actual encoded zero is distinct from an absent value.
                assert_eq!(decode(kind, family, &[0; 4]).unwrap().as_f64(), Some(0.0));
            }
        }
        let nan = f32::NAN.to_le_bytes();
        for leaf in ["btmp", "intn"] {
            assert!(decode(profile_kind(leaf, Family::Peak).unwrap(), Family::Peak, &nan).is_err());
        }
    }

    #[test]
    fn peak_exact_xl_wire_value_round_trips_without_expanding_proxy_or_other_levels() {
        use crate::fields::{profile_kind, PEAK_XL_INTENSITY};
        let peak = profile_kind("intn", Family::Peak).unwrap();
        let proxy = profile_kind("intn", Family::Proxy).unwrap();
        let observed = [0, 0, 192, 63];
        let xl = decode(peak, Family::Peak, &observed).unwrap();
        assert_eq!(xl.as_f64(), Some(PEAK_XL_INTENSITY));
        assert_eq!(encode(peak, Family::Peak, &xl).unwrap(), observed);
        assert!(encode(proxy, Family::Proxy, &xl).is_err());
        for raw in [1.0001, 1.49999, 1.50001, 2.0, -0.001, f64::INFINITY, f64::NAN] {
            for (family, kind) in [(Family::Peak, peak), (Family::Proxy, proxy)] {
                assert!(encode(kind, family, &Value::F(raw)).is_err());
            }
        }
        // Preserve finite observed values (even unsupported ones) for explicit
        // validation at the profile layer, rather than fabricating a safe default.
        assert_eq!(decode(peak, Family::Peak, &1.75_f32.to_le_bytes()).unwrap().as_f64(), Some(1.75));
        assert_eq!(decode(proxy, Family::Proxy, &384_i32.to_le_bytes()).unwrap().as_f64(), Some(1.5));
        assert_eq!(encode(proxy, Family::Proxy, &Value::F(0.5)).unwrap(), 128_i32.to_le_bytes());
    }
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
