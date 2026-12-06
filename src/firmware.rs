//! The HD60's USB-bridge firmware image: Intel-HEX-style records, uploaded on every power-on.
//!
//! Wire format of one record: `len, addr_hi, addr_lo, type, data[len], checksum`, with
//! `len <= 16`, all bytes summing to 0 mod 256, and a final record of type `0x01` (EOF).

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// SHA-256 of the image extracted from Elgato Game Capture HD 2.11.14 (macOS), the one tested.
pub const TESTED_SHA256: &str = "285bae6c7313fe12be513ca6c7a1c6790eb0ff8071a8e306170987004d941ebb";

const MAX_DATA: usize = 16;
const RECORD_OVERHEAD: usize = 5;
const TYPE_EOF: u8 = 0x01;

#[derive(Debug, thiserror::Error)]
pub enum FirmwareError {
    #[error("firmware not found at {0} (extract it from Elgato's Game Capture HD app first)")]
    Missing(PathBuf),
    #[error("cannot read firmware: {0}")]
    Read(#[from] std::io::Error),
    #[error("firmware truncated in the record at byte {offset}")]
    Truncated { offset: usize },
    #[error("firmware record at byte {offset} is longer than {MAX_DATA} bytes")]
    BadLength { offset: usize },
    #[error("firmware record at byte {offset} has a bad checksum")]
    BadChecksum { offset: usize },
    #[error("firmware has no end-of-file record")]
    NoEofRecord,
    #[error(
        "no HD60 firmware found in this file (expected BeddoLibrary.dylib from Game Capture HD 2.11.x)"
    )]
    NotInLibrary,
}

/// A validated firmware image, split into the records sent one per bulk write.
#[derive(Debug, Clone)]
pub struct Firmware {
    pub records: Vec<Vec<u8>>,
    pub sha256: String,
}

impl Firmware {
    pub fn parse(bytes: &[u8]) -> Result<Firmware, FirmwareError> {
        let mut records = Vec::new();
        let mut offset = 0;
        while offset < bytes.len() {
            let len = bytes[offset] as usize;
            if len > MAX_DATA {
                return Err(FirmwareError::BadLength { offset });
            }
            let end = offset + len + RECORD_OVERHEAD;
            let record = bytes
                .get(offset..end)
                .ok_or(FirmwareError::Truncated { offset })?;
            if record.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
                return Err(FirmwareError::BadChecksum { offset });
            }
            records.push(record.to_vec());
            offset = end;
        }
        if records.last().map(|r| r[3]) != Some(TYPE_EOF) {
            return Err(FirmwareError::NoEofRecord);
        }
        let sha256 = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Firmware { records, sha256 })
    }

    pub fn load(path: &Path) -> Result<Firmware, FirmwareError> {
        match std::fs::read(path) {
            Ok(bytes) => Self::parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(FirmwareError::Missing(path.to_path_buf()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Whether this is the exact image the driver was tested with.
    pub fn is_tested(&self) -> bool {
        self.sha256 == TESTED_SHA256
    }
}

/// Size of one record as stored in Elgato's BeddoLibrary.dylib:
/// `len, pad, addr (u16 LE), type, data[16], checksum`.
const LIBRARY_RECORD: usize = 22;
/// The first stored record: extended linear address 0x7000 (load base 0x70000000).
const LIBRARY_FIRST: [u8; 7] = [0x02, 0x00, 0x00, 0x00, 0x04, 0x70, 0x00];

/// Extracts the bridge firmware from Elgato Game Capture HD's `BeddoLibrary.dylib` and returns
/// it in the wire format the card expects (`len, addr_hi, addr_lo, type, data[len], checksum`).
pub fn extract_from_library(lib: &[u8]) -> Result<Vec<u8>, FirmwareError> {
    let start = lib
        .windows(LIBRARY_FIRST.len())
        .position(|w| w == LIBRARY_FIRST)
        .ok_or(FirmwareError::NotInLibrary)?;
    let mut out = Vec::new();
    let mut offset = start;
    loop {
        let rec = lib
            .get(offset..offset + LIBRARY_RECORD)
            .ok_or(FirmwareError::Truncated { offset })?;
        let len = usize::from(rec[0]);
        if len > MAX_DATA || rec[1] != 0 {
            return Err(FirmwareError::BadLength { offset });
        }
        let wire_start = out.len();
        out.extend_from_slice(&[rec[0], rec[3], rec[2], rec[4]]);
        out.extend_from_slice(&rec[5..5 + len]);
        out.push(rec[21]);
        if out[wire_start..]
            .iter()
            .fold(0u8, |a, b| a.wrapping_add(*b))
            != 0
        {
            return Err(FirmwareError::BadChecksum { offset });
        }
        if rec[4] == TYPE_EOF {
            return Ok(out);
        }
        offset += LIBRARY_RECORD;
    }
}

/// `$XDG_DATA_HOME/hd60/hd60-bridge.bin`, falling back to `~/.local/share/hd60/hd60-bridge.bin`.
pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        });
    base.join("hd60/hd60-bridge.bin")
}
