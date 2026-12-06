//! "Elgato HD60 Audio": a PipeWire audio source fed from an [`AudioRing`].

use crate::audio::{AudioRing, CHANNELS, RATE};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::StreamState;
use spa::pod::Pod;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

/// PipeWire node name and the description apps show.
pub const NODE_NAME: &str = "hd60_audio";
pub const DESCRIPTION: &str = "Elgato HD60 Audio";
/// Quantum PipeWire is asked for: 10 ms at 48 kHz.
const LATENCY: &str = "480/48000";
const SAMPLE_BYTES: usize = size_of::<f32>();

pub struct PipeWireSource {
    in_use: Arc<AtomicBool>,
    quit: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl PipeWireSource {
    /// Creates the source node on its own PipeWire thread; it plays whatever lands in `ring`
    /// (silence when empty).
    pub fn start(ring: Arc<AudioRing>) -> Result<Self, String> {
        let in_use = Arc::new(AtomicBool::new(false));
        let (quit_tx, quit_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let flag = in_use.clone();
        let thread = std::thread::Builder::new()
            .name("hd60-pipewire".into())
            .spawn(move || {
                if let Err(e) = run(ring, flag, quit_rx, &ready_tx) {
                    let _ = ready_tx.send(Err(e.to_string()));
                }
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(PipeWireSource {
                in_use,
                quit: quit_tx,
                thread: Some(thread),
            }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("PipeWire thread exited".into()),
        }
    }

    /// Whether an app is currently recording from the source.
    pub fn in_use(&self) -> bool {
        self.in_use.load(Ordering::Relaxed)
    }
}

impl Drop for PipeWireSource {
    fn drop(&mut self) {
        let _ = self.quit.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(
    ring: Arc<AudioRing>,
    in_use: Arc<AtomicBool>,
    quit: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), pw::Error> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let stream = pw::stream::StreamBox::new(
        &core,
        DESCRIPTION,
        properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Production",
            *pw::keys::MEDIA_CLASS => "Audio/Source",
            *pw::keys::NODE_NAME => NODE_NAME,
            *pw::keys::NODE_DESCRIPTION => DESCRIPTION,
            *pw::keys::NODE_LATENCY => LATENCY,
            *pw::keys::AUDIO_CHANNELS => "2",
        },
    )?;
    let stride = SAMPLE_BYTES * CHANNELS as usize;
    let mut scratch: Vec<f32> = Vec::new();
    let _listener = stream
        .add_local_listener_with_user_data(())
        .state_changed(move |_, _, _old, new| {
            in_use.store(matches!(new, StreamState::Streaming), Ordering::Relaxed);
        })
        .process(move |stream, _| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            // Fill only what the graph asked for this cycle (the buffer itself is larger);
            // writing more would drain the ring faster than real time.
            let requested = buffer.requested() as usize;
            let datas = buffer.datas_mut();
            let data = &mut datas[0];
            let mut n_bytes = 0;
            if let Some(slice) = data.data() {
                let capacity = slice.len() / stride;
                let frames = if requested == 0 {
                    capacity
                } else {
                    requested.min(capacity)
                };
                let slice = &mut slice[..frames * stride];
                scratch.resize(frames * CHANNELS as usize, 0.0);
                ring.pop_into(&mut scratch);
                for (dst, s) in slice
                    .as_chunks_mut::<SAMPLE_BYTES>()
                    .0
                    .iter_mut()
                    .zip(&scratch)
                {
                    dst.copy_from_slice(&s.to_le_bytes());
                }
                n_bytes = frames * stride;
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride as _;
            *chunk.size_mut() = n_bytes as _;
        })
        .register()?;

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(RATE);
    info.set_channels(CHANNELS);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Format,
            id: spa::sys::SPA_PARAM_EnumFormat,
            properties: info.into(),
        }),
    )
    .expect("serialize audio format")
    .0
    .into_inner();
    let mut params = [Pod::from_bytes(&values).expect("valid pod")];
    // No AUTOCONNECT: this is a source for apps to record from, not a stream to play somewhere.
    stream.connect(
        spa::utils::Direction::Output,
        None,
        pw::stream::StreamFlags::MAP_BUFFERS | pw::stream::StreamFlags::RT_PROCESS,
        &mut params,
    )?;

    let ml = mainloop.clone();
    let _quit = quit.attach(mainloop.loop_(), move |()| ml.quit());
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}
