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
