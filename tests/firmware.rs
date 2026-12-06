use hd60::firmware::{Firmware, FirmwareError};
use std::path::Path;

const MINIMAL: &[u8] = &[
    0x02, 0x00, 0x00, 0x04, 0x70, 0x00, 0x8a, // extended linear address 0x7000
    0x00, 0x00, 0x00, 0x01, 0xff, // EOF
];

#[test]
fn parses_minimal_image() {
    let fw = Firmware::parse(MINIMAL).unwrap();
    assert_eq!(fw.records.len(), 2);
    assert_eq!(fw.records[1], [0x00, 0x00, 0x00, 0x01, 0xff]);
    assert!(!fw.is_tested());
}

#[test]
fn corrupt_checksum_rejected() {
    let mut bad = MINIMAL.to_vec();
    bad[6] ^= 0x01;
    assert!(matches!(
        Firmware::parse(&bad),
        Err(FirmwareError::BadChecksum { offset: 0 })
    ));
}

#[test]
fn truncated_rejected() {
    let bad = &MINIMAL[..MINIMAL.len() - 1];
    assert!(matches!(
        Firmware::parse(bad),
        Err(FirmwareError::Truncated { offset: 7 })
    ));
}

#[test]
fn oversized_record_rejected() {
    let bad = [0x11u8, 0, 0, 0];
    assert!(matches!(
        Firmware::parse(&bad),
        Err(FirmwareError::BadLength { offset: 0 })
    ));
}

#[test]
fn missing_eof_rejected() {
    assert!(matches!(
        Firmware::parse(&MINIMAL[..7]),
        Err(FirmwareError::NoEofRecord)
    ));
}

#[test]
fn missing_file() {
    assert!(matches!(
        Firmware::load(Path::new("/nonexistent/hd60-bridge.bin")),
        Err(FirmwareError::Missing(_))
    ));
}

#[test]
#[ignore = "needs the real firmware image in $HD60_FIRMWARE"]
fn real_image_is_tested() {
    let path = std::env::var("HD60_FIRMWARE").expect("set HD60_FIRMWARE");
    let fw = Firmware::load(Path::new(&path)).unwrap();
    assert_eq!(fw.records.len(), 1477);
    assert!(fw.is_tested());
}

mod extract {
    use hd60::firmware::{Firmware, extract_from_library};

    /// One firmware record in BeddoLibrary.dylib's fixed 22-byte layout:
    /// len, pad, addr (u16 LE), type, data[16], checksum.
    fn lib_record(len: u8, addr: u16, typ: u8, data: &[u8]) -> Vec<u8> {
        let [lo, hi] = addr.to_le_bytes();
        let mut wire_sum = len.wrapping_add(hi).wrapping_add(lo).wrapping_add(typ);
        for b in data {
            wire_sum = wire_sum.wrapping_add(*b);
        }
        let mut r = vec![len, 0, lo, hi, typ];
        let mut d = data.to_vec();
        d.resize(16, 0);
        r.extend(d);
        r.push(0u8.wrapping_sub(wire_sum));
        r
    }

    fn library() -> Vec<u8> {
        let mut lib = b"\xcf\xfa\xed\xfe some mach-o header and code".to_vec();
        lib.extend(lib_record(2, 0x0000, 0x04, &[0x70, 0x00])); // extended linear address 0x7000
        lib.extend(lib_record(4, 0x1234, 0x00, &[1, 2, 3, 4]));
        lib.extend(lib_record(0, 0x0000, 0x01, &[])); // EOF
        lib.extend(b"trailing data");
        lib
    }

    #[test]
    fn extracts_wire_records_from_the_library() {
        let fw = extract_from_library(&library()).unwrap();
        let parsed = Firmware::parse(&fw).unwrap();
        assert_eq!(parsed.records.len(), 3);
        assert_eq!(
            parsed.records[0],
            [0x02, 0x00, 0x00, 0x04, 0x70, 0x00, 0x8a]
        );
        assert_eq!(parsed.records[1][..8], [0x04, 0x12, 0x34, 0x00, 1, 2, 3, 4]);
        assert_eq!(parsed.records[2], [0x00, 0x00, 0x00, 0x01, 0xff]);
    }

    #[test]
    fn library_without_firmware_is_rejected() {
        assert!(extract_from_library(b"not a library at all").is_err());
    }

    #[test]
    #[ignore = "needs BeddoLibrary.dylib from Game Capture HD 2.11.14 in $HD60_LIBRARY"]
    fn real_library_gives_the_tested_image() {
        let lib = std::fs::read(std::env::var("HD60_LIBRARY").unwrap()).unwrap();
        let fw = Firmware::parse(&extract_from_library(&lib).unwrap()).unwrap();
        assert!(fw.is_tested());
    }
}
