//! `hd60 record`: capture the HD60's MPEG-TS stream to a file or stdout.

use clap::{Parser, Subcommand};
use hd60::device::{Card, DeviceError};
use hd60::firmware::{self, Firmware};
use hd60::init_seq::{MODES, mode};
use hd60::protocol::MAX_BITRATE_KBPS;
use hd60::recovery::{Action, next_action};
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
enum Cmd {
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
        /// Print progress.
        #[arg(short, long)]
        verbose: bool,
    },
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

fn main() -> ExitCode {
    let Cmd::Record {
        mode: mode_arg,
        bitrate,
        firmware: fw_path,
        output,
        verbose,
    } = Cli::parse().cmd;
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
    let cfg = SessionConfig {
        mode: mode(&mode_arg).expect("validated by clap"),
        bitrate_kbps: bitrate,
        firmware,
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
        // A failure after streaming started is a fresh problem, not one more failed start.
        attempt = if streamed { 1 } else { attempt + 1 };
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
