use hd60::device::{Card, DeviceError};
use hd60::fake::{Call, FakeCard};
use hd60::firmware::Firmware;
use hd60::init_seq::mode;
use hd60::ops::Op;
use hd60::protocol::{EP_FW_OUT, EncoderSettings, FW_GO, REQ_I2C_W, encode_param};
use std::sync::atomic::AtomicBool;

const MINIMAL_FW: &[u8] = &[
    0x02, 0x00, 0x00, 0x04, 0x70, 0x00, 0x8a, 0x00, 0x00, 0x00, 0x01, 0xff,
];

/// A booted fake whose I²C reads satisfy every poll in the tables (all expect == mask).
fn booted_card() -> Card<FakeCard> {
    let mut fake = FakeCard::new();
    fake.booted = true;
    fake.i2c_reads.extend(std::iter::repeat_n(0xff, 50_000));
    Card::new(fake)
}

fn i2c_writes(fake: &FakeCard) -> impl Iterator<Item = &Vec<u8>> {
    fake.calls.iter().filter_map(|c| match c {
        Call::CtrlOut {
            req: REQ_I2C_W,
            data,
            ..
        } => Some(data),
        _ => None,
    })
}

#[test]
fn boot_uploads_records_then_go() {
    let fw = Firmware::parse(MINIMAL_FW).unwrap();
    let mut card = Card::new(FakeCard::new());
    assert!(!card.is_booted().unwrap());
    card.boot(&fw).unwrap();
    assert!(card.is_booted().unwrap());
    let bulk: Vec<_> = card
        .into_inner()
        .calls
        .into_iter()
        .filter_map(|c| match c {
            Call::BulkOut { ep, data } => Some((ep, data)),
            _ => None,
        })
        .collect();
    assert_eq!(
        bulk,
        [
            (EP_FW_OUT, MINIMAL_FW[..7].to_vec()),
            (EP_FW_OUT, MINIMAL_FW[7..].to_vec()),
            (EP_FW_OUT, FW_GO.to_vec()),
        ]
    );
}

#[test]
fn run_1080p60_completes() {
    let mut card = booted_card();
    let stop = AtomicBool::new(false);
    assert!(
        card.run(
            mode("1080p60").unwrap().seq,
            &EncoderSettings::default(),
            &stop
        )
        .unwrap()
    );
}

#[test]
fn bitrate_applied() {
    let mut card = booted_card();
    let stop = AtomicBool::new(false);
    card.run(
        mode("1080p60").unwrap().seq,
        &EncoderSettings {
            bitrate_kbps: Some(10666),
            params: vec![],
        },
        &stop,
    )
    .unwrap();
    let fake = card.into_inner();
    let hit = i2c_writes(&fake).any(|d| {
        d.get(4..8) == Some(&[0xa9, 0x83, 0xf3, 0x7a][..])
            && d.get(8..12) == Some(&encode_param(10666)[..])
    });
    assert!(hit, "average-bitrate register f37a was not rewritten");
}

#[test]
fn init_io_error_reports_step() {
    let mut card = booted_card();
    let stop = AtomicBool::new(false);
    card.transport_mut().fail_at_call = Some(1000);
    match card.run(
        mode("1080p60").unwrap().seq,
        &EncoderSettings::default(),
        &stop,
    ) {
        Err(DeviceError::Usb { step: Some(n), .. }) => assert!(n > 0 && n < 2292, "step {n}"),
        other => panic!("expected a USB error with a step, got {other:?}"),
    }
}

#[test]
fn stop_during_init_still_shuts_down() {
    let mut card = booted_card();
    let stop = AtomicBool::new(true);
    assert!(
        !card
            .run(
                mode("1080p60").unwrap().seq,
                &EncoderSettings::default(),
                &stop
            )
            .unwrap()
    );
    assert_eq!(i2c_writes(card.transport_mut()).count(), 0);
    card.transport_mut().shutdown_ok_after = 2;
    assert!(card.shutdown().unwrap());
}

#[test]
fn poll_timeout() {
    static SEQ: &[Op] = &[Op::I2cPoll {
        addr: 0x66,
        data: &[0x99, 0x89, 0xed],
        mask: 0x40,
        expect: 0x40,
    }];
    let mut fake = FakeCard::new();
    fake.booted = true;
    let mut card = Card::new(fake);
    let stop = AtomicBool::new(false);
    assert!(matches!(
        card.run(SEQ, &EncoderSettings::default(), &stop),
        Err(DeviceError::PollTimeout { step: 0 })
    ));
}

#[test]
fn boot_tolerates_errors_while_firmware_starts() {
    // Calls 0-1 are the two records, call 2 is FW_GO; the first post-GO ID check (call 3) fails.
    let fw = Firmware::parse(MINIMAL_FW).unwrap();
    let mut fake = FakeCard::new();
    fake.fail_at_call = Some(3);
    let mut card = Card::new(fake);
    card.boot(&fw).unwrap();
    assert!(card.is_booted().unwrap());
}

#[test]
fn input_signature_reads_receiver_registers_64_63_and_66_65() {
    let mut fake = FakeCard::new();
    fake.booted = true;
    // Bytes returned in read order: 0x64, 0x63, 0x66, 0x65.
    fake.i2c_reads.extend([0xb6, 0xd7, 0xad, 0x4d]);
    let mut card = Card::new(fake);
    assert_eq!(card.input_signature().unwrap(), (0xb6d7, 0xad4d));
    let fake = card.into_inner();
    let writes: Vec<&Vec<u8>> = i2c_writes(&fake).collect();
    assert_eq!(
        writes[0][1..],
        [0x9c, 0xc2, 0x10, 0x00, 0xcc],
        "receiver bank 0 first"
    );
    let probes: Vec<u8> = writes[1..].iter().map(|w| w[6]).collect();
    assert_eq!(probes, [0x64, 0x63, 0x66, 0x65]);
}
