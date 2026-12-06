//! One capture session for the daemon: card → MPEG-TS → decoded frames, newest frame wins.

use crate::device::{Card, DeviceError};
use crate::picture::{Signal, classify};
use crate::recovery::{Action, next_action};
use crate::session::{SessionConfig, run_session};
use crate::ts::{Demuxer, Pes, StreamKind};
use crate::usb;
use crate::video::VideoDecoder;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

/// Camera size and frame rate `(num, den)` for an output mode.
pub fn geometry(mode: &str) -> Option<(u32, u32, (u32, u32))> {
    match mode {
        "1080p60" => Some((1920, 1080, (60000, 1001))),
        "1080p30" => Some((1920, 1080, (30000, 1001))),
        "720p60" => Some((1280, 720, (60000, 1001))),
        _ => None,
    }
}

/// What to tell the user on the camera after a failed session (`attempt` = consecutive failures).
pub fn error_message(err: &DeviceError, attempt: u32) -> String {
    match (err, next_action(err, attempt)) {
        (DeviceError::NotFound, _) => "Plug in the HD60 (rear USB port)".into(),
        (DeviceError::Busy, _) => "Another program is using the HD60".into(),
        (_, Action::WaitForReplug) => "Unplug the HD60 and plug it back in".into(),
        (_, Action::GiveUp) => err.to_string(),
        (_, Action::RetryNow | Action::ResetThenRetry) => "Reconnecting…".into(),
    }
}

/// Decoded frames on their way to the camera writer, with spare buffers coming back.
#[derive(Clone)]
pub struct FrameOut {
    /// The session these frames belong to.
    pub session: u64,
    pub tx: SyncSender<(u64, Signal, Vec<u8>)>,
    /// Buffers the writer is done with, reused to avoid a 4 MB allocation per frame.
    pub pool: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl FrameOut {
    /// Queues a copy of `frame`; drops it if the writer is behind (it only wants fresh frames).
    pub fn send(&self, signal: Signal, frame: &[u8]) -> bool {
        let mut buf = self.pool.lock().expect("pool").pop().unwrap_or_default();
        buf.clear();
        buf.extend_from_slice(frame);
        match self.tx.try_send((self.session, signal, buf)) {
            Ok(()) => true,
            Err(TrySendError::Full((_, _, buf)) | TrySendError::Disconnected((_, _, buf))) => {
                self.pool.lock().expect("pool").push(buf);
                false
            }
        }
    }
}

/// Where audio goes (phase 3); video frames go to the [`FrameOut`].
pub type AudioSink = Box<dyn FnMut(&Pes) + Send>;

#[derive(Clone)]
pub struct CaptureConfig {
    pub session: SessionConfig,
    pub width: u32,
    pub height: u32,
    pub prefer_hw_decode: bool,
}

impl CaptureConfig {
    /// This configuration for an HDMI input format (see [`SessionConfig::effective`]).
    pub fn for_input(&self, input: &'static crate::input::InputFormat) -> CaptureConfig {
        CaptureConfig {
            session: self.session.with_input(input),
            ..self.clone()
        }
    }
}

/// Runs one session until `stop` is set or the card fails. Frames go to `frames`; while
/// `picture_wanted` is false only keyframes are decoded (≈5 fps, enough for signal checks).
/// `attempt` (consecutive failures including this run) decides whether a failure resets USB.
pub fn run(
    cfg: &CaptureConfig,
    stop: &AtomicBool,
    frames: &FrameOut,
    mut audio: Option<AudioSink>,
    picture_wanted: &AtomicBool,
    attempt: u32,
) -> Result<(), DeviceError> {
    let nusb_card = usb::open()?;
    let mut src = nusb_card
        .ts_stream()
        .map_err(|source| DeviceError::Usb { step: None, source })?;
    let mut card = Card::new(nusb_card);
    let mut demux = Demuxer::new();
    let mut decoder =
        VideoDecoder::new(cfg.width, cfg.height, cfg.prefer_hw_decode).map_err(|e| {
            log::error!("{e}");
            DeviceError::Usb {
                step: None,
                source: crate::transport::UsbError::Io(e.to_string()),
            }
        })?;
    log::info!("decoding with {}", decoder.backend());
    let (w, h) = (cfg.width as usize, cfg.height as usize);
    let mut sink = |chunk: &[u8]| {
        for pes in demux.push(chunk) {
            match pes.kind {
                StreamKind::Video => {
                    // Nobody watching (microphone only): keyframes suffice for signal checks.
                    decoder.set_keyframes_only(!picture_wanted.load(Ordering::Relaxed));
                    let _ = decoder.decode(&pes.data, pes.pts, &mut |frame| {
                        frames.send(classify(frame, w, h), frame);
                    });
                }
                StreamKind::Audio => {
                    if let Some(a) = audio.as_mut() {
                        a(&pes);
                    }
                }
            }
        }
        true
    };
    let result = run_session(&mut card, &mut src, &cfg.session, &mut sink, stop).map(drop);
    // Same policy as the recorder: some failures are worth a USB port reset before the retry.
    if let Err(e) = &result
        && next_action(e, attempt) == Action::ResetThenRetry
    {
        drop(src);
        log::info!("resetting the HD60's USB port before retrying");
        if let Err(re) = card.into_inner().reset() {
            log::warn!("USB reset failed: {re}");
        }
    }
    result
}
