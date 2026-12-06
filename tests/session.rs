use hd60::device::{Card, DeviceError};
use hd60::fake::{Call, FakeCard};
use hd60::firmware::Firmware;
use hd60::init_seq::mode;
use hd60::protocol::REQ_I2C_W;
use hd60::session::{SessionConfig, SessionEnd, TsSource, run_session};
use hd60::transport::UsbError;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MINIMAL_FW: &[u8] = &[
    0x02, 0x00, 0x00, 0x04, 0x70, 0x00, 0x8a, 0x00, 0x00, 0x00, 0x01, 0xff,
];
const PROBE: [u8; 5] = [0xab, 0xa9, 0x0f, 0xa4, 0x55];

struct FakeSource(VecDeque<Result<Option<Vec<u8>>, UsbError>>);

impl TsSource for FakeSource {
    fn next(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>, UsbError> {
        self.0.pop_front().unwrap_or(Ok(None))
    }
}

fn chunks(n: u8) -> FakeSource {
    FakeSource((0..n).map(|i| Ok(Some(vec![0x47, i]))).collect())
}

fn unbooted_card() -> Card<FakeCard> {
    let mut fake = FakeCard::new();
    fake.i2c_reads.extend(std::iter::repeat_n(0xff, 50_000));
    Card::new(fake)
}

fn cfg() -> SessionConfig {
    SessionConfig {
        mode: mode("1080p60").unwrap(),
        encoder: Default::default(),
        firmware: Firmware::parse(MINIMAL_FW).unwrap(),
    }
}

fn saw_shutdown_probe(fake: &FakeCard) -> bool {
    fake.calls.iter().any(|c| matches!(c, Call::CtrlOut { req: REQ_I2C_W, data, .. } if data.get(4..) == Some(&PROBE[..])))
}

#[test]
fn streams_until_stop() {
    let mut card = unbooted_card();
    let stop = AtomicBool::new(false);
    let mut got = Vec::new();
    let mut sink = |b: &[u8]| {
        got.push(b.to_vec());
        if got.len() == 3 {
            stop.store(true, Ordering::Relaxed);
        }
        true
    };
    let end = run_session(&mut card, &mut chunks(5), &cfg(), &mut sink, &stop).unwrap();
    assert!(matches!(end, SessionEnd::Stopped));
    assert_eq!(got, [vec![0x47, 0], vec![0x47, 1], vec![0x47, 2]]);
    let fake = card.into_inner();
    assert!(fake.booted, "the session should have booted the card");
    assert!(saw_shutdown_probe(&fake));
}

#[test]
fn sink_refusal_is_clean_stop() {
    let mut card = unbooted_card();
    let stop = AtomicBool::new(false);
    let mut n = 0;
    let mut sink = |_: &[u8]| {
        n += 1;
        n < 2
    };
    let end = run_session(&mut card, &mut chunks(5), &cfg(), &mut sink, &stop).unwrap();
    assert!(matches!(end, SessionEnd::SinkClosed));
    assert!(saw_shutdown_probe(&card.into_inner()));
}

#[test]
fn source_error_skips_shutdown() {
    let mut card = unbooted_card();
    let stop = AtomicBool::new(false);
    let mut src = FakeSource(VecDeque::from([
        Ok(Some(vec![0x47])),
        Err(UsbError::Disconnected),
    ]));
    let err = run_session(&mut card, &mut src, &cfg(), &mut |_| true, &stop).unwrap_err();
    assert!(matches!(
        err,
        DeviceError::Usb {
            step: None,
            source: UsbError::Disconnected
        }
    ));
    assert!(!saw_shutdown_probe(&card.into_inner()));
}

#[test]
fn sink_closed_survives_failed_shutdown() {
    // Count the calls boot + init make, so the first shutdown call can be made to fail.
    let mut probe = unbooted_card();
    let stop = AtomicBool::new(false);
    assert!(!probe.is_booted().unwrap());
    probe.boot(&cfg().firmware).unwrap();
    probe
        .run(cfg().mode.seq, &Default::default(), &stop)
        .unwrap();
    let first_shutdown_call = probe.into_inner().calls.len();

    let mut card = unbooted_card();
    card.transport_mut().fail_at_call = Some(first_shutdown_call);
    let end = run_session(&mut card, &mut chunks(3), &cfg(), &mut |_| false, &stop).unwrap();
    assert_eq!(end, SessionEnd::SinkClosed);
}
