//! Read-only CARTA monitor decoders for public interoperability protocol facts.
//! Source: https://github.com/stefexec/OpenCarta/blob/master/PROTOCOL.md (sections 1,3.1,4,5).
//! Only the documented UTC handshake is generated; no heater, settings or LED commands.
pub const SERVICE_UUID: &str = "1011123e-8535-b5a0-7140-a304d2495cb7";
pub const NOTIFY_UUID: &str = "1011123e-8535-b5a0-7140-a304d2495cb8";
pub const WRITE_UUID: &str = "1011123e-8535-b5a0-7140-a304d2495cb9";
pub const MANUFACTURER: u16 = 0x0211;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError { Length, Frame, NotStatus }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempUnit { Celsius, Fahrenheit }
impl TempUnit {
    pub fn to_fahrenheit(self, raw: u16) -> f32 { match self { Self::Fahrenheit => f32::from(raw), Self::Celsius => f32::from(raw) * 9.0 / 5.0 + 32.0 } }
    pub fn to_celsius(self, raw: u16) -> f32 {
        match self { Self::Celsius => f32::from(raw), Self::Fahrenheit => (f32::from(raw) - 32.0) * 5.0 / 9.0 }
    }
}
/// Evidence from the selection byte, not a verified operating/heating state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection { Manual, Preset, Standby, Unknown }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Telemetry {
    /// None when the device reports a unit byte other than the two documented values.
    pub unit: Option<TempUnit>,
    pub atomizer_present: bool,
    pub remaining_s: u8,
    pub current: Option<u16>,
    pub concentrate_target: u16,
    /// None for an out-of-range reported byte; 0 and 100 are valid percentages.
    pub battery_percent: Option<u8>,
    /// Only the documented 0/1 charging values are interpreted.
    pub charging: Option<bool>,
    pub preset: Option<u8>,
    pub selection: Selection,
}
/// Decodes the complete 0x99 notification. Only framing is rejected; unknown field values are
/// kept as unavailable/neutral readings instead of dropping the frame. Not a safety state machine.
pub fn parse_status(frame: &[u8]) -> Result<Telemetry, DecodeError> {
    if frame.len() != 20 { return Err(DecodeError::Length); }
    if frame[0] != 0x99 { return Err(DecodeError::NotStatus); }
    if frame[1] != 20 || frame[19] != 0x99 { return Err(DecodeError::Frame); }
    let unit = match frame[3] { 0x22 => Some(TempUnit::Celsius), 0x11 => Some(TempUnit::Fahrenheit), _ => None };
    let attached = frame[2] & 0x40 != 0;
    // OpenCarta §4.1/§5: 0x00 is manual, 0x01..=0x05 select presets,
    // and captured 0x11 is a standby/handshake marker. Do not infer meaning
    // for other high-nibble combinations from the low nibble alone.
    let (selection, preset) = match frame[4] {
        0 => (Selection::Manual, None),
        n @ 1..=5 => (Selection::Preset, Some(n)),
        0x11 => (Selection::Standby, None),
        _ => (Selection::Unknown, None),
    };
    Ok(Telemetry {
        unit,
        atomizer_present: attached,
        remaining_s: frame[5],
        current: attached.then(|| u16::from_be_bytes([frame[6], frame[7]])),
        concentrate_target: u16::from_be_bytes([frame[10], frame[11]]),
        battery_percent: Some(frame[12]).filter(|v| *v <= 100),
        // §4.1 byte 16: only 0x00 (unplugged) and 0x01 (plugged in/charging)
        // are observed. Unknown values leave other accepted telemetry intact.
        charging: match frame[16] { 0 => Some(false), 1 => Some(true), _ => None },
        preset,
        selection,
    })
}
/// 12-byte UTC handshake / clock sync (PROTOCOL.md 3.1). The only frame the monitor writes.
pub fn time_sync_utc(year: u16, month: u8, day: u8, hour: u8, minute: u8) -> [u8; 12] {
    [0xdd, 0x0c, (year >> 8) as u8, year as u8, month, day, hour, minute, 0, 0, 0, 0xdd]
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Advertisement<'a> {
    pub model_hint: &'a str,
    pub battery_percent: Option<u8>,
}
/// OpenCarta-style delimiter parse of the Telink 0x0211 scan response:
/// `{<model>|<serial>~<battery>^<status>}`. Candidate hint only; never returns the serial.
pub fn parse_advertisement(company: u16, payload: &[u8]) -> Option<Advertisement<'_>> {
    if company != MANUFACTURER || payload.len() < 8 || payload[0] != b'{' || payload[payload.len() - 1] != b'}' { return None; }
    let pipe = payload.iter().position(|b| *b == b'|')?;
    let tilde = payload.iter().position(|b| *b == b'~')?;
    let caret = payload.iter().position(|b| *b == b'^')?;
    if pipe <= 1 || tilde <= pipe + 1 || caret != tilde + 2 || caret >= payload.len() - 1 { return None; }
    let model_hint = std::str::from_utf8(&payload[1..pipe]).ok()?;
    let serial = std::str::from_utf8(&payload[pipe + 1..tilde]).ok()?;
    // A delimiter-shaped but empty or control-bearing field isn't usable
    // evidence for this vendor candidate. Do not return the serial itself.
    let is_valid_hint = |s: &str| !s.trim().is_empty() && !s.chars().any(|c| {
        c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    });
    if !is_valid_hint(model_hint) || !is_valid_hint(serial) { return None; }
    let model_hint = model_hint.trim();
    let battery_percent = payload.get(tilde + 1).copied().filter(|v| *v <= 100);
    Some(Advertisement { model_hint, battery_percent })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn hex(s: &str) -> Vec<u8> {
        let digits: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
        digits.chunks(2).map(|pair| u8::from_str_radix(&pair.iter().collect::<String>(), 16).unwrap()).collect()
    }
    fn packet() -> [u8; 20] {
        [0x99, 20, 0x40, 0x22, 0x03, 42, 0, 25, 0, 100, 1, 0, 84, 0, 30, 60, 1, 0, 0, 0x99]
    }
    #[test] fn celsius_fields() {
        let t = parse_status(&packet()).unwrap();
        assert_eq!(t.unit, Some(TempUnit::Celsius));
        assert_eq!(t.current, Some(25)); assert_eq!(t.concentrate_target, 256);
        assert_eq!(t.preset, Some(3)); assert_eq!(t.selection, Selection::Preset); assert_eq!(t.remaining_s, 42);
        assert_eq!(t.battery_percent, Some(84)); assert_eq!(t.charging, Some(true)); assert!(t.atomizer_present);
    }
    #[test] fn fahrenheit_conversion() {
        let mut p = packet(); p[3] = 0x11; p[6] = 0; p[7] = 77;
        let t = parse_status(&p).unwrap();
        assert_eq!(t.unit, Some(TempUnit::Fahrenheit));
        assert_eq!(t.unit.unwrap().to_celsius(t.current.unwrap()), 25.0);
    }
    #[test] fn detached_hides_temperature() {
        let mut p = packet(); p[2] = 0; p[4] = 0; p[16] = 0;
        let t = parse_status(&p).unwrap();
        assert_eq!(t.current, None); assert_eq!(t.preset, None); assert_eq!(t.selection, Selection::Manual); assert_eq!(t.charging, Some(false));
    }
    #[test] fn captured_status_frames_decode() {
        // Real capture vectors from OpenCarta CartaParserTest.kt / PROTOCOL.md 4.1.
        let active = parse_status(&hex("99 14 40 22 03 2d 00e7 00a5 00e1 52 58 b4 37 01 80 ef 99")).unwrap();
        assert_eq!(active.unit, Some(TempUnit::Celsius));
        assert!(active.atomizer_present); assert_eq!(active.charging, Some(true));
        assert_eq!(active.preset, Some(3)); assert_eq!(active.selection, Selection::Preset);
        assert_eq!(active.remaining_s, 45);
        assert_eq!(active.current, Some(231));
        assert_eq!(active.concentrate_target, 225);
        assert_eq!(active.battery_percent, Some(82));
        let standby = parse_status(&hex("99 14 00 11 11 00 005d 0149 01be 4e 02 b4 37 00 81 00 99")).unwrap();
        assert_eq!(standby.unit, Some(TempUnit::Fahrenheit));
        assert!(!standby.atomizer_present); assert_eq!(standby.charging, Some(false));
        assert_eq!(standby.preset, None); assert_eq!(standby.selection, Selection::Standby);
        assert_eq!(standby.remaining_s, 0);
        assert_eq!(standby.current, None);
        assert_eq!(standby.concentrate_target, 446);
        assert_eq!(standby.battery_percent, Some(78));
        let manual = parse_status(&hex("99 14 40 22 00 00 0011 00a5 00f0 4e 58 b4 37 00 80 00 99")).unwrap();
        assert_eq!(manual.preset, None); assert_eq!(manual.selection, Selection::Manual);
        assert!(manual.atomizer_present); assert_eq!(manual.charging, Some(false));
        assert_eq!(manual.current, Some(17));
        assert_eq!(manual.concentrate_target, 240);
        assert_eq!(manual.battery_percent, Some(78));
    }
    #[test] fn unknown_field_values_are_tolerated_not_dropped() {
        let mut p = packet(); p[3] = 0x33; p[12] = 101; p[16] = 2;
        let t = parse_status(&p).unwrap();
        assert_eq!(t.unit, None);
        assert_eq!(t.battery_percent, None);
        assert_eq!(t.charging, None);
        assert_eq!(t.current, Some(25));
        let mut q = packet(); q[12] = 0xff; q[16] = 0;
        let t = parse_status(&q).unwrap();
        assert_eq!(t.battery_percent, None);
        assert_eq!(t.charging, Some(false));
    }
    #[test] fn battery_percent_boundary_preserves_other_telemetry() {
        let baseline = parse_status(&packet()).unwrap();
        for (raw, expected) in [(0, Some(0)), (100, Some(100)), (101, None), (255, None)] {
            let mut p = packet();
            p[12] = raw;
            let observed = parse_status(&p).unwrap();
            let mut want = baseline.clone();
            want.battery_percent = expected;
            assert_eq!(observed, want, "raw battery {raw}");
        }
    }
    #[test] fn charging_and_selection_boundaries_preserve_other_telemetry() {
        let baseline = parse_status(&packet()).unwrap();
        for (raw, expected) in [(0, Some(false)), (1, Some(true)), (2, None), (255, None)] {
            let mut p = packet(); p[16] = raw;
            let mut want = baseline.clone(); want.charging = expected;
            assert_eq!(parse_status(&p).unwrap(), want, "charging byte {raw}");
        }
        for (raw, expected, preset) in [(0, Selection::Manual, None), (1, Selection::Preset, Some(1)),
            (5, Selection::Preset, Some(5)), (0x11, Selection::Standby, None),
            (0x10, Selection::Unknown, None), (0x12, Selection::Unknown, None),
            (6, Selection::Unknown, None), (255, Selection::Unknown, None)] {
            let mut p = packet(); p[4] = raw;
            let mut want = baseline.clone(); want.selection = expected; want.preset = preset;
            assert_eq!(parse_status(&p).unwrap(), want, "selection byte {raw}");
        }
    }
    #[test] fn bad_length() { let p = packet(); for n in 0..20 { assert_eq!(parse_status(&p[..n]), Err(DecodeError::Length)); } }
    #[test] fn malformed_status() {
        let mut p = packet(); p[1] = 19; assert_eq!(parse_status(&p), Err(DecodeError::Frame));
        p = packet(); p[19] = 0; assert_eq!(parse_status(&p), Err(DecodeError::Frame));
        p = packet(); p[0] = 0xdd; p[1] = 1; assert_eq!(parse_status(&p), Err(DecodeError::NotStatus));
    }
    #[test] fn time_sync_matches_captured_frame() {
        assert_eq!(time_sync_utc(2026, 11, 11, 22, 19), hex("dd 0c 07 ea 0b 0b 16 13 00 00 00 dd").as_slice());
        assert_eq!(time_sync_utc(2026, 11, 11, 22, 30), hex("dd 0c 07 ea 0b 0b 16 1e 00 00 00 dd").as_slice());
    }
    #[test] fn advertisement_uses_delimiters_without_fixed_layout() {
        let captured = hex("7b 53 33 42 4c 7c 53 32 36 58 58 30 30 30 30 7e 52 5e 08 7d");
        let ad = parse_advertisement(MANUFACTURER, &captured).unwrap();
        assert_eq!(ad.model_hint, "S3BL"); assert_eq!(ad.battery_percent, Some(82));
        let long_model = b"{Carta 2|SN-0001/A~\x32^\x08}";
        let ad = parse_advertisement(MANUFACTURER, long_model).unwrap();
        assert_eq!(ad.model_hint, "Carta 2"); assert_eq!(ad.battery_percent, Some(50));
        let trimmed = b"{  S3 | A B C ~\x32^\x08}";
        assert_eq!(parse_advertisement(MANUFACTURER, trimmed).unwrap().model_hint, "S3");
        let bad_battery = b"{S3BL|S26XX0000~\xff^\x08}";
        let ad = parse_advertisement(MANUFACTURER, bad_battery).unwrap();
        assert_eq!(ad.model_hint, "S3BL"); assert_eq!(ad.battery_percent, None);
        assert_eq!(parse_advertisement(0, &captured), None);
    }
    #[test] fn advertisement_rejects_empty_and_control_bearing_fields() {
        for payload in [b"{   |ABC~\x32^\x08}".as_slice(), b"{S3|   ~\x32^\x08}",
                        b"{Fake\nName|ABC~\x32^\x08}", b"{S3|A\x00B~\x32^\x08}",
                        b"{S3|A\tB~\x32^\x08}"] {
            assert!(parse_advertisement(MANUFACTURER, payload).is_none());
        }
        let bidi = "{Carta\u{202e} 2|ABC~2^\u{8}}";
        assert!(parse_advertisement(MANUFACTURER, bidi.as_bytes()).is_none());
        let printable = "{CARTA 2 - spécial|SN-0001/A~2^\u{8}}";
        assert_eq!(parse_advertisement(MANUFACTURER, printable.as_bytes()).unwrap().model_hint, "CARTA 2 - spécial");
    }
    #[test] fn advertisement_rejects_malformed_or_foreign() {
        let bad: [&[u8]; 9] = [
            b"X123|ABC123456~\x32^\x08}",
            b"{X123|ABC123456~\x32^\x08",
            b"{|ABC123456~\x32^\x08}",
            b"{X123|~\x32^\x08}",
            b"{X123|ABC~\x32\x32^\x08}",
            b"{}",
            b"{X123|ABC~\x32}",
            b"\xff\xfe\xfd\xfc\xfb\xfa\xf9\xf8",
            b"{S3BL|S26XX0000~\x32^\x08",
        ];
        for p in bad { assert_eq!(parse_advertisement(MANUFACTURER, p), None, "{p:?}"); }
    }
}
