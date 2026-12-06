//! H.264 → YUYV frames, on the GPU (NVDEC via `h264_cuvid`) when available, else in software.

use ff::codec::{self, Flags};
use ff::format::Pixel;
use ff::software::scaling;
use ffmpeg_next as ff;
use std::sync::Once;

#[derive(Debug, thiserror::Error)]
pub enum VideoError {
    #[error("no H.264 decoder available")]
    NoDecoder,
    #[error("FFmpeg: {0}")]
    Ffmpeg(#[from] ff::Error),
}

static INIT: Once = Once::new();

/// Initialises FFmpeg once per process (and silences its own logging).
pub fn init_ffmpeg() {
    INIT.call_once(|| {
        ff::init().expect("FFmpeg initialises");
        ff::log::set_level(ff::log::Level::Fatal);
    });
}

pub struct VideoDecoder {
    dec: ff::decoder::Video,
    backend: &'static str,
    out_w: u32,
    out_h: u32,
    scaler: Option<(scaling::Context, (Pixel, u32, u32))>,
    decoded: ff::frame::Video,
    scaled: ff::frame::Video,
    out: Vec<u8>,
    errors_logged: bool,
}

impl VideoDecoder {
    /// A decoder producing `out_w`×`out_h` YUYV frames. With `prefer_hw`, NVDEC is tried first.
    pub fn new(out_w: u32, out_h: u32, prefer_hw: bool) -> Result<Self, VideoError> {
        init_ffmpeg();
        let candidates: &[&'static str] = if prefer_hw {
            &["h264_cuvid", "h264"]
        } else {
            &["h264"]
        };
        for &name in candidates {
            let Some(codec) = ff::decoder::find_by_name(name) else {
                continue;
            };
            let mut ctx = codec::context::Context::new_with_codec(codec);
            ctx.set_flags(Flags::LOW_DELAY);
            match ctx.decoder().video() {
                Ok(dec) => {
                    return Ok(VideoDecoder {
                        dec,
                        backend: name,
                        out_w,
                        out_h,
                        scaler: None,
                        decoded: ff::frame::Video::empty(),
                        scaled: ff::frame::Video::empty(),
                        out: vec![0; out_w as usize * out_h as usize * 2],
                        errors_logged: false,
                    });
                }
                Err(e) => log::info!("decoder {name} unavailable: {e}"),
            }
        }
        Err(VideoError::NoDecoder)
    }

    /// The FFmpeg decoder in use: `h264_cuvid` (GPU) or `h264` (CPU).
    pub fn backend(&self) -> &'static str {
        self.backend
    }

    /// Decodes one access unit; `on_frame` gets every finished frame as packed YUYV.
    /// Undecodable input is logged (once) and skipped, never fatal.
    pub fn decode(
        &mut self,
        au: &[u8],
        pts: Option<i64>,
        on_frame: &mut dyn FnMut(&[u8]),
    ) -> Result<(), VideoError> {
        let mut packet = ff::Packet::copy(au);
        packet.set_pts(pts);
        if let Err(e) = self.dec.send_packet(&packet) {
            self.note_error(e);
        }
        self.drain(on_frame)
    }

    /// Emits frames still held by the decoder (end of stream).
    pub fn flush(&mut self, on_frame: &mut dyn FnMut(&[u8])) -> Result<(), VideoError> {
        let _ = self.dec.send_eof();
        self.drain(on_frame)
    }

    fn note_error(&mut self, e: ff::Error) {
        if !self.errors_logged {
            log::warn!("H.264 decode error (skipping damaged data): {e}");
            self.errors_logged = true;
        }
    }

    fn drain(&mut self, on_frame: &mut dyn FnMut(&[u8])) -> Result<(), VideoError> {
        loop {
            match self.dec.receive_frame(&mut self.decoded) {
                Ok(()) => {
                    self.convert()?;
                    on_frame(&self.out);
                }
                Err(ff::Error::Other { errno }) if errno == ff::util::error::EAGAIN => {
                    return Ok(());
                }
                Err(ff::Error::Eof) => return Ok(()),
                Err(e) => {
                    self.note_error(e);
                    return Ok(());
                }
            }
        }
    }

    /// Scales/converts the decoded frame into `self.out` (tightly packed YUYV).
    fn convert(&mut self) -> Result<(), VideoError> {
        let key = (
            self.decoded.format(),
            self.decoded.width(),
            self.decoded.height(),
        );
        if self.scaler.as_ref().is_none_or(|(_, k)| *k != key) {
            let ctx = scaling::Context::get(
                key.0,
                key.1,
                key.2,
                Pixel::YUYV422,
                self.out_w,
                self.out_h,
                scaling::Flags::BILINEAR,
            )?;
            self.scaler = Some((ctx, key));
        }
        let (scaler, _) = self.scaler.as_mut().expect("just set");
        scaler.run(&self.decoded, &mut self.scaled)?;
        let row = self.out_w as usize * 2;
        let stride = self.scaled.stride(0);
        let src = self.scaled.data(0);
        for (y, dst) in self.out.chunks_exact_mut(row).enumerate() {
            dst.copy_from_slice(&src[y * stride..y * stride + row]);
        }
        Ok(())
    }
}
