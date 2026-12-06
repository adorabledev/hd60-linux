//! `hd60 record`: capture the HD60's MPEG-TS stream to a file or stdout.

use clap::{Parser, Subcommand};
use hd60::device::{Card, DeviceError};
use hd60::firmware::{self, Firmware};
use hd60::init_seq::{MODES, mode};
use hd60::protocol::{EncoderSettings, MAX_BITRATE_KBPS};
use hd60::recovery::{Action, next_action, next_attempt};
use hd60::session::{SessionConfig, SessionEnd, run_session};
use hd60::usb;
use std::fs::File;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::Duration;

const REPLUG_POLL: Duration = Duration::from_millis(200);

#[derive(Parser)]
#[command(
    version,
    about = "Driver for the original Elgato Game Capture HD60 (0fd9:005c)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum FirmwareCmd {
    /// Extract the firmware from Elgato's BeddoLibrary.dylib (or `-` for stdin) and install it.
    Install {
        /// BeddoLibrary.dylib from Game Capture HD 2.11.14 for macOS, or an extracted image.
        source: PathBuf,
        /// Where to install (default: $XDG_DATA_HOME/hd60/hd60-bridge.bin).
        #[arg(long)]
        to: Option<PathBuf>,
    },
    /// Show whether firmware is installed and whether it is the tested image.
    Status,
}

#[derive(Subcommand)]
enum Cmd {
    /// Check the setup: firmware, card, permissions, virtual camera and service.
    Doctor,
    /// Developer: set the card up and print the HDMI receiver's input measurement.
    Probe {
        /// Input format to set up for (the measurement itself is independent of it).
        #[arg(long, default_value = "1080p", value_parser = input_name)]
        input: String,
    },
    /// Manage the card's firmware (Elgato's; not shipped with this project).
    #[command(subcommand)]
    Firmware(FirmwareCmd),
    /// Record the card's untouched H.264/MPEG-TS stream (Ctrl+C to stop).
    Record {
        /// Output mode, produced by the card's hardware scaler.
        #[arg(short, long, default_value = "1080p60", value_parser = mode_name)]
        mode: String,
        /// Average bitrate in kbit/s (1-40000); default: Elgato's (~40000).
        #[arg(short, long, value_parser = clap::value_parser!(u32).range(1..=MAX_BITRATE_KBPS as i64))]
        bitrate: Option<u32>,
        /// Firmware image (default: $XDG_DATA_HOME/hd60/hd60-bridge.bin).
        #[arg(long)]
        firmware: Option<PathBuf>,
        /// Output file, or `-` for stdout.
        #[arg(short, long, default_value = "-")]
        output: PathBuf,
        /// HDMI input format: auto (measure it), or 1080p (any rate), 720p60, 720p50, 576p50.
        /// Non-1080p inputs are recorded with the 720p60 output mode.
        #[arg(long, default_value = "auto", value_parser = input_name)]
        input: String,
        /// Print progress.
        #[arg(short, long)]
        verbose: bool,
        /// Advanced: override an encoder parameter, REG=VALUE (register hex, e.g. 5d7b=1000).
        /// Unknown values can make the card stop responding until it is replugged.
        #[arg(long = "param", value_name = "REG=VALUE", value_parser = EncoderSettings::parse_param)]
        params: Vec<(u16, u32)>,
    },
}

fn input_name(s: &str) -> Result<String, String> {
    if s == "auto" || hd60::input::input(s).is_some() {
        return Ok(s.to_string());
    }
    let names: Vec<_> = hd60::input::INPUTS.iter().map(|i| i.name).collect();
    Err(format!("auto or one of: {}", names.join(", ")))
}

fn mode_name(s: &str) -> Result<String, String> {
    match mode(s) {
        Some(m) => Ok(m.name.to_string()),
        None => Err(format!(
            "one of: {}",
            MODES.iter().map(|m| m.name).collect::<Vec<_>>().join(", ")
        )),
    }
}

