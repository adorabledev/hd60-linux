# Hardware notes

Observations from the original HD60 (`0fd9:005c`) on a test PC (Ubuntu 26.04, kernel 7.0,
PC GPU as HDMI source, PS4 earlier). Dates are 2026-12-05.

## HDMI input formats

Source: the PC GPU's HDMI output (GNOME mirror mode), switched with `scripts/gpu-hdmi-mode.py`;
the card's output mode was `1080p60` unless noted. "Picture" = average luma well above the card's
no-signal screen (≈29).

| Input from GPU | Output 1080p60 | Notes |
|---|---|---|
| 1920×1080 @ 60.000 | ✅ picture | |
| 1920×1080 @ 59.94 | ✅ picture | |
| 1920×1080 @ 50 | ✅ picture | output stays 59.94 fps |
| 1920×1080 @ 29.97 | ✅ picture | output stays 59.94 fps |
| 1920×1080 @ 25 | ✅ picture | output stays 59.94 fps |
| 1280×720 @ 60 / 59.94 / 50 | ❌ pure black (luma 0) | signal detected, not displayed |
| 720×576 @ 50 | ❌ pure black | |

GNOME does not offer 1080i or 480p for this output (the card's EDID lists 576p, not 480p).
A PS4 at 1080p works.

**Update 2026-12-06 — 720p and 576p inputs work.** The black picture came from the encoder's
*input timing*, which Elgato's sequences fix at 1080p (block `0x156x` plus input/capture sizes).
Rewriting it per input (`src/input.rs`: width/height, total pixels/lines, sync + back porch) and
using the 720p output mode gives a pixel-exact picture (verified with a 1-pixel border pattern):

| Input | Works | Setup |
|---|---|---|
| 1080p 60/59.94/50/30/25 | ✅ | Elgato's (output 1080p60/1080p30/720p60) |
| 720p 60/59.94 | ✅ | `720p60` timing, 720p output |
| 720p 50 | ✅ | `720p50` timing (1980 total), 720p output |
| 576p 50 | ✅ | `576p50` timing, 720p output (upscaled) |
| 480p 60 | not tested (the GPU doesn't offer it) | — |

720p input with the **1080p** output mode stays black (probably the scaler setting of chip
`0x64`); not needed, since the decoder scales to the camera size anyway.

**Detection.** The HDMI receiver measures the input; read through the encoder bridge as
`9d cd 64`/`63` (format) and `66`/`65` (rate) after selecting receiver bank 0 — exactly
elgato-gchd's method and constants:

| `64:63` | `66:65` | Input |
|---|---|---|
| `0xb6d7` | `0xba95` / `0xbb74` | 1080p (60 / 50 Hz) |
| `0xb05c` | `0xba95` | 720p 60 |
| `0xb05c` | `0xbb74`–`75` | 720p 50 |
| `0xb0c3` | `0xbb74` | 576p 50 |
| — | `0xad4d` | no signal |

`hd60 probe` prints these. Sessions measure after setup and every 2 s while streaming, and
reconfigure (≈4 s) when the format changes. A 1080p source through the 720p setup is *not* black
but cropped, which is why measuring beats guessing from the picture.

**Blank vs black.** Raw luma tells the card's screens from content exactly: HDCP blanking is
**0** on every pixel, the no-signal screen **29**, real black content **16** (TV range). Only luma ≈ 0
counts as blank, so dark games and loading screens are never mistaken for HDCP.

## Output modes

The traced `720p60` and `1080p30` sequences contained an HDMI-receiver re-init block whose final
poll (`9d cd 31`, bit 0x10, i.e. wait for input lock) never completes on replay — the reference
driver fails identically at step 2145. Rebuilding those modes as the `1080p60` sequence plus only
the settings they change (one scaler write to `0x64`, 13 encoder parameters) works:

| Output mode | Result |
|---|---|
| 1080p60 | 1920×1080 @ 59.94 ✅ |
| 1080p30 | 1920×1080 @ 29.97 ✅ (derived) |
| 720p60 | 1280×720 @ 59.94 ✅ (derived) |

## Signal detection

- A *format change* while the signal stays up is followed immediately (720p → 1080p mid-session:
  live picture within a second, 2026-12-06).
- But a signal that *appears* after a no-signal period is only detected during init. A source that
  appears (or is replugged) mid-session is never picked up: 117 s of no-signal screen after an HDMI replug during a
  recording; the next fresh session saw the signal immediately. Anything long-running must
  re-initialise when it sees no signal.
- Picture brightness tells the cases apart: luma ≈29 = no-signal screen; luma 0 + silent audio =
  HDCP-blanked (or an unsupported input format); anything else = live.
- HDCP: on a PS4, turning HDCP off only takes effect after an HDMI replug.

## Audio

- Audio is embedded in the TS as MPEG-1 Layer II, 48 kHz.
- A 440 Hz tone sent over HDMI at −6 dBFS came out at exactly 440 Hz, peaking at −27 dBFS
  (≈21 dB quieter).
- On a test PC the GPU's HDMI audio for the HD60 is ALSA card 2, PCM device 7 (device 3 is the
  DisplayPort monitor); identify with `amixer -c 2 cget iface=PCM,name=ELD,device=N`.

## USB

- Front-panel hub on a test PC fails to enumerate the card (`error -71`); rear ports work.
- The card sometimes dropped off the bus mid-init (I/O error around step 246, re-enumerating, once
  at full speed). Cured by a replug or plain retries; root cause unknown.

## Latency

Measured with `scripts/measure-latency.py` (screen flip → frame at `/dev/video60`, GPU as the
source with the HD60 as an extended screen, so compositor and scanout are included).

| Configuration | Median | Min | Max |
|---|---|---|---|
| NVDEC decode, 188 KB USB transfers | 367 ms | 352 | 471 |
| CPU decode, 188 KB transfers | 306 ms | 290 | 403 |
| **CPU decode, 16 KB transfers (default)** | **294 ms** | 276 | 394 |

- `h264_cuvid` holds several frames before output; the CPU decoder is ~60 ms faster at about half a
  core (vs 15 % for NVDEC). `hd60d --hw-decode` trades the latency back for CPU.
- What remains is almost all the card: its H.264 encoder buffers frames (IBBP GOP, rate control)
  before anything reaches USB. Removing B-frames would need the encoder's GOP registers decoded;
  probing unknown encoder registers can wedge the card until it is physically replugged, so it was
  not attempted unattended.
- For playing *through* the capture, use the card's HDMI OUT (zero latency); the camera is for
  streaming, recording and calls.

## Frame rate: why 59.94, not 60

The card encodes at **59.94 fps** (60000/1001), the broadcast "60 Hz" that consoles and TVs
actually use. It is fixed in the card: the encoder's timing registers (`5d7b` = 1001 =
num_units_in_tick, `517b`+`537b` = 120000 = time_scale) only change what the stream *claims*;
with `--param 5d7b=1000` the timestamps still step at 59.94. Consequences:

