use hd60::input::{INPUTS, input};

#[test]
fn table_lists_the_verified_inputs() {
    let names: Vec<_> = INPUTS.iter().map(|i| i.name).collect();
    assert_eq!(names, ["1080p", "720p60", "720p50", "576p50"]);
}

#[test]
fn native_1080p_needs_no_overrides_and_any_output_mode() {
    let i = input("1080p").unwrap();
    assert!(i.overrides().is_empty());
    assert_eq!(i.output_mode(), None);
}

#[test]
fn smaller_inputs_need_the_720p_output_mode() {
    for name in ["720p60", "720p50", "576p50"] {
        assert_eq!(input(name).unwrap().output_mode(), Some("720p60"), "{name}");
    }
}

#[test]
fn overrides_keep_the_scrambled_high_half_and_set_the_timing() {
    // Values verified on hardware (docs/hardware-notes.md): 720p60 with these exact words.
    let mut o = input("720p60").unwrap().overrides();
    o.sort();
    let mut want = vec![
        (0xdd7b, 0xa600_0500), // input width 1280
        (0xd37b, 0xa600_02d0), // input height 720
        (0xbd7b, 0xa600_0671), // total pixels per line - 1 = 1649
        (0xb37b, 0xa100_02ee), // total lines 750
        (0xb17b, 0xa600_0103), // h sync + back porch - 1 = 259
        (0xb77b, 0xa100_001a), // v sync + back porch + 1 = 26
        (0xab7b, 0xa600_0500), // capture window width 1280
        (0xa97b, 0xa100_02d0), // capture window height 720
    ];
    want.sort();
    assert_eq!(o, want);
}

mod detect {
    use hd60::input::detect;

    // Measured on the HD60 with a PC GPU as the HDMI source (docs/protocol.md).
    #[test]
    fn measured_signatures_map_to_their_formats() {
        assert_eq!(detect((0xb6d7, 0xba95)).map(|i| i.name), Some("1080p"));
        assert_eq!(detect((0xb05c, 0xba95)).map(|i| i.name), Some("720p60"));
        assert_eq!(detect((0xb05c, 0xbb74)).map(|i| i.name), Some("720p50"));
        assert_eq!(detect((0xb05c, 0xbb75)).map(|i| i.name), Some("720p50"));
        assert_eq!(detect((0xb0c3, 0xbb74)).map(|i| i.name), Some("576p50"));
    }

    #[test]
    fn small_measurement_noise_is_tolerated() {
        assert_eq!(
            detect((0xb6d7 + 3, 0xba95 - 2)).map(|i| i.name),
            Some("1080p")
        );
    }

    #[test]
    fn no_signal_or_unknown_formats_are_not_guessed() {
        assert_eq!(detect((0xb6d7, 0xad4d)), None, "0xad4d = no signal");
        assert_eq!(detect((0x1234, 0xba95)), None);
        assert_eq!(
            detect((0xb0c3, 0xba95)),
            None,
            "480p60 is not supported yet"
        );
    }
}