fn firmware_cmd(cmd: FirmwareCmd) -> ExitCode {
    match cmd {
        FirmwareCmd::Status => {
            let path = firmware::default_path();
            match Firmware::load(&path) {
                Ok(fw) if fw.is_tested() => {
                    println!(
                        "{}: tested image ({} records)",
                        path.display(),
                        fw.records.len()
                    )
                }
                Ok(fw) => println!(
                    "{}: valid but untested image (sha256 {})",
                    path.display(),
                    fw.sha256
                ),
                Err(e) => {
                    println!("{e}");
                    return ExitCode::FAILURE;
                }
            }
            ExitCode::SUCCESS
        }
        FirmwareCmd::Install { source, to } => {
            let bytes = if source.as_os_str() == "-" {
                let mut b = Vec::new();
                std::io::Read::read_to_end(&mut std::io::stdin(), &mut b).map(|_| b)
            } else {
                std::fs::read(&source)
            };
            let bytes = match bytes {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("hd60: cannot read {}: {e}", source.display());
                    return ExitCode::FAILURE;
                }
            };
            // Accept an already-extracted image as well as the library itself.
            let image = match Firmware::parse(&bytes) {
                Ok(_) => Ok(bytes),
                Err(_) => firmware::extract_from_library(&bytes),
            };
            let (image, fw) = match image.and_then(|img| Firmware::parse(&img).map(|fw| (img, fw)))
            {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("hd60: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let dest = to.unwrap_or_else(firmware::default_path);
            if let Some(dir) = dest.parent()
                && let Err(e) = std::fs::create_dir_all(dir)
            {
                eprintln!("hd60: cannot create {}: {e}", dir.display());
                return ExitCode::FAILURE;
            }
            if let Err(e) = std::fs::write(&dest, &image) {
                eprintln!("hd60: cannot write {}: {e}", dest.display());
                return ExitCode::FAILURE;
            }
            let note = if fw.is_tested() {
                "the tested image"
            } else {
                "NOT the tested image; it may not work"
            };
            println!(
                "installed {} ({} records, {note})",
                dest.display(),
                fw.records.len()
            );
            ExitCode::SUCCESS
        }
    }
}

fn probe(input_arg: &str) -> ExitCode {
    let input = hd60::input::input(input_arg).unwrap_or(&hd60::input::INPUTS[0]);
    let firmware = match Firmware::load(&firmware::default_path()) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("hd60: {e}");
            return ExitCode::FAILURE;
        }
    };
    let run = || -> Result<Vec<(u16, u16)>, DeviceError> {
        let mut card = Card::new(usb::open()?);
        if !card.is_booted()? {
            card.boot(&firmware)?;
        }
        let m = mode(input.output_mode().unwrap_or("1080p60")).expect("mode exists");
        let enc = EncoderSettings {
            bitrate_kbps: None,
            params: input.overrides(),
        };
        card.run(m.seq, &enc, &AtomicBool::new(false))?;
        let mut sig = Vec::new();
        for _ in 0..5 {
            sleep(Duration::from_millis(200));
            sig.push(card.input_signature()?);
        }
        let _ = card.shutdown();
        Ok(sig)
    };
    match run() {
        Ok(sig) => {
            for (a, b) in sig {
                println!("64:63 = {a:#06x}   66:65 = {b:#06x}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("hd60: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the current user may read and write `path`.
fn accessible(path: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a valid NUL-terminated path.
    unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}

fn doctor() -> ExitCode {
    let mut failed = false;
    let mut report = |ok: Option<bool>, what: &str, detail: String| {
        let mark = match ok {
            Some(true) => "✓",
            Some(false) => {
                failed = true;
                "✗"
            }
            None => "!",
        };
        println!("{mark} {what}: {detail}");
    };

    let fw = firmware::default_path();
    match Firmware::load(&fw) {
        Ok(f) if f.is_tested() => report(
            Some(true),
            "firmware",
            format!("{} (tested image)", fw.display()),
        ),
        Ok(f) => report(
            None,
            "firmware",
            format!(
                "{} is valid but not the tested image ({})",
                fw.display(),
                f.sha256
            ),
        ),
        Err(e) => report(
            Some(false),
            "firmware",
            format!(
                "{e}\n    fix: scripts/fetch-firmware.sh (or /usr/share/hd60/fetch-firmware.sh)"
            ),
        ),
    }

    match usb::info() {
        None => report(
            Some(false),
            "card",
            "no HD60 (0fd9:005c) plugged in; use a rear USB port".into(),
        ),
        Some(c) => {
            if c.high_speed {
                report(
                    Some(true),
                    "card",
                    format!(
                        "connected at high speed (bus {} device {})",
                        c.bus, c.address
                    ),
                );
            } else {
                report(
                    Some(false),
                    "card",
                    "connected at full speed only: unplug it and plug it back in".into(),
                );
            }
            let node = c.device_node();
            if accessible(&node) {
                report(
                    Some(true),
                    "USB permissions",
                    format!("{} is accessible", node.display()),
                );
            } else {
                report(
                    Some(false),
                    "USB permissions",
                    format!(
                        "no access to {}\n    fix: install udev/70-elgato-hd60.rules and replug the card",
                        node.display()
                    ),
                );
            }
        }
    }

    let cam = std::path::Path::new("/dev/video60");
    let label = std::fs::read_to_string("/sys/class/video4linux/video60/name").unwrap_or_default();
    if !cam.exists() {
        report(
            Some(false),
            "virtual camera",
            if std::process::Command::new("modinfo")
                .arg("v4l2loopback")
                .output()
                .is_ok_and(|o| o.status.success())
            {
                "/dev/video60 missing\n    fix: install packaging/hd60-v4l2loopback.conf and reboot (or reload v4l2loopback)".into()
            } else {
                "/dev/video60 missing: the v4l2loopback module isn't installed\n    fix (Ubuntu): sudo apt install linux-main-modules-v4l2loopback-$(uname -r); elsewhere v4l2loopback-dkms".into()
            },
        );
    } else if label.trim() != "Elgato HD60" {
        report(
            None,
            "virtual camera",
            format!("/dev/video60 is \"{}\", not \"Elgato HD60\"", label.trim()),
        );
    } else if !accessible(cam) {
        report(
            Some(false),
            "virtual camera",
            "/dev/video60 exists but is not accessible (log out and in, or reboot)".into(),
        );
    } else {
        report(
            Some(true),
            "virtual camera",
            "/dev/video60 \"Elgato HD60\"".into(),
        );
    }

    let service = std::process::Command::new("systemctl")
        .args(["--user", "is-active", "hd60d.service"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "unknown".into());
    if service == "active" {
        report(Some(true), "service", "hd60d is running".into());
    } else {
        report(
            None,
            "service",
            format!("hd60d is {service} (start it: systemctl --user start hd60d)"),
        );
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    let (mode_arg, bitrate, fw_path, output, verbose, params, input_arg) = match Cli::parse().cmd {
        Cmd::Firmware(f) => return firmware_cmd(f),
        Cmd::Doctor => return doctor(),
        Cmd::Probe { input } => return probe(&input),
        Cmd::Record {
            mode,
            bitrate,
            firmware,
            output,
            verbose,
            params,
            input,
        } => (mode, bitrate, firmware, output, verbose, params, input),
    };
    env_logger::Builder::new()
        .filter_level(if verbose {
            log::LevelFilter::Info
        } else {
            log::LevelFilter::Warn
        })
        .init();

    let to_stdout = output.as_os_str() == "-";
    if to_stdout && std::io::stdout().is_terminal() {
        eprintln!("hd60: refusing to write video to a terminal; use -o FILE or pipe it somewhere");
        return ExitCode::from(2);
    }
    let fw_path = fw_path.unwrap_or_else(firmware::default_path);
    let firmware = match Firmware::load(&fw_path) {
        Ok(fw) => fw,
        Err(e) => {
            eprintln!("hd60: {e}");
            return ExitCode::FAILURE;
        }
    };
    if !firmware.is_tested() {
        log::warn!(
            "firmware {} (sha256 {}) differs from the tested image",
            fw_path.display(),
            firmware.sha256
        );
    }
    let mut out: Box<dyn Write> = if to_stdout {
        Box::new(std::io::stdout().lock())
    } else {
        match File::create(&output) {
            Ok(f) => Box::new(f),
            Err(e) => {
                eprintln!("hd60: cannot create {}: {e}", output.display());
                return ExitCode::FAILURE;
            }
        }
    };

    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(sig, Arc::clone(&stop)).expect("install signal handler");
    }
    let auto_input = input_arg == "auto";
    let input = hd60::input::input(&input_arg).unwrap_or(&hd60::input::INPUTS[0]);
    if let Some(m) = input.output_mode().filter(|m| *m != mode_arg) {
        eprintln!("hd60: {} input is recorded in {m} mode", input.name);
    }
    let cfg = SessionConfig {
        mode: mode(&mode_arg).expect("validated by clap"),
        encoder: EncoderSettings {
            bitrate_kbps: bitrate,
            params,
        },
        firmware,
        input,
        auto_input,
        input_recheck: hd60::session::INPUT_RECHECK,
        input_events: None,
    };
    match capture(&cfg, &mut out, &stop) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hd60: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Runs sessions until a clean stop, recovering from failures per [`next_action`].
fn capture(cfg: &SessionConfig, out: &mut dyn Write, stop: &AtomicBool) -> Result<(), DeviceError> {
    let mut attempt = 0;
    let mut said_waiting = false;
    while !stop.load(Ordering::Relaxed) {
        let mut streamed = false;
        let (err, opened) = match usb::open() {
            Ok(nusb_card) => {
                said_waiting = false;
                let mut src = nusb_card
                    .ts_stream()
                    .map_err(|source| DeviceError::Usb { step: None, source })?;
                let mut card = Card::new(nusb_card);
                log::info!("HD60 found; starting {}", cfg.mode.name);
                let mut sink = |chunk: &[u8]| {
                    if !streamed {
                        log::info!("streaming");
                        streamed = true;
                    }
                    out.write_all(chunk).and_then(|()| out.flush()).is_ok()
                };
                match run_session(&mut card, &mut src, cfg, &mut sink, stop) {
                    Ok(SessionEnd::Stopped | SessionEnd::SinkClosed) => return Ok(()),
                    Err(e) => (e, Some(card.into_inner())),
                }
            }
            Err(e) => (e, None),
        };
        attempt = next_attempt(attempt, &err, streamed);
        let action = next_action(&err, attempt);
        if let (Action::ResetThenRetry, Some(card)) = (action, &opened)
            && let Err(e) = card.reset()
        {
            log::warn!("USB reset failed: {e}");
        }
        drop(opened);
        match action {
            Action::GiveUp => return Err(err),
            Action::WaitForReplug => {
                eprintln!("hd60: {err}");
                eprintln!(
                    "hd60: unplug the HD60 for 5 seconds and plug it back in (rear USB port)"
                );
                wait_for_replug(stop);
                attempt = 0;
            }
            Action::RetryNow | Action::ResetThenRetry => {
                if matches!(err, DeviceError::NotFound) {
                    if !said_waiting {
                        eprintln!("hd60: waiting for the HD60 to be plugged in");
                        said_waiting = true;
                    }
                } else {
                    log::warn!("{err}; retrying (attempt {attempt})");
                }
                sleep(Duration::from_secs(
                    if matches!(err, DeviceError::NotFound) {
                        1
                    } else {
                        2
                    },
                ));
            }
        }
    }
    Ok(())
}

/// Blocks until the card re-enumerates (its USB address changes) or `stop` is set.
fn wait_for_replug(stop: &AtomicBool) {
    let before = usb::address();
    while !stop.load(Ordering::Relaxed) {
        let now = usb::address();
        if now.is_some() && now != before {
            return;
        }
        sleep(REPLUG_POLL);
    }
}
