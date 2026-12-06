use hd60::capture::{error_message, geometry};
use hd60::device::DeviceError;
use hd60::transport::UsbError;

#[test]
fn camera_geometry_follows_the_output_mode() {
    assert_eq!(geometry("1080p60"), Some((1920, 1080, (60000, 1001))));
    assert_eq!(geometry("1080p30"), Some((1920, 1080, (30000, 1001))));
    assert_eq!(geometry("720p60"), Some((1280, 720, (60000, 1001))));
    assert_eq!(geometry("4k"), None);
}

#[test]
fn error_messages_tell_the_user_what_to_do() {
    assert_eq!(
        error_message(&DeviceError::NotFound, 1),
        "Plug in the HD60 (rear USB port)"
    );
    assert_eq!(
        error_message(&DeviceError::FullSpeed, 1),
        "Unplug the HD60 and plug it back in"
    );
    let mid_init = DeviceError::Usb {
        step: Some(246),
        source: UsbError::Io("x".into()),
    };
    assert_eq!(error_message(&mid_init, 1), "Reconnecting…");
    assert_eq!(
        error_message(&mid_init, 6),
        "Unplug the HD60 and plug it back in"
    );
    assert_eq!(
        error_message(&DeviceError::Busy, 1),
        "Another program is using the HD60"
    );
}
