use uuid::Uuid;

pub const LORAX_KEY: [u8; 16] = [
    0x64, 0xc6, 0x45, 0x62, 0x56, 0xf2, 0x6f, 0x5b, 0x1c, 0xa1, 0x27, 0x37, 0xa5, 0xdd, 0x71, 0xfb,
];

pub const SVC_LORAX: &str = "e276967f-ea8a-478a-a92e-d78f5dd15dd5";
pub const CHAR_CMD: &str = "60133d5c-5727-4f2c-9697-d842c5292a3c";
pub const CHAR_REPLY: &str = "8dc5ec05-8f7d-45ad-99db-3fbde65dbd9c";
pub const CHAR_EVENT: &str = "43312cd1-7d34-46ce-a7d3-0a98fd9b4cb8";
pub const CHAR_VERSION: &str = "05434bca-cc7f-4ef6-bbb3-b1c520b9800c";
pub const SVC_LEGACY: &str = "06caf9c0-74d3-454f-9be9-e30cd999c17a";
pub const SVC_PUP: &str = "420b9b40-457d-4abe-a3bf-71609d79581b";
pub const CHAR_PUP_VERSION: &str = "58b0a7aa-d89f-4bf2-961d-0d892d7439d8";
pub const SVC_SILABS_OTA: &str = "1d14d6ee-fd63-4fa1-bfa4-8f47b42119f0";
pub const CHAR_OTA_VERSION: &str = "0d77cc11-4ac1-49f2-bfa9-cd96ac7a92f8";
pub const COMPANY_PUFFCO: u16 = 3075;

pub const OP_GET_ACCESS_SEED: u8 = 0x00;
pub const OP_UNLOCK_ACCESS: u8 = 0x01;
pub const OP_GET_LIMITS: u8 = 0x02;
pub const OP_ACK_EVENTS: u8 = 0x03;
pub const OP_READ_SHORT: u8 = 0x10;
pub const OP_WRITE_SHORT: u8 = 0x11;
pub const OP_STAT_SHORT: u8 = 0x12;
pub const OP_UNLINK: u8 = 0x13;
pub const OP_FILE_OPEN: u8 = 0x20;
pub const OP_FILE_READ: u8 = 0x21;
pub const OP_FILE_WRITE: u8 = 0x22;
pub const OP_FILE_WATCH: u8 = 0x23;
pub const OP_FILE_UNWATCH: u8 = 0x24;
pub const OP_FILE_STAT: u8 = 0x25;
pub const OP_FILE_CLOSE: u8 = 0x26;
pub const OP_PRUNE_FILE_HANDLES: u8 = 0x27;

pub const WRITE_FLAG_CREATE: u8 = 0x01;
pub const WRITE_FLAG_EXCLUDE: u8 = 0x02;
pub const WRITE_FLAG_TRUNCATE: u8 = 0x04;

/// High sequence range reserved for transport-generated event acknowledgements.
pub const ACK_SEQ_BASE: u16 = 0xF000;

pub fn uuid(s: &str) -> Uuid {
    Uuid::parse_str(s).expect("static uuid")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub max_payload: u16,
    pub max_files: u16,
    pub max_commands: u16,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_payload: 241, max_files: 36, max_commands: 8 }
    }
}

pub fn build_command(seq: u16, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 + payload.len());
    out.extend_from_slice(&seq.to_le_bytes());
    out.push(opcode);
    out.extend_from_slice(payload);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub seq: u16,
    pub status: u8,
    pub data: Vec<u8>,
}

pub fn parse_reply(frame: &[u8]) -> Option<Reply> {
    if frame.len() < 3 {
        return None;
    }
    Some(Reply {
        seq: u16::from_le_bytes([frame[0], frame[1]]),
        status: frame[2],
        data: frame[3..].to_vec(),
    })
}

pub fn next_client_seq(prev: u16) -> u16 {
    let next = prev.wrapping_add(1);
    if next == 0 || next >= ACK_SEQ_BASE {
        1
    } else {
        next
    }
}

pub fn next_ack_seq(prev: u16) -> u16 {
    if prev < ACK_SEQ_BASE || prev == u16::MAX {
        ACK_SEQ_BASE
    } else {
        prev + 1
    }
}

pub fn read_short_payload(path: &str, max_len: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + path.len());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&max_len.to_le_bytes());
    out.extend_from_slice(path.as_bytes());
    out
}

pub fn write_short_payload(path: &str, flags: u8, data: &[u8]) -> Vec<u8> {
    write_short_payload_at(path, flags, 0, data)
}

pub fn write_short_payload_at(path: &str, flags: u8, offset: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 + path.len() + 1 + data.len());
    out.extend_from_slice(&offset.to_le_bytes());
    out.push(flags);
    out.extend_from_slice(path.as_bytes());
    out.push(0);
    out.extend_from_slice(data);
    out
}

