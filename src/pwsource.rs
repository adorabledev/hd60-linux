//! "Elgato HD60 Audio": a PipeWire audio source fed from an [`AudioRing`].

use crate::audio::{AudioRing, CHANNELS, RATE};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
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

/// Which links leave our node (by id), learned from the registry.
#[derive(Default)]
struct LinkTracker {
    node: Option<u32>,
    /// link id -> output node id of every link seen (ours are counted once the node is known).
    links: std::collections::HashMap<u32, Option<u32>>,
}

impl LinkTracker {
    fn link_added(&mut self, id: u32, output_node: Option<u32>) {
        self.links.insert(id, output_node);
    }
    fn removed(&mut self, id: u32) {
        self.links.remove(&id);
        if self.node == Some(id) {
            self.node = None;
        }
    }
    fn in_use(&self) -> bool {
        self.node
            .is_some_and(|n| self.links.values().any(|o| *o == Some(n)))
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
            // Never become the default microphone: apps that record "the default mic" (OBS's
            // Mic/Aux, browsers) would otherwise latch onto it and keep the card running.
            "priority.session" => "1",
            "priority.driver" => "1",
        },
    )?;
    let stride = SAMPLE_BYTES * CHANNELS as usize;
    // Room for PipeWire's largest quantum (8192 frames) so the RT callback never allocates.
    let mut scratch: Vec<f32> = vec![0.0; 8192 * CHANNELS as usize];
    let _listener = stream
        .add_local_listener_with_user_data(())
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
                // Preallocated (see below); a quantum larger than that is clamped, never allocated here.
                let frames = frames.min(scratch.len() / CHANNELS as usize);
                ring.pop_into_realtime(&mut scratch[..frames * CHANNELS as usize]);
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

    // "In use" = at least one link leaves our node. (Stream state is not usable for this: an
    // unlinked stream node keeps running while anything else drives the graph.)
    let registry = core.get_registry_rc()?;
    let tracked = std::rc::Rc::new(std::cell::RefCell::new(LinkTracker::default()));
    let (t_add, t_remove) = (tracked.clone(), tracked.clone());
    let (flag_add, flag_remove) = (in_use.clone(), in_use);
    let _registry_listener = registry
        .add_listener_local()
        .global(move |g| {
            let Some(props) = g.props else { return };
            let mut t = t_add.borrow_mut();
            match g.type_ {
                pw::types::ObjectType::Node if props.get("node.name") == Some(NODE_NAME) => {
                    t.node = Some(g.id)
                }
                pw::types::ObjectType::Link => {
                    let output = props.get("link.output.node").and_then(|v| v.parse().ok());
                    t.link_added(g.id, output);
                }
                _ => {}
            }
            flag_add.store(t.in_use(), Ordering::Relaxed);
        })
        .global_remove(move |id| {
            let mut t = t_remove.borrow_mut();
            t.removed(id);
            flag_remove.store(t.in_use(), Ordering::Relaxed);
        })
        .register();

    let ml = mainloop.clone();
    let _quit = quit.attach(mainloop.loop_(), move |()| ml.quit());
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}
