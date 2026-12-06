//! `hd60d`: the Elgato HD60 as a camera. Writes status screens to the v4l2loopback device and
//! runs the card while any app streams from it.

use clap::Parser;
use hd60::audio::{AudioDecoder, AudioRing, CHANNELS, RATE};
use hd60::capture::{self, AudioSink, CaptureConfig, FrameOut, error_message, geometry};
use hd60::device::DeviceError;
use hd60::firmware::{self, Firmware};
use hd60::init_seq::{MODES, mode};
use hd60::loopback::Loopback;
use hd60::picture::{Signal, render_status};
use hd60::protocol::{EncoderSettings, MAX_BITRATE_KBPS};
use hd60::pwsource::PipeWireSource;
use hd60::session::{InputEvent, SessionConfig};
use hd60::supervisor::{Command, Event, SessionSlots, Status, Supervisor, SupervisorConfig};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Status screens are rewritten this often while an app watches (≥5 fps keeps it responsive)...
const STATUS_INTERVAL: Duration = Duration::from_millis(100);
/// ...and this often while nobody does, to keep the device a camera at almost no cost.
const IDLE_STATUS_INTERVAL: Duration = Duration::from_secs(1);
/// Exit code for "no firmware installed" (systemd must not restart-loop on it).
const EXIT_NO_FIRMWARE: u8 = 3;
/// Audio buffered between the card and PipeWire at most (older audio is dropped).
const AUDIO_BUFFER: Duration = Duration::from_millis(100);

#[derive(Parser)]
#[command(
    name = "hd60d",
    version,
    about = "Elgato HD60 (0fd9:005c) as a V4L2 camera, started on demand"
)]
struct Args {
    /// Output mode, produced by the card's hardware scaler.
    #[arg(short, long, default_value = "1080p60", value_parser = mode_name)]
    mode: String,
    /// Average bitrate in kbit/s (1-40000); default: Elgato's (~40000).
    #[arg(short, long, value_parser = clap::value_parser!(u32).range(1..=MAX_BITRATE_KBPS as i64))]
    bitrate: Option<u32>,
    /// Firmware image (default: $XDG_DATA_HOME/hd60/hd60-bridge.bin).
    #[arg(long)]
    firmware: Option<PathBuf>,
    /// v4l2loopback device to publish on.
    #[arg(long, default_value = "/dev/video60")]
    device: PathBuf,
    /// Decode on the GPU (NVDEC): less CPU, but ~60 ms more latency than the default CPU decoder.
    #[arg(long)]
    hw_decode: bool,
    /// HDMI input format: auto (measured at each start), or 1080p, 720p60, 720p50, 576p50.
    #[arg(long, default_value = "auto", value_parser = input_name)]
    input: String,
    /// Print progress.
    #[arg(short, long)]
    verbose: bool,
    /// Advanced: override an encoder parameter, REG=VALUE (register hex, e.g. 5d7b=1000).
    /// Unknown values can make the card stop responding until it is replugged.
    #[arg(long = "param", value_name = "REG=VALUE", value_parser = EncoderSettings::parse_param)]
    params: Vec<(u16, u32)>,
}

fn mode_name(s: &str) -> Result<String, String> {
    mode(s).map(|m| m.name.to_string()).ok_or_else(|| {
        format!(
            "one of: {}",
            MODES.iter().map(|m| m.name).collect::<Vec<_>>().join(", ")
        )
    })
}

