# hd60-linux

A Linux driver for the **original Elgato Game Capture HD60** (USB `0fd9:005c`; it calls itself
"Game Capture HD" over USB). This card is not UVC and has no kernel driver; hd60-linux drives it
from userspace and makes it behave like any other capture device:

- **Camera "Elgato HD60"** (`/dev/video60`, also listed by PipeWire) for OBS, browsers, video calls
  and GNOME Camera: 1920×1080 at 59.94 fps (or 720p60 / 1080p30).
- **Microphone "Elgato HD60 Audio"** (PipeWire) with the HDMI audio.
- **On demand:** the card starts when an app opens the camera or the microphone and stops 5 s after
  the last one closes. Status screens instead of black: *Starting…*, *No HDMI signal*, *Picture is
  blank (HDCP / unsupported input)*, *Card error* with what to do.
- **Lossless recording** of the card's own H.264 stream with `hd60 record`.

> Not affiliated with or endorsed by Elgato / Corsair. Not for the HD60 S, S+, X or Pro (the S+ and
> X are UVC and work without a driver).

## Install

Ubuntu 26.04 (other distributions: same pieces, different package names).

```sh
./install.sh --deps      # first time: installs build/runtime packages with apt
./install.sh             # later updates
```

This builds the driver, installs `hd60` and `hd60d` to `~/.local/bin`, a udev rule (card access
without root), the v4l2loopback configuration (`/dev/video60` for the HD60, `/dev/video61` left for
OBS's Virtual Camera), downloads the card's firmware from
Elgato (see below) and enables the `hd60d` user service. `./install.sh --uninstall` removes it all.

A Debian package can be built with `cargo deb` (`cargo install cargo-deb`); after installing it,
run `/usr/share/hd60/fetch-firmware.sh` once per user.

With Secure Boot, v4l2loopback is built by DKMS and must be signed with an enrolled key (MOK).

### Firmware

The card needs Elgato's bridge firmware uploaded at every power-on. It is Elgato's, so it is not in
this repository: `install.sh` (or `scripts/fetch-firmware.sh`) downloads Elgato's official
*Game Capture HD 2.11.14* for macOS from Elgato, checks its SHA-256, and runs
`hd60 firmware install -`, which extracts the firmware to `~/.local/share/hd60/hd60-bridge.bin`.
`hd60 firmware status` checks it (tested image: SHA-256 `285bae6c…941ebb`).

## Use

Plug the card into a **rear** USB port (some front-panel hubs fail to connect it), connect the source
to **HDMI IN** and anything you want to watch on with no delay to **HDMI OUT**.

- **OBS:** add *Video Capture Device (PipeWire)* → *Elgato HD60* (or *Video Capture Device (V4L2)*);
  add *Audio Input Capture* → *Elgato HD60 Audio* for sound. OBS's own *Start Virtual Camera* uses
  the second loopback device (`/dev/video61`, "OBS Virtual Camera").
- **Browsers, calls, GNOME Camera:** pick *Elgato HD60* as the camera.
- **Several apps at once:** go through PipeWire (OBS's PipeWire source, GNOME Camera, browsers using
  the PipeWire camera). Only **one** app at a time can open `/dev/video60` directly (V4L2); a second
  direct one gets "device busy".
- **Record** the untouched stream (when no app is using the camera):

  ```sh
  hd60 record -o capture.ts            # Ctrl+C to stop; ~270 MB/min at the default bitrate
  hd60 record -m 720p60 -b 20000 -o small.ts
  hd60 record --input 720p50 -o x.ts  # force an input format instead of measuring it
  ffmpeg -i capture.ts -c copy capture.mp4
  ```

While only the microphone is used, hd60d decodes just the video keyframes (~5 fps) for signal
checks, at a fraction of the CPU. `hd60d --help` lists the service options (output mode, bitrate,
`--hw-decode`, and the experimental `--param` encoder overrides). To change them, run
`systemctl --user edit hd60d` and override `ExecStart=`.

### Black picture or "Picture is blank"?

- **HDCP:** consoles encrypt HDMI by default and the card then delivers black, by design. Turn HDCP
  off (PS4: *Settings › System › Enable HDCP*; PS5: *Settings › System › HDMI*) and then **unplug and
  replug the HDMI cable**: the console only applies it on a new HDMI connection. This project does
  not and will not bypass HDCP.
- **Input format:** 1080p (60/59.94/50/30/25 Hz), 720p (60/59.94/50 Hz) and 576p50 inputs are
  detected automatically (720p and 576p are captured at 1280×720). 480p and 1080i are not
  supported yet.
- **No HDMI signal:** the card only notices a newly connected source when it (re)starts; the camera
  retries automatically every few seconds.

## Frame rate

The camera runs at **59.94 fps**, the card's fixed encoder rate and the real rate of "60 Hz"
consoles and TVs, so console sources map 1:1. A PC source at exactly 60.000 Hz drops a frame about
every 17 s; set it to 59.94 Hz. Details in [docs/hardware-notes.md](docs/hardware-notes.md).

## Latency

About **0.3 s** from the source to an app (median 294 ms measured), almost all of it the card's
hardware H.264 encoder. Fine for streaming, recording and calls; for playing, watch the card's HDMI
OUT. Details and measurements: [docs/hardware-notes.md](docs/hardware-notes.md).

## Troubleshooting

```sh
journalctl --user -u hd60d -f                    # service log (add -v to ExecStart for detail)
hd60 firmware status
v4l2-ctl --list-devices                          # is /dev/video60 there?
wpctl status | grep -i elgato                    # are the camera and microphone listed?
```

If the camera is missing from apps after reinstalling, restart WirePlumber
(`systemctl --user restart wireplumber`): it only checks devices when it starts, and the service is
ordered before it at login for this reason.

## Development

`cargo test` runs the unit tests (a fake card stands in for the hardware). Hardware tests are
`#[ignore]`d; `cargo test -- --ignored` runs them with the card, v4l2loopback and PipeWire present.
`scripts/smoke.sh` records and checks a clip; `scripts/measure-latency.py` and
`scripts/gpu-hdmi-mode.py` use the PC's own GPU as the HDMI source. Design and plans:
[docs/superpowers](docs/superpowers).

## Credits

The USB protocol and the init sequences (`src/init_seq.rs`, generated by `tools/gen_init_seq.py`)
come from [hd60-macos](https://github.com/fbritoferreira/hd60-macos) by Filipe Brito Ferreira (MIT,
see `THIRD_PARTY/hd60-macos-LICENSE`), which builds on
[elgato-gchd](https://github.com/tolga9009/elgato-gchd).

## License

MIT
