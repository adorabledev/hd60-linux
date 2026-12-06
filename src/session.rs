//! One capture session: boot if needed → init → stream → clean shutdown.

use crate::device::{Card, DeviceError};
use crate::firmware::Firmware;
use crate::ops::Mode;
use crate::transport::{Transport, UsbError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long one wait for stream data may take before re-checking the stop flag.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

pub struct SessionConfig {
    pub mode: &'static Mode,
    pub encoder: crate::protocol::EncoderSettings,
    pub firmware: Firmware,
}

/// Why a session ended without error. Both mean the card was shut down cleanly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEnd {
    /// The stop flag was set (Ctrl+C, SIGTERM).
    Stopped,
    /// The sink refused data (e.g. the reader closed the pipe).
    SinkClosed,
}

/// A source of MPEG-TS chunks; `Ok(None)` means no data arrived within `timeout`.
pub trait TsSource {
    fn next(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, UsbError>;
}

/// Runs one session. `sink` returns `false` to end the session. A shutdown is attempted before
/// returning `Ok` (its failure is logged, not returned); after a stream error it is skipped,
/// because the card is gone or wedged.
pub fn run_session<T: Transport, S: TsSource>(
    card: &mut Card<T>,
    src: &mut S,
    cfg: &SessionConfig,
    sink: &mut dyn FnMut(&[u8]) -> bool,
    stop: &AtomicBool,
) -> Result<SessionEnd, DeviceError> {
    if card.is_booted()? {
        log::info!("card firmware already running");
    } else {
        log::info!(
            "uploading firmware ({} records)",
            cfg.firmware.records.len()
        );
        card.boot(&cfg.firmware)?;
    }
    let end = if !card.run(cfg.mode.seq, &cfg.encoder, stop)? {
        SessionEnd::Stopped
    } else {
        loop {
            if stop.load(Ordering::Relaxed) {
                break SessionEnd::Stopped;
            }
            match src.next(POLL_INTERVAL) {
                Ok(Some(chunk)) if !sink(&chunk) => break SessionEnd::SinkClosed,
                Ok(_) => {}
                Err(source) => return Err(DeviceError::Usb { step: None, source }),
            }
        }
    };
    // The session already ended for a reason the caller asked for; a failed power-down must not
    // turn that into an error (a closed pipe would otherwise re-init the card in a loop).
    if let Err(e) = card.shutdown() {
        log::warn!("card shutdown failed: {e}");
    }
    Ok(end)
}
