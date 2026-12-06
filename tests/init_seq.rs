use hd60::init_seq::{MODES, STOP_SEQ, mode};
use hd60::ops::Op;

#[test]
fn table_sizes_match_reference() {
    assert_eq!(STOP_SEQ.len(), 333);
    let n: Vec<_> = MODES.iter().map(|m| (m.name, m.seq.len())).collect();
    // 720p60 and 1080p30 are derived from 1080p60 (same steps, different settings).
    assert_eq!(n, [("1080p60", 2292), ("720p60", 2292), ("1080p30", 2292)]);
}

#[test]
fn first_poll_decoded() {
    // First OP_I2C_POLL in the reference 1080p60 table: {0x66, {0x99,0x89,0xed}, mask 0x40, expect 0x40}.
    let p = mode("1080p60")
        .unwrap()
        .seq
        .iter()
        .find(|o| matches!(o, Op::I2cPoll { .. }))
        .unwrap();
    assert!(matches!(
        *p,
        Op::I2cPoll {
            addr: 0x66,
            data: &[0x99, 0x89, 0xed],
            mask: 0x40,
            expect: 0x40
        }
    ));
}

#[test]
fn unknown_mode_is_none() {
    assert!(mode("4k").is_none());
}

/// Value of encoder parameter `reg` (raw, as written after `a9 83`), descrambled.
fn encoder_param(seq: &[Op], reg: [u8; 2]) -> Option<u32> {
    seq.iter().rev().find_map(|op| match op {
        Op::I2cWrite { addr: 0x66, data }
            if data.len() == 8 && data[..4] == [0xa9, 0x83, reg[0], reg[1]] =>
        {
            let hi = u32::from(data[4] ^ 0xe1) | u32::from(data[5] ^ 0xfe) << 8;
            let lo = u32::from(data[6] ^ 0xc7) | u32::from(data[7] ^ 0x3a) << 8;
            Some(hi << 16 | lo)
        }
        _ => None,
    })
}

#[test]
fn modes_program_their_frame_size() {
    // Width and height in 16-pixel macroblocks (hd60-macos README: 597b, 5f7b).
    let size = |m: &str| {
        let seq = mode(m).unwrap().seq;
        (
            encoder_param(seq, [0x59, 0x7b]),
            encoder_param(seq, [0x5f, 0x7b]),
        )
    };
    assert_eq!(size("1080p60"), (Some(120), Some(68)));
    assert_eq!(size("1080p30"), (Some(120), Some(68)));
    assert_eq!(size("720p60"), (Some(80), Some(45)));
}

#[test]
fn derived_modes_only_change_settings() {
    let base = mode("1080p60").unwrap().seq;
    for m in ["720p60", "1080p30"] {
        for (a, b) in base.iter().zip(mode(m).unwrap().seq) {
            match (a, b) {
                (Op::I2cWrite { addr: x, data: d1 }, Op::I2cWrite { addr: y, data: d2 }) => {
                    assert_eq!(x, y, "{m}: write target changed");
                    assert_eq!(d1.len(), d2.len(), "{m}: write length changed");
                }
                _ => assert_eq!(a, b, "{m}: a non-write step differs"),
            }
        }
    }
}
