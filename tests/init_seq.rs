use hd60::init_seq::{MODES, STOP_SEQ, mode};
use hd60::ops::Op;

#[test]
fn table_sizes_match_reference() {
    assert_eq!(STOP_SEQ.len(), 333);
    let n: Vec<_> = MODES.iter().map(|m| (m.name, m.seq.len())).collect();
    assert_eq!(n, [("1080p60", 2292), ("720p60", 2476), ("1080p30", 2527)]);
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
