//! One capture session: boot if needed → init → stream → clean shutdown.

use crate::device::{Card, DeviceError};
use crate::firmware::Firmware;
use crate::input::{InputFormat, detect};
use crate::ops::Mode;
use crate::transport::{Transport, UsbError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long one wait for stream data may take before re-checking the stop flag.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone)]
pub struct SessionConfig {
    /// The output mode the user chose (an input may require another; see [`Self::effective`]).
    pub mode: &'static Mode,
    /// The user's encoder settings (bitrate, `--param`s).
    pub encoder: crate::protocol::EncoderSettings,
    pub firmware: Firmware,
    /// The HDMI input format to set up for.
    pub input: &'static InputFormat,
    /// Measure the input after setup and reconfigure if it is another supported format.
    pub auto_input: bool,
    /// How often the input is re-measured while streaming (with `auto_input`).
    pub input_recheck: Duration,
    /// Called with what input detection finds (see [`InputEvent`]).
    pub input_events: Option<InputListener>,
}

/// What input detection reports to [`SessionConfig::input_events`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// The receiver measured this supported format.
    Measured(&'static InputFormat),
    /// The card is about to be set up again for this format (frames pause for a few seconds).
    Reconfiguring(&'static InputFormat),
}

/// Receiver of [`InputEvent`]s; called from the capture thread.
pub type InputListener = std::sync::Arc<dyn Fn(InputEvent) + Send + Sync>;

/// Default for [`SessionConfig::input_recheck`].
pub const INPUT_RECHECK: Duration = Duration::from_secs(2);

impl SessionConfig {
    /// The mode and encoder settings actually used: the input's required mode and timing
    /// overrides, with the user's own `--param`s last so they win.
    pub fn effective(&self) -> (&'static Mode, crate::protocol::EncoderSettings) {
        let mode = self
            .input
            .output_mode()
            .and_then(crate::init_seq::mode)
            .unwrap_or(self.mode);
        let mut params = self.input.overrides();
        params.extend(self.encoder.params.iter().copied());
        (
            mode,
            crate::protocol::EncoderSettings {
                bitrate_kbps: self.encoder.bitrate_kbps,
                params,
            },
        )
    }

    /// This configuration for another input format.
    pub fn with_input(&self, input: &'static InputFormat) -> SessionConfig {
        SessionConfig {
            input,
            ..self.clone()
        }
    }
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

/// Measures the HDMI input and, if it is another supported format than `current`, sets the card
/// up again for it. Returns `Ok(false)` if `stop` interrupted the new setup.
fn follow_input<T: Transport>(
    card: &mut Card<T>,
    cfg: &SessionConfig,
    current: &mut &'static InputFormat,
    stop: &AtomicBool,
) -> Result<bool, DeviceError> {
    let Some(found) = detect(card.input_signature()?) else {
        return Ok(true);
    };
    let emit = |e| {
        if let Some(listener) = &cfg.input_events {
            listener(e);
        }
    };
    emit(InputEvent::Measured(found));
    if found == *current {
        return Ok(true);
    }
    log::info!(
        "input is {} (set up for {}): reconfiguring",
        found.name,
        current.name
    );
    emit(InputEvent::Reconfiguring(found));
    card.shutdown()?;
    *current = found;
    let (mode, encoder) = cfg.with_input(found).effective();
    card.run(mode.seq, &encoder, stop)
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
    let (mode, encoder) = cfg.effective();
    let mut ready = card.run(mode.seq, &encoder, stop)?;
    let mut current = cfg.input;
    if ready && cfg.auto_input {
        ready = follow_input(card, cfg, &mut current, stop)?;
    }
    let mut last_check = Instant::now();
    let end = if !ready {
        SessionEnd::Stopped
    } else {
        loop {
            if stop.load(Ordering::Relaxed) {
                break SessionEnd::Stopped;
            }
            if cfg.auto_input && last_check.elapsed() >= cfg.input_recheck {
                last_check = Instant::now();
                if !follow_input(card, cfg, &mut current, stop)? {
                    break SessionEnd::Stopped;
                }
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
