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
