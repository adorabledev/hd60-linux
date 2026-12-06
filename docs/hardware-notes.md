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
A PS4 at 1080p works. **Non-1080 inputs need the input-dependent receiver/scaler setup that the
recorded sequences don't contain** (they were all traced with a 1080p source).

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