fn input_name(s: &str) -> Result<String, String> {
    if s == "auto" || hd60::input::input(s).is_some() {
        Ok(s.to_string())
    } else {
        Err(format!(
            "auto or one of: {}",
            hd60::input::INPUTS
                .iter()
                .map(|i| i.name)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }
}

fn status_lines(s: &Status) -> Vec<String> {
    let mut l = vec!["Elgato HD60".to_string()];
    match s {
        Status::Idle | Status::Starting => l.push("Starting…".into()),
        Status::NoSignal => {
            l.push("No HDMI signal".into());
            l.push("Check the source is on and connected to HDMI IN".into());
        }
        Status::Blank => {
            l.push("Picture is blank".into());
            l.push("Turn HDCP off on the console, then replug HDMI".into());
            l.push("Supported inputs: 1080p, 720p and 576p".into());
        }
        Status::Switching(input) => l.push(format!("Switching to {input} input…")),
        Status::Error(msg) => {
            l.push("Card error".into());
            l.push(msg.clone());
        }
    }
    l
}

/// A finished capture session: its id and outcome.
type SessionEnd = (u64, Result<(), DeviceError>);

fn audio_sink(ring: &Option<Arc<AudioRing>>) -> Option<AudioSink> {
    let ring = ring.clone()?;
    let mut dec = match AudioDecoder::new() {
        Ok(d) => d,
        Err(e) => {
            log::warn!("no audio: {e}");
            return None;
        }
    };
    Some(Box::new(move |pes| {
        let _ = dec.decode(&pes.data, &mut |samples| ring.push(samples));
    }))
}

fn spawn_session(
    id: u64,
    cfg: Arc<CaptureConfig>,
    frames: &FrameOut,
    audio: &Option<Arc<AudioRing>>,
    picture_wanted: &Arc<AtomicBool>,
    attempt: u32,
    ended: &Sender<SessionEnd>,
) -> Running {
    let picture_wanted = picture_wanted.clone();
    log::info!("starting card session {id}");
    let audio = audio.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let frames = FrameOut {
        session: id,
        ..frames.clone()
    };
    let (tx, s) = (ended.clone(), stop.clone());
    let thread = std::thread::Builder::new()
        .name(format!("hd60-session-{id}"))
        .spawn(move || {
            // A panic must still end the session, or its slot would block every later start.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                capture::run(
                    &cfg,
                    &s,
                    &frames,
                    audio_sink(&audio),
                    &picture_wanted,
                    attempt,
                )
            }))
            .unwrap_or_else(|_| {
                Err(DeviceError::Usb {
                    step: None,
                    source: hd60::transport::UsbError::Io("capture thread crashed".into()),
                })
            });
            let _ = tx.send((id, r));
        })
        .expect("spawn session thread");
    Running { stop, thread }
}

