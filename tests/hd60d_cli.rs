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
