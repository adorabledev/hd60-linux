# Usage

## The camera and microphone

Once installed, the `hd60d` user service runs in the background and publishes:

| Device | Name | Where |
|---|---|---|
| Camera | **Elgato HD60** | `/dev/video60` (V4L2) and PipeWire |
| Microphone | **Elgato HD60 Audio** | PipeWire (`hd60_audio`) |

The card itself only runs while an app streams from either of them, and stops 5 s after the last
app closes. Until the first picture arrives (2-4 s to start the card) the camera shows a status
screen.

### OBS Studio

- Video: **Sources → + → Video Capture Device (PipeWire)** → *Elgato HD60*. The
  *Video Capture Device (V4L2)* source works too, but see "several apps" below.
- Audio: **Sources → + → Audio Input Capture** → *Elgato HD60 Audio*.
- OBS's own *Start Virtual Camera* uses the second loopback device, `/dev/video61`.

### Browsers, video calls, GNOME Camera

Choose **Elgato HD60** as the camera and, if you want the console's sound, **Elgato HD60 Audio**
as the microphone. The microphone is never picked as the system default on its own.

### Several apps at once

Many apps can share the camera **through PipeWire** (OBS's PipeWire source, GNOME Camera, browsers
using the PipeWire camera portal). Only **one** app at a time can open `/dev/video60` directly
through V4L2; a second one gets "device busy".

## Status screens

| Screen | Meaning | What to do |
|---|---|---|
| Starting… | the card is booting (2-4 s) | wait |
| No HDMI signal | the card sees nothing on HDMI IN | turn the source on, check the cable; the card is retried every few seconds |
| Picture is blank | the card receives a signal but outputs black | turn HDCP off on the source, then replug HDMI |
| Switching to 720p60 input… | the source changed format; the card is being set up again (~4 s) | wait |
| Card error | USB problem; the message says what to do | e.g. replug the card |

## Recording

`hd60 record` saves the card's own H.264/MPEG-TS stream, untouched (no re-encoding, no quality
loss, almost no CPU). It needs the card for itself, so it can't run while an app uses the camera:

```sh
hd60 record -o capture.ts                   # Ctrl+C to stop; ~270 MB per minute at the default bitrate
hd60 record -b 20000 -o smaller.ts          # average bitrate in kbit/s (up to 40000)
hd60 record -m 720p60 -o 720p.ts            # output mode: 1080p60 (default), 1080p30, 720p60
hd60 record --input 720p50 -o x.ts          # force an input format (default: measure it)
hd60 record -o - | ffplay -fflags nobuffer -flags low_delay -framedrop -   # watch live
ffmpeg -i capture.ts -c copy capture.mp4    # remux to MP4 (lossless)
```

While the camera is in use, record in OBS instead, or stop the service:
`systemctl --user stop hd60d`.

## Service options

`hd60d --help` lists them. To change them, put them in `~/.config/hd60/hd60d.env`:

```sh
mkdir -p ~/.config/hd60
echo 'HD60D_ARGS="--mode 720p60 --bitrate 20000"' > ~/.config/hd60/hd60d.env
systemctl --user restart hd60d
```

| Option | Default | |
|---|---|---|
| `--mode 1080p60\|1080p30\|720p60` | `1080p60` | camera size and frame rate |
| `--bitrate KBPS` | Elgato's (~40000) | encoder average bitrate |
| `--input auto\|1080p\|720p60\|720p50\|576p50` | `auto` | HDMI input format; `auto` measures it |
| `--hw-decode` | off | decode on the GPU (NVDEC): less CPU, ~60 ms more latency |
| `--device PATH` | `/dev/video60` | the v4l2loopback device to publish on |
| `-v` | off | verbose log (`journalctl --user -u hd60d -f`) |
| `--param REG=VALUE` | — | experimental raw encoder parameters; see [protocol.md](protocol.md) |

## Input formats

| Source output | Supported | Captured as |
|---|---|---|
| 1080p 60 / 59.94 / 50 / 30 / 25 | ✅ | 1920×1080 at 59.94 fps |
| 720p 60 / 59.94 / 50 | ✅ | 1280×720 at 59.94 fps (the camera scales to its size) |
| 576p 50 | ✅ | 1280×720 at 59.94 fps |
| 480p, 1080i | not yet | — |

The format is measured when the card starts and every 2 s while it runs; a change is followed
within a few seconds.

## Frame rate and latency

- The card encodes at **59.94 fps** in hardware. Sources at 59.94 Hz (consoles, TVs, most
  players) map one to one; a PC set to exactly 60.000 Hz loses one frame about every 17 s.
- From source to app takes about **0.3 s**, almost all of it the card's encoder. Watch the card's
  **HDMI OUT** to play; use the capture for streaming, recording and calls.

## Uninstalling

`./install.sh --uninstall` (source install) or `sudo apt remove hd60-linux` (package). The firmware
stays in `~/.local/share/hd60/`; delete it by hand if you like.