/// Tells systemd (Type=notify) that the camera is open, so units ordered after hd60d (WirePlumber)
/// see /dev/video60 as a camera. A no-op when not started by systemd.
fn notify_ready() {
    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let path = path.to_string_lossy().into_owned();
    let sock = match std::os::unix::net::UnixDatagram::unbound() {
        Ok(s) => s,
        Err(e) => return log::warn!("sd_notify: {e}"),
    };
    let sent = if let Some(abstract_name) = path.strip_prefix('@') {
        use std::os::linux::net::SocketAddrExt;
        std::os::unix::net::SocketAddr::from_abstract_name(abstract_name)
            .and_then(|a| sock.send_to_addr(b"READY=1", &a))
    } else {
        sock.send_to(b"READY=1", &path)
    };
    if let Err(e) = sent {
        log::warn!("sd_notify: {e}");
    }
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    env_logger::Builder::new()
        .filter_level(if args.verbose {
            log::LevelFilter::Info
        } else {
            log::LevelFilter::Warn
        })
        .init();
    let fw_path = args.firmware.clone().unwrap_or_else(firmware::default_path);
    let firmware = match Firmware::load(&fw_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("hd60d: {e}");
            eprintln!(
                "hd60d: install it with scripts/fetch-firmware.sh (or /usr/share/hd60/fetch-firmware.sh)"
            );
            // Distinct code: the unit's RestartPreventExitStatus stops systemd from retrying.
            return ExitCode::from(EXIT_NO_FIRMWARE);
        }
    };
    let (w, h, fps) = geometry(&args.mode).expect("validated mode");
    let mut camera = match Loopback::open(&args.device, w, h, fps) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "hd60d: cannot open {}: {e} (is v4l2loopback loaded? see packaging/)",
                args.device.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let quit = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        // A second signal while shutting down exits at once (if the card hangs on shutdown).
        signal_hook::flag::register_conditional_shutdown(sig, 1, Arc::clone(&quit))
            .expect("signal handler");
        signal_hook::flag::register(sig, Arc::clone(&quit)).expect("signal handler");
    }
    log::info!("publishing {w}x{h} on {}", args.device.display());

    let cfg = Arc::new(CaptureConfig {
        session: SessionConfig {
            mode: mode(&args.mode).expect("validated"),
            encoder: EncoderSettings {
                bitrate_kbps: args.bitrate,
                params: args.params.clone(),
            },
            firmware,
            input: hd60::input::input(&args.input).unwrap_or(&hd60::input::INPUTS[0]),
            auto_input: args.input == "auto",
            input_recheck: hd60::session::INPUT_RECHECK,
            input_events: None,
        },
        width: w,
        height: h,
        prefer_hw_decode: args.hw_decode,
    });
    let ring_len = (RATE * CHANNELS) as usize * AUDIO_BUFFER.as_millis() as usize / 1000;
    let audio_ring = Some(Arc::new(AudioRing::new(ring_len)));
    let audio_source = match PipeWireSource::start(audio_ring.clone().expect("ring")) {
        Ok(src) => {
            log::info!("audio source \"{}\" ready", hd60::pwsource::DESCRIPTION);
            Some(src)
        }
        Err(e) => {
            log::warn!("no PipeWire audio source ({e}); video only");
            None
        }
    };
    let audio_ring = if audio_source.is_some() {
        audio_ring
    } else {
        None
    };
    // v4l2loopback only presents the device as a camera after the first frame: write the idle
    // screen before telling systemd we're ready (WirePlumber probes right after).
    {
        let lines = status_lines(&Status::Idle);
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        if let Err(e) = camera.write_frame(&render_status(w as usize, h as usize, &refs)) {
            log::warn!("camera write: {e}");
        }
    }
    notify_ready();
    let (mut camera_in_use, mut in_use) = (false, false);
    let picture_wanted = Arc::new(AtomicBool::new(false));
    let (frame_tx, frame_rx) = std::sync::mpsc::sync_channel(2);
    let frames = FrameOut {
        session: 0,
        tx: frame_tx,
        pool: Arc::new(Mutex::new(Vec::new())),
    };
    let mut current_session = 0u64;
    let (ended_tx, ended_rx): (Sender<SessionEnd>, Receiver<SessionEnd>) = channel();
    // Input measurements from sessions: remembered for the next session (skipping a second
    // setup for non-1080p sources) and shown while the card is being set up again.
    let (input_tx, input_rx) = channel::<(u64, InputEvent)>();
    let mut last_input = cfg.session.input;
    let session_cfg =
        |id: u64, start_with: &'static hd60::input::InputFormat| -> Arc<CaptureConfig> {
            let mut c = (*cfg).clone();
            if c.session.auto_input {
                c.session.input = start_with;
            }
            let tx = input_tx.clone();
            c.session.input_events = Some(Arc::new(move |e| {
                let _ = tx.send((id, e));
            }));
            Arc::new(c)
        };
    let mut sessions: HashMap<u64, Running> = HashMap::new();
    let mut slots = SessionSlots::default();
    let mut sup = Supervisor::new(SupervisorConfig::default());
    let mut failures = 0u32;
    let mut status_cache: Option<(Status, Vec<u8>)> = None;
    let mut last_shown: Option<Status> = Some(Status::Idle);
    let mut last_status_write = Instant::now() - STATUS_INTERVAL;
    let frame_period = Duration::from_secs_f64(f64::from(fps.1) / f64::from(fps.0));
    let (mut taken, mut written, mut write_errors) = (0u32, 0u32, 0u32);
    let mut stats_at = Instant::now();

    while !quit.load(Ordering::Relaxed) {
        let mut events = Vec::new();
        // Wake for each frame while live; otherwise often enough to keep status screens flowing.
        let status_interval = if in_use {
            STATUS_INTERVAL
        } else {
            IDLE_STATUS_INTERVAL
        };
        let wait = if sup.showing_status().is_some() {
            status_interval / 2
        } else {
            frame_period * 2
        };
        let mut frame = frame_rx.recv_timeout(wait).ok();
        // If the writer fell behind, show the newest frame and recycle the older ones.
        while let Ok(newer) = frame_rx.try_recv() {
            if let Some((_, _, old)) = frame.replace(newer) {
                frames.pool.lock().expect("pool").push(old);
            }
        }
        let now = Instant::now();
        match camera.poll_usage(Duration::ZERO) {
            Ok(Some(u)) => {
                log::info!("camera {}", if u { "opened by an app" } else { "released" });
                camera_in_use = u;
            }
            Ok(None) => {}
            Err(e) => log::warn!("usage poll: {e}"),
        }
        picture_wanted.store(camera_in_use, Ordering::Relaxed);
        let audio_in_use = audio_source.as_ref().is_some_and(PipeWireSource::in_use);
        if (camera_in_use || audio_in_use) != in_use {
            in_use = camera_in_use || audio_in_use;
            let who = if camera_in_use && audio_in_use {
                "camera and audio"
            } else if camera_in_use {
                "camera"
            } else {
                "audio"
            };
            log::info!(
                "{}",
                if in_use {
                    format!("card needed by {who}")
                } else {
                    "card no longer needed".into()
                }
            );
            events.push(Event::Usage(in_use));
        }
        while let Ok((id, e)) = input_rx.try_recv() {
            match e {
                InputEvent::Measured(found) => last_input = found,
                InputEvent::Reconfiguring(found) => {
                    events.push(Event::Reconfiguring(id, found.name.into()))
                }
            }
        }
        while let Ok((id, result)) = ended_rx.try_recv() {
            if let Some(r) = sessions.remove(&id) {
                let _ = r.thread.join();
            }
            if let Some(next) = slots.ended(id) {
                sessions.insert(
                    next,
                    spawn_session(
                        next,
                        session_cfg(next, last_input),
                        &frames,
                        &audio_ring,
                        &picture_wanted,
                        failures + 1,
                        &ended_tx,
                    ),
                );
            }
            let result = result.map_err(|e| {
                failures = hd60::recovery::next_attempt(failures, &e, false);
                log::warn!("session {id}: {e}");
                error_message(&e, failures.max(1))
            });
            events.push(Event::SessionEnded(id, result));
        }
        if now.duration_since(stats_at) >= Duration::from_secs(5) {
            log::info!(
                "last 5 s: {taken} frames from the card, {written} written to the camera, {write_errors} write errors"
            );
            (taken, written, write_errors, stats_at) = (0, 0, 0, now);
        }
        // Frames from a session that has since been replaced are dropped.
        let frame = frame.filter(|(id, _, _)| *id == current_session);
        if let Some((id, signal, _)) = &frame {
            taken += 1;
            if *signal == Signal::Live {
                failures = 0;
            }
            events.push(Event::Frame(*id, *signal));
        }
        events.push(Event::Tick);

        for ev in events {
            for cmd in sup.handle(ev, now) {
                match cmd {
                    Command::StartSession(id) => {
                        current_session = id;
                        if slots.request_start(id) {
                            sessions.insert(
                                id,
                                spawn_session(
                                    id,
                                    session_cfg(id, last_input),
                                    &frames,
                                    &audio_ring,
                                    &picture_wanted,
                                    failures + 1,
                                    &ended_tx,
                                ),
                            );
                        } else {
                            log::info!(
                                "session {id} waits for the previous one to release the card"
                            );
                        }
                    }
                    Command::StopSession(id) => {
                        if let Some(ring) = &audio_ring {
                            ring.clear();
                        }
                        if slots.request_stop(id) {
                            log::info!("stopping card session {id}");
                            if let Some(r) = sessions.get(&id) {
                                r.stop.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
        }

        let shown = sup.showing_status().cloned();
        if shown != last_shown {
            log::info!(
                "camera now shows: {}",
                shown
                    .as_ref()
                    .map_or("live picture".to_string(), |s| format!("{s:?}"))
            );
            last_shown = shown;
        }
        let result = match (sup.showing_status(), &frame) {
            (None, Some((_, _, buf))) => {
                written += 1;
                camera.write_frame(buf)
            }
            (None, None) => Ok(()),
            (Some(status), _) => {
                if now.duration_since(last_status_write) >= status_interval
                    || status_cache.as_ref().is_none_or(|(s, _)| s != status)
                {
                    if status_cache.as_ref().is_none_or(|(s, _)| s != status) {
                        let lines = status_lines(status);
                        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
                        status_cache =
                            Some((status.clone(), render_status(w as usize, h as usize, &refs)));
                    }
                    last_status_write = now;
                    camera.write_frame(&status_cache.as_ref().expect("rendered").1)
                } else {
                    Ok(())
                }
            }
        };
        if let Err(e) = result {
            write_errors += 1;
            log::warn!("camera write: {e}");
        }
        if let Some((_, _, buf)) = frame {
            frames.pool.lock().expect("pool").push(buf);
        }
    }

    log::info!("shutting down");
    for r in sessions.values() {
        r.stop.store(true, Ordering::Relaxed);
    }
    for (_, r) in sessions.drain() {
        let _ = r.thread.join();
    }
    ExitCode::SUCCESS
}
