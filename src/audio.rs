//! The card's audio: MPEG-1 Layer II in the TS → 48 kHz stereo float, buffered for PipeWire.

use ff::format::sample::{Sample, Type};
use ff::software::resampling;
use ff::util::channel_layout::ChannelLayout;
use ffmpeg_next as ff;
use std::collections::VecDeque;
use std::sync::Mutex;

pub const RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;

/// A small FIFO of interleaved stereo samples between the capture thread and PipeWire's real-time
/// callback. It never grows past `capacity` samples: when the consumer falls behind, the oldest
/// audio is dropped (latency stays bounded); when it runs dry, silence is played.
pub struct AudioRing {
    buf: Mutex<VecDeque<f32>>,
    capacity: usize,
}

impl AudioRing {
    /// `capacity` is in samples (all channels); it is rounded down to whole stereo frames.
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity & !1;
        AudioRing {
            buf: Mutex::new(VecDeque::with_capacity(capacity)),
            capacity,
        }
    }

    pub fn push(&self, samples: &[f32]) {
        let mut b = self.buf.lock().expect("audio ring");
        b.extend(samples.iter().copied());
        if b.len() > self.capacity {
            let len = b.len();
            let excess = (len - self.capacity)
                .next_multiple_of(CHANNELS as usize)
                .min(len);
            b.drain(..excess);
        }
    }

    /// Fills `out` (whole stereo frames first, silence after); returns the samples that were real.
    pub fn pop_into(&self, out: &mut [f32]) -> usize {
        let mut b = self.buf.lock().expect("audio ring");
        let n = b.len().min(out.len()) & !1;
        for (dst, src) in out.iter_mut().zip(b.drain(..n)) {
            *dst = src;
        }
        out[n..].fill(0.0);
        n
    }

    /// Like [`pop_into`](Self::pop_into) but for PipeWire's real-time thread: it never waits.
    /// If the capture thread holds the ring right now, this cycle plays silence instead.
    pub fn pop_into_realtime(&self, out: &mut [f32]) -> usize {
        let Ok(mut b) = self.buf.try_lock() else {
            out.fill(0.0);
            return 0;
        };
        let n = b.len().min(out.len()) & !1;
        for (dst, src) in out.iter_mut().zip(b.drain(..n)) {
            *dst = src;
        }
        out[n..].fill(0.0);
        n
    }

    /// Runs `f` while holding the ring's lock (for tests of contention).
    #[doc(hidden)]
    pub fn with_lock_held(&self, f: impl FnOnce()) {
        let _guard = self.buf.lock().expect("audio ring");
        f();
    }

    pub fn clear(&self) {
        self.buf.lock().expect("audio ring").clear();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no MP2 decoder available")]
    NoDecoder,
    #[error("FFmpeg: {0}")]
    Ffmpeg(#[from] ff::Error),
}

pub struct AudioDecoder {
    dec: ff::decoder::Audio,
    resampler: Option<(resampling::Context, (ff::format::Sample, u64, u32))>,
    decoded: ff::frame::Audio,
    converted: ff::frame::Audio,
}

impl AudioDecoder {
    pub fn new() -> Result<Self, AudioError> {
        crate::video::init_ffmpeg();
        let codec = ff::decoder::find(ff::codec::Id::MP2).ok_or(AudioError::NoDecoder)?;
        let dec = ff::codec::context::Context::new_with_codec(codec)
            .decoder()
            .audio()?;
        Ok(AudioDecoder {
            dec,
            resampler: None,
            decoded: ff::frame::Audio::empty(),
            converted: ff::frame::Audio::empty(),
        })
    }

    /// Decodes one audio PES payload; `on_samples` gets interleaved 48 kHz stereo f32 samples.
    pub fn decode(
        &mut self,
        data: &[u8],
        on_samples: &mut dyn FnMut(&[f32]),
    ) -> Result<(), AudioError> {
        if let Err(e) = self.dec.send_packet(&ff::Packet::copy(data)) {
            log::debug!("audio decode error (skipped): {e}");
            return Ok(());
        }
        while self.dec.receive_frame(&mut self.decoded).is_ok() {
            // (Re)build the resampler if the input format changes mid-stream.
            let key = (
                self.decoded.format(),
                self.decoded.channel_layout().bits(),
                self.decoded.rate(),
            );
            if self.resampler.as_ref().is_none_or(|(_, k)| *k != key) {
                let ctx = resampling::Context::get(
                    self.decoded.format(),
                    self.decoded.channel_layout(),
                    self.decoded.rate(),
                    Sample::F32(Type::Packed),
                    ChannelLayout::STEREO,
                    RATE,
                )?;
                self.resampler = Some((ctx, key));
            }
            let (r, _) = self.resampler.as_mut().expect("just set");
            r.run(&self.decoded, &mut self.converted)?;
            let n = self.converted.samples() * CHANNELS as usize;
            let bytes = &self.converted.data(0)[..n * 4];
            let samples: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_ne_bytes(*b))
                .collect();
            on_samples(&samples);
        }
        Ok(())
    }
}
