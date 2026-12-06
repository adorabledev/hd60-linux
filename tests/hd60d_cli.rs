use std::process::Command;

/// systemd's unit uses RestartPreventExitStatus=3: a missing firmware file must not restart-loop.
#[test]
fn missing_firmware_exits_with_the_no_retry_code() {
    let out = Command::new(env!("CARGO_BIN_EXE_hd60d"))
        .args([
            "--firmware",
            "/nonexistent/hd60-bridge.bin",
            "--device",
            "/nonexistent/video",
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(3),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("fetch-firmware"));
}

#[test]
fn unit_does_not_restart_on_missing_firmware_and_cannot_stall_login() {
    let unit = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/packaging/hd60d.service.in"
    ))
    .unwrap();
    assert!(unit.contains("RestartPreventExitStatus=3"));
    assert!(unit.contains("TimeoutStartSec=10"));
}

#[test]
fn packaged_unit_matches_the_template() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let template = std::fs::read_to_string(format!("{dir}/packaging/hd60d.service.in")).unwrap();
    let packaged = std::fs::read_to_string(format!("{dir}/packaging/deb/hd60d.service")).unwrap();
    assert_eq!(
        packaged,
        template.replace("@BINDIR@", "/usr/bin"),
        "regenerate packaging/deb/hd60d.service"
    );
}

#[test]
fn unit_follows_pipewire_restarts() {
    let unit = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/packaging/hd60d.service.in"
    ))
    .unwrap();
    assert!(unit.contains("PartOf=pipewire.service"));
}

#[test]
fn record_accepts_auto_input() {
    let out = Command::new(env!("CARGO_BIN_EXE_hd60"))
        .args([
            "record",
            "--input",
            "auto",
            "--firmware",
            "/nonexistent/fw.bin",
            "-o",
            "/dev/null",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("invalid value"), "argument rejected: {err}");
    assert!(
        err.contains("firmware"),
        "expected to get as far as loading firmware: {err}"
    );
}

#[test]
fn daemon_accepts_auto_and_named_inputs() {
    for input in ["auto", "720p50"] {
        let out = Command::new(env!("CARGO_BIN_EXE_hd60d"))
            .args(["--input", input, "--firmware", "/nonexistent/fw.bin"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(3),
            "--input {input}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn daemon_reports_its_own_name() {
    let out = Command::new(env!("CARGO_BIN_EXE_hd60d"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stdout).starts_with("hd60d "),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn unit_reads_options_from_a_config_file() {
    let unit = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/packaging/hd60d.service.in"
    ))
    .unwrap();
    assert!(unit.contains("EnvironmentFile=-%h/.config/hd60/hd60d.env"));
    assert!(unit.contains("ExecStart=@BINDIR@/hd60d $HD60D_ARGS"));
}

#[test]
fn doctor_reports_missing_firmware_and_fails() {
    let home = std::env::temp_dir().join("hd60-doctor-test-home");
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_hd60"))
        .arg("doctor")
        .env("HOME", &home)
        .env_remove("XDG_DATA_HOME")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("✗ firmware"), "{text}");
    assert!(
        text.contains("fetch-firmware"),
        "doctor should say how to fix it: {text}"
    );
}
