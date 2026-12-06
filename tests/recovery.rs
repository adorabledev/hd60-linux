use hd60::device::DeviceError;
use hd60::firmware::FirmwareError;
use hd60::recovery::{Action, next_action};
use hd60::transport::UsbError;
use std::path::PathBuf;

fn mid_init_io() -> DeviceError {
    DeviceError::Usb {
        step: Some(246),
        source: UsbError::Io("LIBUSB_ERROR_IO".into()),
    }
}

#[test]
fn firmware_error_gives_up() {
    let e = DeviceError::Firmware(FirmwareError::Missing(PathBuf::from("/x")));
    assert_eq!(next_action(&e, 1), Action::GiveUp);
}

#[test]
fn full_speed_waits_for_replug() {
    assert_eq!(
        next_action(&DeviceError::FullSpeed, 1),
        Action::WaitForReplug
    );
}

#[test]
fn io_error_mid_init_retries() {
    let a = next_action(&mid_init_io(), 1);
    assert!(
        matches!(a, Action::RetryNow | Action::ResetThenRetry),
        "got {a:?}"
    );
}

#[test]
fn repeated_failures_escalate() {
    assert_eq!(next_action(&mid_init_io(), 6), Action::WaitForReplug);
}

#[test]
fn not_found_keeps_waiting() {
    for attempt in [1, 6, 100] {
        assert_eq!(
            next_action(&DeviceError::NotFound, attempt),
            Action::RetryNow
        );
    }
}

#[test]
fn not_found_does_not_count_as_a_failure() {
    use hd60::recovery::next_attempt;
    let mut attempt = 0;
    for _ in 0..10 {
        attempt = next_attempt(attempt, &DeviceError::NotFound, false);
    }
    attempt = next_attempt(attempt, &mid_init_io(), false);
    assert_eq!(attempt, 1);
    let a = next_action(&mid_init_io(), attempt);
    assert!(
        matches!(a, Action::RetryNow | Action::ResetThenRetry),
        "got {a:?}"
    );
}

#[test]
fn failure_after_streaming_restarts_count() {
    use hd60::recovery::next_attempt;
    assert_eq!(next_attempt(4, &mid_init_io(), true), 1);
    assert_eq!(next_attempt(4, &mid_init_io(), false), 5);
}

#[test]
fn access_and_busy_give_up() {
    assert_eq!(next_action(&DeviceError::Access, 1), Action::GiveUp);
    assert_eq!(next_action(&DeviceError::Busy, 1), Action::GiveUp);
}
