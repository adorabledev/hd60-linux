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
        input: &hd60::input::INPUTS[0],
        auto_input: false,
        input_recheck: hd60::session::INPUT_RECHECK,
        input_events: None,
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

#[test]
fn auto_input_reconfigures_for_the_measured_format() {
    use hd60::input::input;
    use hd60::protocol::encode_param;
    let mut card = unbooted_card();
    // The receiver measures a 720p 59.94 input.
    card.transport_mut()
        .receiver
        .extend([(0x64, 0xb0), (0x63, 0x5c), (0x66, 0xba), (0x65, 0x95)]);
    let stop = AtomicBool::new(false);
    let mut c = cfg();
    c.auto_input = true;
    let end = run_session(&mut card, &mut chunks(1), &c, &mut |_| false, &stop).unwrap();
    assert_eq!(end, SessionEnd::SinkClosed);
    // The 720p input-width override (1280, high half kept) must have been written.
    let want = input("720p60")
        .unwrap()
        .overrides()
        .into_iter()
        .find(|(r, _)| *r == 0xdd7b)
        .unwrap()
        .1;
    let wrote = card.into_inner().calls.iter().any(|c| matches!(c, Call::CtrlOut { req: REQ_I2C_W, data, .. }
        if data.get(4..8) == Some(&[0xa9, 0x83, 0xdd, 0x7b][..]) && data.get(8..12) == Some(&encode_param(want)[..])));
    assert!(wrote, "the session did not switch to the 720p input setup");
}

#[test]
fn auto_input_keeps_the_setup_when_nothing_is_measured() {
    let mut card = unbooted_card(); // receiver reads return 0xff: unknown signature
    let stop = AtomicBool::new(false);
    let mut c = cfg();
    c.auto_input = true;
    let before = {
        let mut probe = unbooted_card();
        run_session(&mut probe, &mut chunks(1), &cfg(), &mut |_| false, &stop).unwrap();
        probe
            .into_inner()
            .calls
            .iter()
            .filter(|c| matches!(c, Call::BulkOut { .. }))
            .count()
    };
    run_session(&mut card, &mut chunks(1), &c, &mut |_| false, &stop).unwrap();
    let fake = card.into_inner();
    assert_eq!(
        fake.calls
            .iter()
            .filter(|c| matches!(c, Call::BulkOut { .. }))
            .count(),
        before
    );
    let shutdowns = fake.calls.iter().filter(|c| matches!(c, Call::CtrlOut { req: REQ_I2C_W, data, .. } if data.get(4..) == Some(&PROBE[..]))).count();
    assert_eq!(shutdowns, 1, "no extra reconfiguration happened");
}

#[test]
fn a_mid_session_format_change_is_followed() {
    use hd60::input::input;
    use hd60::protocol::encode_param;
    let mut card = unbooted_card();
    let fake = card.transport_mut();
    // Starts as 1080p 59.94, becomes 720p 59.94 after the first measurement (4 register reads).
    fake.receiver
        .extend([(0x64, 0xb6), (0x63, 0xd7), (0x66, 0xba), (0x65, 0x95)]);
    fake.receiver_after = Some((
        4,
        [(0x64, 0xb0), (0x63, 0x5c), (0x66, 0xba), (0x65, 0x95)].into(),
    ));
    let stop = AtomicBool::new(false);
    let mut c = cfg();
    c.auto_input = true;
    c.input_recheck = std::time::Duration::ZERO; // re-measure on every chunk
    let mut n = 0;
    let end = run_session(
        &mut card,
        &mut chunks(5),
        &c,
        &mut |_| {
            n += 1;
            n < 3
        },
        &stop,
    );
    assert_eq!(end.unwrap(), SessionEnd::SinkClosed);
    let want = input("720p60")
        .unwrap()
        .overrides()
        .into_iter()
        .find(|(r, _)| *r == 0xdd7b)
        .unwrap()
        .1;
    let wrote = card.into_inner().calls.iter().any(|c| matches!(c, Call::CtrlOut { req: REQ_I2C_W, data, .. }
        if data.get(4..8) == Some(&[0xa9, 0x83, 0xdd, 0x7b][..]) && data.get(8..12) == Some(&encode_param(want)[..])));
    assert!(wrote, "the session did not follow the switch to 720p");
}

#[test]
fn input_events_report_measurements_and_reconfiguration() {
    use hd60::input::input;
    use hd60::session::InputEvent;
    use std::sync::{Arc, Mutex};
    let events = Arc::new(Mutex::new(Vec::new()));
    let log = events.clone();
    let mut card = unbooted_card();
    card.transport_mut()
        .receiver
        .extend([(0x64, 0xb0), (0x63, 0x5c), (0x66, 0xba), (0x65, 0x95)]);
    let mut c = cfg();
    c.auto_input = true;
    c.input_events = Some(Arc::new(move |e| log.lock().unwrap().push(e)));
    run_session(
        &mut card,
        &mut chunks(1),
        &c,
        &mut |_| false,
        &AtomicBool::new(false),
    )
    .unwrap();
    let got = events.lock().unwrap().clone();
    let p720 = input("720p60").unwrap();
    assert_eq!(
        got,
        [InputEvent::Measured(p720), InputEvent::Reconfiguring(p720)]
    );
}

#[test]
fn starting_with_the_remembered_format_sets_the_card_up_once() {
    use hd60::input::input;
    let mut card = unbooted_card();
    card.transport_mut()
        .receiver
        .extend([(0x64, 0xb0), (0x63, 0x5c), (0x66, 0xba), (0x65, 0x95)]);
    let mut c = cfg().with_input(input("720p60").unwrap());
    c.auto_input = true;
    run_session(
        &mut card,
        &mut chunks(1),
        &c,
        &mut |_| false,
        &AtomicBool::new(false),
    )
    .unwrap();
    let fake = card.into_inner();
    let shutdowns = fake
        .calls
        .iter()
        .filter(|c| matches!(c, Call::CtrlOut { req: REQ_I2C_W, data, .. } if data.get(4..) == Some(&PROBE[..])))
        .count();
    assert_eq!(shutdowns, 1, "only the final shutdown: no reconfiguration");
}
