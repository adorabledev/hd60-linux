# Architecture

hd60-linux is a userspace driver in Rust. It talks to the card over USB (no kernel driver),
decodes what the card sends, and publishes it through standard Linux interfaces.

```
                       ┌──────────────────────────── hd60d (one per user) ────────────────────────────┐
 HD60 ──USB──► usb ──► device ──► session ──TS bytes──► ts (demux) ──H.264──► video (decode) ──► picture (classify)
 (0fd9:005c)   (nusb)  (boot,      (setup, input        │                                              │
                        replay,     detection,          └──MP2──► audio (decode) ──► AudioRing ──► pwsource ──► PipeWire "Elgato HD60 Audio"
                        shutdown)   streaming)                                                          │
                                                            frames ──► loopback ──► /dev/video60 "Elgato HD60"
                                    supervisor (pure state machine): when to run the card, what to show
                       └──────────────────────────────────────────────────────────────────────────────┘
 hd60 record: usb ► device ► session ► file/stdout (the card's own TS, untouched)
```

## Why userspace, why these interfaces

- The card sends compressed H.264. A kernel driver could only expose that compressed stream, which
  most apps can't use; and a bug there could take the machine down. In userspace the stream is
  decoded and published as an ordinary YUYV camera.
- **v4l2loopback** makes the decoded frames a real V4L2 camera that every app understands, and
  PipeWire picks it up as a camera too. **PipeWire** carries the audio as a normal microphone.

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `protocol` | USB constants, I²C framing, encoder-parameter (de)scrambling, `EncoderSettings` |
| `firmware` | the bridge firmware image: parsing, validation, extraction from Elgato's library |
| `ops`, `init_seq` | the recorded init sequences (generated from hd60-macos by `tools/gen_init_seq.py`) |
| `transport`, `fake` | the USB seam: a `Transport` trait, and a scripted fake card for tests |
| `usb` | the real card through nusb (usbfs): control/bulk transfers, TS streaming |
| `device` | one card: boot, init replay, shutdown handshake, receiver measurement |
| `input` | HDMI input formats, their timing overrides, detection from the receiver's measurement |
| `session` | one capture session: boot → setup → (re)detect input → stream → clean shutdown |
| `recovery` | what to do after a failed session (retry, USB reset, ask for a replug, give up) |
| `ts` | a small MPEG-TS demuxer that releases each frame as soon as its last packet arrives |
| `video` | H.264 → YUYV via FFmpeg (CPU by default; NVDEC optional), keyframes-only mode |
| `audio` | MP2 → 48 kHz stereo float, and the bounded `AudioRing` for PipeWire |
| `picture` | live / no-signal / blank classification, status screens |
| `loopback` | the v4l2loopback producer: format, frames, client-usage events |
| `pwsource` | the PipeWire audio source; "in use" from the links attached to it |
| `supervisor` | the policy state machine (below) and `SessionSlots` |
| `capture` | glue for the daemon: one session's frames and audio to the outputs |

Binaries: `src/bin/hd60.rs` (`record`, `firmware`, `doctor`, `probe`) and `src/bin/hd60d.rs` (the
service).

## The daemon

`hd60d` runs as a systemd user service (`Type=notify`). It writes a first status frame and then
signals readiness; the unit is ordered before WirePlumber, because v4l2loopback only presents the
device as a camera after the first frame and WirePlumber checks devices only at start.

The main loop wakes for each decoded frame (or every 50-500 ms when idle) and:

1. reads camera usage events from v4l2loopback (`V4L2_EVENT_PRI_CLIENT_USAGE`, subscribed with
   `SEND_INITIAL` so a restarted daemon sees apps already streaming) and the microphone's usage
   from PipeWire;
2. feeds events to the **supervisor** and executes its commands (start or stop a capture session
   thread);
3. writes either the newest live frame or the current status screen to the camera.

### The supervisor

A pure state machine (`src/supervisor.rs`) that takes events with timestamps and returns commands,
so every policy is unit-tested without hardware:

- **On demand:** start a session when the camera or microphone is used; stop it 5 s after the last
  user leaves (a returning user within 5 s cancels the stop).
- **No signal / blank:** show the status; after 6 s re-initialise the card (it notices a newly
  connected source only during setup).
- **Watchdog:** a session that delivers no frame within 8 s of starting, or stops delivering for
  3 s, counts as "no signal".
- **Errors:** show what to do (from `recovery`), retry after 2 s.
- **Switching input:** while a session sets the card up for a newly measured format, show
  "Switching to … input" and restart the first-frame allowance.
- Session ids make late events from an old session harmless; `SessionSlots` makes a new session
  wait until the previous one has released the USB interface.

### Signal classification

From raw luma (`src/picture.rs`): the card's HDCP blanking is luma **0** on every pixel, its
no-signal screen **29**, real black content **16**. So "blank" is only luma ≈ 0, and dark scenes
are never mistaken for HDCP. Black frames after a live picture are always treated as content.

### Input detection

The HDMI receiver measures the incoming signal; `Card::input_signature` reads it through the
encoder bridge and `input::detect` maps it to a format. A session measures right after setup and
every 2 s while streaming, and sets the card up again (≈4 s) when the format changed. The daemon
remembers the last measured format for the next session. See [protocol.md](protocol.md#input-timing-and-detection).

## Latency budget

About 0.3 s from source to app, measured with `scripts/measure-latency.py`. Almost all of it is
the card's encoder (B-frames, rate control). On the host side the demuxer releases a frame on its
last packet, USB transfers are 16 KB so data arrives continuously, frames are decoded on the CPU
(≈60 ms faster than NVDEC) and the newest frame always wins.

## Testing

- `cargo test`: everything above the USB layer runs against `FakeCard`, which simulates the
  firmware boot, the I²C engine, receiver registers and the shutdown handshake. The real init
  tables are replayed in full. Media code is tested on a small committed fixture
  (`tests/fixtures/tiny.ts`) and against an FFmpeg reference decode.
- `cargo test -- --ignored`: hardware tests (the card, v4l2loopback, PipeWire, NVDEC, real
  recordings).
- Tools for end-to-end checks with a PC's own GPU as the HDMI source: see
  [development.md](development.md).
