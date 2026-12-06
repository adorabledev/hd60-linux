# Hardware notes

Measurements on the original HD60 (`0fd9:005c`), Ubuntu 26.04 (kernel 7.0). Sources: a game
console, and a PC's own GPU feeding the card over HDMI (driven by the tools in
[development.md](development.md)). The protocol behind these is in [protocol.md](protocol.md).

## Input formats

| Input | Result |
|---|---|
| 1080p 60 / 59.94 / 50 / 29.97 / 25 | ✅ (Elgato's setup) |
| 720p 60 / 59.94 / 50 | ✅ with the 720p input timing and output mode |
| 576p 50 | ✅ with the 576p input timing, 720p output mode (upscaled) |
| 480p, 1080i | not tested |

- Verified pixel-exact with a 1-pixel border test pattern: the border lands on the first and last
  rows and columns of the captured frame.
- 720p input with the **1080p** output mode stays black (probably the scaler setting of chip
  `0x64`). Not needed: the camera scales to its size anyway.
- A 1080p source through the 720p setup is **cropped**, not black, so the input has to be
  measured, not guessed from the picture.

## Output modes

| Mode | Result |
|---|---|
| 1080p60 | 1920×1080 at 59.94 fps |
| 1080p30 | 1920×1080 at 29.97 fps (derived from 1080p60) |
| 720p60 | 1280×720 at 59.94 fps (derived from 1080p60) |

Elgato's traced 720p60 and 1080p30 sequences fail on replay (an HDMI-receiver re-init whose
input-lock poll never completes; the original hd60-macos driver fails at the same step).
Rebuilding them as the 1080p60 sequence plus the settings they change works.

## Signal behaviour

- A format change while the signal stays up is followed by the card itself; a 1080p ↔ 720p change
  still needs the input timing changed, which hd60-linux does on detection (≈4 s).
- A signal that *appears* after a no-signal period is only noticed during setup, so long-running
  sessions re-initialise after 6 s of no signal.
- HDCP: the card outputs luma 0 and silence. On consoles, turning HDCP off takes effect only after
  an HDMI replug.

## Frame rate and cadence

The encoder runs at 59.94 fps in hardware; the timing registers only change what the stream
claims (`--param 5d7b=1000` gives a stream that claims 60 fps but still steps at 59.94).
`scripts/frame-cadence.py` (a frame counter drawn on the source, read back from every captured
frame):

| Source | Perfect steps | Repeats | Drops |
|---|---|---|---|
| 60.000 Hz | 98.8 % | 14 | 2 (in ~22 s) |
| 59.94 Hz | 99.85 % | 1 | 1 |

## Latency

`scripts/measure-latency.py` (black/white flips on the source screen → arrival at
`/dev/video60`; includes compositor and display scanout):

| Configuration | Median | Min | Max |
|---|---|---|---|
| NVDEC decode, 188 KB USB transfers | 367 ms | 352 | 471 |
| CPU decode, 188 KB transfers | 306 ms | 290 | 403 |
| **CPU decode, 16 KB transfers (default)** | **294 ms** | 276 | 394 |

- `h264_cuvid` (NVDEC) holds several frames; CPU decoding uses about half a core and is ~60 ms
  faster. `--hw-decode` trades the latency back for CPU (≈15 % of a core).
- The rest is the card: its encoder buffers frames (IBBP, rate control) before anything reaches
  USB.

### B-frames (open research)

Removing the two B-frames would save roughly 50 ms (encoder and decoder reordering). Every
register Elgato's sequence writes once in the GOP and rate-control block has been tried; none
controls the B-frame structure, so it is in a register Elgato never writes. Results so far:

| Change | Effect |
|---|---|
| `cb7a`, `4b7b`, `557b`, `4d7b`, `b97b`, `bd7f`, `ff7a`, `c77a`, `c17a`, `d57a` | no effect on the GOP |
| `d77a = 24` | GOP length 24 (works) |
| `d77a = 0x0118` | encoder stops until a power cycle |
| `f77a = 1` | encoder stops until a power cycle (a USB reset doesn't help) |
| `ef7a = 1` | that session produces nothing; the next is fine |

## Performance

| Situation | `hd60d` CPU |
|---|---|
| camera in use, CPU decode (default) | ≈ 50 % of one core |
| camera in use, NVDEC | ≈ 15 % of one core |
| microphone only (keyframes decoded) | ≈ 14 % of one core |
| idle (no app) | negligible; card off |

## Audio

MPEG-1 Layer II, 48 kHz stereo in the TS. A 440 Hz tone sent at −6 dBFS arrives at exactly
440 Hz, peaking at −27 dBFS: the card attenuates by about 21 dB (cause unknown).

When the source is a PC, its GPU usually has one HDMI/DP audio output per connector; play into the
one connected to the card (the ALSA ELD control shows which: `amixer -c N cget
iface=PCM,name=ELD,device=D`).

## USB

- Some front-panel hubs fail to enumerate the card (`error -71`); rear ports on the mainboard work.
- Occasionally the card drops off the bus during setup (I/O error, re-enumeration); a retry or a
  USB reset recovers it, which the recovery policy does automatically.
- Disabling the USB port in sysfs does not cut its power, so the firmware survives; only
  unplugging power-cycles the card.