- A console source (59.94 Hz) maps 1:1: no dropped or repeated frames.
- A PC source at exactly 60.000 Hz loses one frame about every 17 s. Pick 59.94 Hz on the PC
  (`scripts/gpu-hdmi-mode.py 1920x1080@59.939`) for a perfect cadence.
- `scripts/frame-cadence.py` measures this: it draws a frame counter on the source screen and
  checks every captured frame (60.000 Hz source: 98.8 % perfect steps, the rest drops/repeats).

## Encoder parameters

`hd60 record --param REG=VALUE` / `hd60d --param` override the `a9 83` encoder writes (register as
written, value descrambled). Decoded so far (1080p60 values):

| Register | Value | Meaning | Verified |
|---|---|---|---|
| `597b` / `5f7b` | 120 / 68 | width / height in macroblocks | mode tables |
| `5d7b` | 1001 | num_units_in_tick | stream claims change, timing doesn't |
| `517b` + `537b`<<16 | 120000 | time_scale | " |
| `d77a` | 12 | GOP length (frames between I-frames) | `d77a=24` → I every 24 ✅ |
| `f37a` / `fd7a` / `db7a` / `d97a` / `fd7e` | ≈40000… | average / max / min / mid / peak bitrate | hd60-macos |

Many other values only make sense in their low 16 bits (e.g. `ab7b`, `d57b` = 1920; `a97b`,
`cb7b`, `d37b` = 1080): their high half is scrambled differently.

**Register address scrambling (partly solved):** an address byte pair `r0 r1` maps to a 16-bit
encoder address `((r1 ^ 0x6e) << 8) | (r0 ^ 0xd7)`. That yields a consistent address space:
`0x14xx` = GOP and rate control (`1400` = GOP size 12, `1424` = average bitrate, `140c` = minimum,
…), `0x156x` = **input timing** (`156a` = 2199 = total pixels/line − 1, `1564` = 1125 total lines,
`1566` = 191 = sync + back porch − 1: exactly 1080p — the likely reason non-1080p inputs are
black), `0x158x` = H.264 VUI (`1580`/`1582` colour primaries/matrix = 1 = BT.709, `1584`/`1586`
time scale, `158a` = 1001). The layout differs from the chip elgato-gchd documents, so gchd's
names cannot be used directly.

**B-frames (latency research, stopped):** the stream is IBBP (2 B-frames), which costs reorder delay
in the encoder and decoder. elgato-gchd names the same encoder's setting (`v_gop_struct`,
"distance between anchor frames", sharing register 0x1518 with `v_gop_size`), but the HD60's
register addresses are scrambled differently and the mapping isn't a plain XOR (known pairs:
gchd 0x1584/0x1586/0x1588/0x1532/0x1534/0x1538 ↔ HD60 537b/517b/5d7b/f37a/fd7a/db7a). Setting
`cb7a`, `4b7b`, `557b`, `4d7b`, `b97b`, `bd7f`, `ff7a` to 0 left the GOP unchanged and harmless;
putting a structure byte into `d77a` (0x0118) **froze the encoder until a USB replug**.
Also tried (2026-12-06): `c77a`, `c17a`, `d57a` (0/12): no effect; `f77a` = 1: froze the encoder
(a USB reset does not help; only a power cycle does); `ef7a` = 1: that session produced nothing,
the next one was fine. Every register Elgato's sequence writes once in the GOP/rate block has
now been tried; the B-frame structure is in a register Elgato never writes. Expected gain if
found: ~50 ms (2 frames of encoder reordering + 1 of decoder reordering) of the ~290 ms; most of
the latency is the encoder's internal pipeline and rate-control buffer.
