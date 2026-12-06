use hd60::protocol::{bitrate_override, encode_param, i2c_read_value, i2c_write_payload};

fn decode_param(d: [u8; 4]) -> u32 {
    let hi = u32::from(d[0] ^ 0xe1) | u32::from(d[1] ^ 0xfe) << 8;
    let lo = u32::from(d[2] ^ 0xc7) | u32::from(d[3] ^ 0x3a) << 8;
    hi << 16 | lo
}

fn tail(w: [u8; 8]) -> [u8; 4] {
    [w[4], w[5], w[6], w[7]]
}

#[test]
fn i2c_write_framing() {
    assert_eq!(
        i2c_write_payload(0x66, &[0x95, 0x45, 0x96]),
        [0x13, 0x66, 0xc3, 0x10, 0x95, 0x45, 0x96]
    );
}

#[test]
fn i2c_read_value_packs() {
    assert_eq!(i2c_read_value(0x66, 1), 0xc166);
}

#[test]
fn encode_param_roundtrip() {
    assert_eq!(encode_param(0), [0xe1, 0xfe, 0xc7, 0x3a]);
    for v in [120, 68, 10666, 39997, 0x1234_5678] {
        assert_eq!(decode_param(encode_param(v)), v);
    }
}

#[test]
fn bitrate_rewrites_known_regs() {
    let w = bitrate_override(&[0xa9, 0x83, 0xf3, 0x7a, 0, 0, 0, 0], 10666).unwrap();
    assert_eq!(&w[..4], &[0xa9, 0x83, 0xf3, 0x7a]);
    assert_eq!(tail(w), encode_param(10666));
    let min = bitrate_override(&[0xa9, 0x83, 0xdb, 0x7a, 0, 0, 0, 0], 10000).unwrap();
    assert_eq!(decode_param(tail(min)), 7000);
    let mid = bitrate_override(&[0xa9, 0x83, 0xd9, 0x7a, 0, 0, 0, 0], 10000).unwrap();
    assert_eq!(decode_param(tail(mid)), 18000);
}

#[test]
fn bitrate_caps() {
    let max = bitrate_override(&[0xa9, 0x83, 0xfd, 0x7a, 0, 0, 0, 0], 39997).unwrap();
    assert_eq!(decode_param(tail(max)), 40000);
    let peak = bitrate_override(&[0xa9, 0x83, 0xfd, 0x7e, 0, 0, 0, 0], 39997).unwrap();
    assert_eq!(decode_param(tail(peak)), 43501);
}

#[test]
fn bitrate_ignores_other_writes() {
    assert!(bitrate_override(&[0xa9, 0x83, 0x59, 0x7b, 0, 0, 0, 0], 10000).is_none());
    assert!(bitrate_override(&[0x99, 0x89, 0xed], 10000).is_none());
}