pub fn parse_limits(data: &[u8]) -> Limits {
    if data.len() >= 6 {
        Limits {
            max_payload: u16::from_le_bytes([data[0], data[1]]).max(32),
            max_files: u16::from_le_bytes([data[2], data[3]]),
            max_commands: u16::from_le_bytes([data[4], data[5]]),
        }
    } else {
        Limits::default()
    }
}

pub fn auth_token(seed: &[u8]) -> Option<[u8; 16]> {
    use sha2::{Digest, Sha256};
    if seed.len() < 16 {
        return None;
    }
    let mut h = Sha256::new();
    h.update(LORAX_KEY);
    h.update(&seed[..16]);
    let digest = h.finalize();
    let mut token = [0u8; 16];
    token.copy_from_slice(&digest[..16]);
    Some(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    #[test]
    fn roundtrip_frames() {
        let cmd = build_command(0x1234, OP_READ_SHORT, b"abc");
        assert_eq!(cmd, vec![0x34, 0x12, 0x10, b'a', b'b', b'c']);
        let r = parse_reply(&[0x34, 0x12, 0x00, 9, 8]).unwrap();
        assert_eq!(r, Reply { seq: 0x1234, status: 0, data: vec![9, 8] });
        assert!(parse_reply(&[1, 2]).is_none());
    }

    #[test]
    fn payload_layouts() {
        let p = read_short_payload("/u/sys/name", 64);
        assert_eq!(&p[..4], &[0, 0, 64, 0]);
        assert_eq!(&p[4..], b"/u/sys/name");
        let w = write_short_payload("/u/sys/name", WRITE_FLAG_TRUNCATE, b"hi");
        assert_eq!(&w[..3], &[0, 0, 4]);
        assert_eq!(&w[3..3 + 11], b"/u/sys/name");
        assert_eq!(w[14], 0);
        assert_eq!(&w[15..], b"hi");
        let w2 = write_short_payload_at("/u/sys/name", 0, 0x0234, b"x");
        assert_eq!(&w2[..3], &[0x34, 0x02, 0]);
        assert_eq!(&w2[14..], &[0, b'x']);
    }

    #[test]
    fn opcode_values_match_reference() {
        assert_eq!(
            [
                OP_GET_ACCESS_SEED, OP_UNLOCK_ACCESS, OP_GET_LIMITS, OP_ACK_EVENTS,
                OP_READ_SHORT, OP_WRITE_SHORT, OP_STAT_SHORT, OP_UNLINK,
                OP_FILE_OPEN, OP_FILE_READ, OP_FILE_WRITE, OP_FILE_WATCH,
                OP_FILE_UNWATCH, OP_FILE_STAT, OP_FILE_CLOSE, OP_PRUNE_FILE_HANDLES,
            ],
            [0x00, 0x01, 0x02, 0x03, 0x10, 0x11, 0x12, 0x13, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27]
        );
        assert_eq!([WRITE_FLAG_CREATE, WRITE_FLAG_EXCLUDE, WRITE_FLAG_TRUNCATE], [1, 2, 4]);
    }

    #[test]
    fn sequence_ranges_do_not_overlap() {
        let seq = 0u16;
        assert_eq!(next_client_seq(seq), 1);
        assert_eq!(next_client_seq(1), 2);
        assert_eq!(next_client_seq(u16::MAX), 1);
        assert_eq!(next_client_seq(ACK_SEQ_BASE - 1), 1);
        assert_eq!(next_ack_seq(0), ACK_SEQ_BASE);
        assert_eq!(next_ack_seq(ACK_SEQ_BASE), ACK_SEQ_BASE + 1);
        assert_eq!(next_ack_seq(u16::MAX), ACK_SEQ_BASE);
        let mut seen = 0u16;
        for _ in 0..70_000 {
            seen = next_client_seq(seen);
            assert!((1..ACK_SEQ_BASE).contains(&seen));
        }
    }

    #[test]
    fn limits_parse_and_default() {
        let d = [241, 0, 36, 0, 8, 0];
        assert_eq!(parse_limits(&d), Limits { max_payload: 241, max_files: 36, max_commands: 8 });
        assert_eq!(parse_limits(&[1, 2]), Limits::default());
        assert_eq!(parse_limits(&[1, 0, 0, 0, 0, 0]).max_payload, 32);
    }

    #[test]
    fn auth_matches_reference() {
        // sha256(key || seed)[..16], key = base64 ZMZFYlbyb1scoSc3pd1x+w==
        assert_eq!(STANDARD.decode("ZMZFYlbyb1scoSc3pd1x+w==").unwrap(), LORAX_KEY);
        let seed = [0u8; 16];
        let t = auth_token(&seed).unwrap();
        assert_eq!(t.len(), 16);
        assert_ne!(t, [0u8; 16]);
        assert!(auth_token(&[1, 2, 3]).is_none());
    }
}
