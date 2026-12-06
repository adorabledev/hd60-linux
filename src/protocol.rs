//! Wire-level constants and encodings of the HD60's USB protocol (see hd60-macos README).

pub const VID: u16 = 0x0fd9;
pub const PID: u16 = 0x005c;
pub const INTERFACE: u8 = 0;

/// Bulk OUT: firmware records.
pub const EP_FW_OUT: u8 = 0x01;
/// Bulk IN: the MPEG-TS stream.
pub const EP_TS_IN: u8 = 0x82;

/// IN, 4 bytes (VID/PID); stalls until the bridge firmware runs.
pub const REQ_ID: u8 = 0x02;
pub const REQ_ID_VALUE: u16 = 0x01a1;
/// IN, 2 bytes; `byte[1] & 1` = I²C engine ready.
pub const REQ_STATUS: u8 = 0x06;
/// IN: I²C read; `wValue = (0xC0|len) << 8 | addr`, `wIndex = I2C_READ_INDEX`.
pub const REQ_I2C_R: u8 = 0x12;
/// OUT: I²C write; payload from [`i2c_write_payload`].
pub const REQ_I2C_W: u8 = 0x13;
pub const I2C_READ_INDEX: u16 = 0x0010;

/// I²C address (8-bit form) of the H.264 encoder.
pub const I2C_ENCODER: u8 = 0x66;
/// Bulk command that starts the uploaded firmware at 0x70000000.
pub const FW_GO: [u8; 8] = [0x08, 0x00, 0x00, 0x00, 0x70, 0x00, 0x00, 0x00];
/// Highest average bitrate the encoder accepts, kbit/s.
pub const MAX_BITRATE_KBPS: u32 = 40_000;

/// Control-OUT payload of an I²C write: `13, addr, 0xC0|len, 0x10, data…`.
pub fn i2c_write_payload(addr: u8, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(4 + data.len());
    p.extend_from_slice(&[REQ_I2C_W, addr, 0xc0 | data.len() as u8, 0x10]);
    p.extend_from_slice(data);
    p
}

/// `wValue` of an I²C read of `len` bytes from `addr`.
pub fn i2c_read_value(addr: u8, len: u8) -> u16 {
    u16::from(0xc0 | len) << 8 | u16::from(addr)
}

/// Bytes 4..8 of an encoder parameter write `a9 83 <reg16> <value>`: the value's high 16 bits
/// little-endian XOR `e1 fe`, then the low 16 bits little-endian XOR `c7 3a`.
pub fn encode_param(v: u32) -> [u8; 4] {
    let [lo0, lo1, hi0, hi1] = v.to_le_bytes();
    [hi0 ^ 0xe1, hi1 ^ 0xfe, lo0 ^ 0xc7, lo1 ^ 0x3a]
}

/// Rewrites a rate-control parameter write for an average bitrate of `kbps`, deriving each
/// register the way Elgato's app does. Returns `None` for any other write.
pub fn bitrate_override(op_data: &[u8], kbps: u32) -> Option<[u8; 8]> {
    let d: [u8; 8] = op_data.try_into().ok()?;
    if d[..2] != [0xa9, 0x83] {
        return None;
    }
    let a = kbps;
    let value = match u16::from_be_bytes([d[2], d[3]]) {
        0xfd7a => (2 * a).min(MAX_BITRATE_KBPS),
        0xf37a => a,
        0xdb7a => a * 7 / 10,
        0xd97a => (a * 18 / 10).min(MAX_BITRATE_KBPS),
        0xfd7e => (a * 22 / 10).min(43_501),
        _ => return None,
    };
    let mut out = d;
    out[4..].copy_from_slice(&encode_param(value));
    Some(out)
}

/// Changes applied to the encoder's parameter writes while an init sequence is replayed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncoderSettings {
    /// Average bitrate; derives the rate-control registers like Elgato's app.
    pub bitrate_kbps: Option<u32>,
    /// Raw `(register, value)` overrides (registers as written after `a9 83`, e.g. 0x5d7b).
    /// They win over values derived from the bitrate.
    pub params: Vec<(u16, u32)>,
}

impl EncoderSettings {
    /// The rewritten 8-byte write for `op_data` if any setting applies to it.
    pub fn rewrite(&self, op_data: &[u8]) -> Option<[u8; 8]> {
        let d: [u8; 8] = op_data.try_into().ok()?;
        if d[..2] != [0xa9, 0x83] {
            return None;
        }
        let reg = u16::from_be_bytes([d[2], d[3]]);
        if let Some(&(_, value)) = self.params.iter().rev().find(|(r, _)| *r == reg) {
            let mut out = d;
            out[4..].copy_from_slice(&encode_param(value));
            return Some(out);
        }
        self.bitrate_kbps.and_then(|k| bitrate_override(op_data, k))
    }

    /// Parses `REG=VALUE` (register in hex; value decimal or 0x-hex).
    pub fn parse_param(s: &str) -> Result<(u16, u32), String> {
        let (reg, value) = s.split_once('=').ok_or("expected REG=VALUE")?;
        let reg = u16::from_str_radix(reg.trim_start_matches("0x"), 16)
            .map_err(|e| format!("register: {e}"))?;
        let value = match value.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => value.parse(),
        }
        .map_err(|e| format!("value: {e}"))?;
        Ok((reg, value))
    }
}

/// Inverse of [`encode_param`].
pub fn decode_param(d: [u8; 4]) -> u32 {
    let hi = u32::from(d[0] ^ 0xe1) | u32::from(d[1] ^ 0xfe) << 8;
    let lo = u32::from(d[2] ^ 0xc7) | u32::from(d[3] ^ 0x3a) << 8;
    hi << 16 | lo
}
