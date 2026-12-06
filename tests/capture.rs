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

mod for_input {
    use hd60::capture::CaptureConfig;
    use hd60::firmware::Firmware;
    use hd60::init_seq::mode;
    use hd60::input::input;
    use hd60::protocol::EncoderSettings;
    use hd60::session::SessionConfig;

    fn base() -> CaptureConfig {
        let fw = Firmware::parse(&[
            0x02, 0x00, 0x00, 0x04, 0x70, 0x00, 0x8a, 0x00, 0x00, 0x00, 0x01, 0xff,
        ])
        .unwrap();
        CaptureConfig {
            session: SessionConfig {
                mode: mode("1080p60").unwrap(),
                encoder: EncoderSettings {
                    bitrate_kbps: Some(20000),
                    params: vec![(0xd77a, 24)],
                },
                firmware: fw,
                input: &hd60::input::INPUTS[0],
                auto_input: false,
                input_recheck: hd60::session::INPUT_RECHECK,
                input_events: None,
            },
            width: 1920,
            height: 1080,
            prefer_hw_decode: false,
        }
    }

    #[test]
    fn native_input_keeps_everything() {
        let (mode, enc) = base()
            .for_input(input("1080p").unwrap())
            .session
            .effective();
        assert_eq!(mode.name, "1080p60");
        assert_eq!(enc, base().session.encoder);
    }

    #[test]
    fn smaller_input_switches_mode_and_adds_timing_before_user_params() {
        let c = base().for_input(input("720p60").unwrap());
        let (mode, enc) = c.session.effective();
        assert_eq!(mode.name, "720p60");
        assert_eq!(enc.bitrate_kbps, Some(20000));
        let p = &enc.params;
        assert_eq!(p.len(), 9);
        assert_eq!(
            p.last(),
            Some(&(0xd77a, 24)),
            "user overrides come last, so they win"
        );
        assert_eq!(
            (c.width, c.height),
            (1920, 1080),
            "the camera keeps its size; frames are scaled"
        );
    }
}
