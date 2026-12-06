# hd60-linux

[![CI](https://github.com/adorabledev/hd60-linux/actions/workflows/ci.yml/badge.svg)](https://github.com/adorabledev/hd60-linux/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A Linux driver for the **original Elgato Game Capture HD60** (USB `0fd9:005c`). This card is not
a UVC device and never had a Linux driver; hd60-linux runs it from userspace and makes it behave
like any other capture device:

- **Camera "Elgato HD60"** for OBS, browsers, video calls and GNOME Camera: 1920×1080 at
  59.94 fps (also 720p60 and 1080p30).
- **Microphone "Elgato HD60 Audio"** with the HDMI audio, through PipeWire.
- **On demand:** the card starts when an app opens the camera or microphone and stops 5 s after the
  last one closes. Instead of a black picture you see what's going on: *Starting…*,
  *No HDMI signal*, *Picture is blank (HDCP)*, *Switching to 720p60 input…*, *Card error* with
  what to do.
- **Automatic input detection:** 1080p, 720p and 576p sources, measured by the card's HDMI
  receiver, including format changes mid-stream.
- **Lossless recording** of the card's own H.264 stream: `hd60 record -o capture.ts`.
- **Recovers by itself** from unplugging, USB errors and sources switching on and off.

> Not affiliated with or endorsed by Elgato or Corsair. "Elgato" and "Game Capture HD60" are their
> trademarks.

## Which card do I have?

```sh
lsusb | grep -i elgato
```

| USB ID | Card | Use |
|---|---|---|
| **`0fd9:005c`** ("Game Capture HD") | **original HD60** | **this project** |
| `0fd9:0044`, `004e`, `0051`, `005d` | Game Capture HD | [elgato-gchd](https://github.com/tolga9009/elgato-gchd) |
| `0fd9:004f`, `0074`, `0076` | HD60 S | community HD60 S drivers |
| e.g. `0fd9:0082` | HD60 S+, HD60 X | work out of the box (UVC), no driver needed |

## Install

Tested on Ubuntu 26.04 (kernel 7.0, PipeWire 1.6, FFmpeg 8). Other distributions need the same
pieces under their own package names.

**From a release** (Debian/Ubuntu): download the `.deb` from
[Releases](https://github.com/adorabledev/hd60-linux/releases), then

```sh
sudo apt install ./hd60-linux_*_amd64.deb
/usr/share/hd60/fetch-firmware.sh          # once per user: the card's firmware, from Elgato
systemctl --user start hd60d && systemctl --user restart wireplumber
```

**From source:**

```sh
git clone https://github.com/adorabledev/hd60-linux && cd hd60-linux
./install.sh --deps      # installs packages with apt, builds, installs for your user
```

`./install.sh` (or `make install`) installs `hd60` and `hd60d` to `~/.local/bin`, a udev rule for
access without root, the v4l2loopback configuration (`/dev/video60`, plus `/dev/video61` for
OBS's own Virtual Camera), the card's firmware and the `hd60d` user service. `./install.sh
--uninstall` removes it again.

The virtual camera needs the **v4l2loopback** kernel module. Ubuntu ships it precompiled and
signed for each kernel (`sudo apt install linux-main-modules-v4l2loopback-$(uname -r)`, which
`install.sh --deps` does for you), so it also works with Secure Boot. Elsewhere use
`v4l2loopback-dkms`; with Secure Boot that build must be signed with a key your firmware trusts
(for example an enrolled MOK).

### The firmware

The card needs a small firmware image uploaded every time it powers on. It belongs to Elgato, so
it is not part of this project: `fetch-firmware.sh` downloads Elgato's own *Game Capture HD
2.11.14* (macOS) from Elgato, checks its SHA-256, and `hd60 firmware install` extracts the image
to `~/.local/share/hd60/hd60-bridge.bin`. No Mac is needed.

## Use

Plug the card into a **rear** USB port (some front-panel hubs can't connect it), the source into
**HDMI IN**, and a TV or monitor into **HDMI OUT** if you want to play without delay.

- **OBS:** *Video Capture Device (PipeWire)* → *Elgato HD60*, and *Audio Input Capture* →
  *Elgato HD60 Audio*.
- **Browsers, Discord, GNOME Camera:** choose *Elgato HD60*.
- **Record:** `hd60 record -o capture.ts` (when the camera isn't in use; `Ctrl+C` stops).
- **Check the setup:** `hd60 doctor`.

More in [docs/usage.md](docs/usage.md): options, recording, several apps at once, the service's
configuration file.

### Things to know

- **HDCP:** consoles encrypt HDMI by default, and the card then shows only black, by design.
  Turn HDCP off in the console's settings, **then unplug and replug the HDMI cable** (consoles
  only apply it on a new connection). This project does not and will not bypass HDCP.
- **59.94 fps:** the card's encoder runs at 59.94 fps, the real rate of "60 Hz" consoles and TVs.
  A PC source at exactly 60.000 Hz loses a frame about every 17 s; use 59.94 Hz there.
- **Latency:** about 0.3 s from source to app, almost all of it the card's hardware encoder. Fine
  for streaming, recording and calls; to play, watch the card's HDMI OUT.
- **Inputs:** 1080p (60/59.94/50/30/25), 720p (60/59.94/50) and 576p50. Not yet: 480p, 1080i.

## Documentation

| | |
|---|---|
| [Usage](docs/usage.md) | apps, recording, options, configuration |
| [Troubleshooting](docs/troubleshooting.md) | `hd60 doctor`, common problems |
| [Architecture](docs/architecture.md) | how the driver is built |
| [Protocol](docs/protocol.md) | the card's USB protocol and registers |
| [Hardware notes](docs/hardware-notes.md) | measurements: formats, latency, cadence, audio |
| [Development](docs/development.md) | building, tests, hardware tests, releases |

## Contributing

Bug reports with `hd60 doctor` output are very welcome, as are reports from sources and formats
not tested yet. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Credits

The USB protocol and Elgato's init sequences come from
[hd60-macos](https://github.com/fbritoferreira/hd60-macos) by Filipe Brito Ferreira (MIT, see
[THIRD_PARTY](THIRD_PARTY)), which builds on [elgato-gchd](https://github.com/tolga9009/elgato-gchd)
by Tolga Cakir and contributors.

## License

[MIT](LICENSE)
