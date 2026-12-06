# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [0.1.0] - 2026-12-06

First release.

### Added

- `hd60d` user service: the HD60 as the camera **Elgato HD60** (v4l2loopback, `/dev/video60`,
  also listed by PipeWire) and the microphone **Elgato HD60 Audio** (PipeWire), started on demand
  and stopped 5 s after the last app closes.
- Status screens instead of black: starting, no HDMI signal, blank (HDCP), switching input, card
  errors with what to do.
- HDMI input detection from the card's receiver: 1080p (60/59.94/50/30/25), 720p (60/59.94/50) and
  576p50, including format changes while running.
- Output modes 1080p60, 1080p30 and 720p60; bitrate control; experimental encoder parameter
  overrides (`--param`).
- `hd60 record`: lossless recording of the card's own H.264/MPEG-TS stream.
- `hd60 doctor` (setup check), `hd60 probe` (input measurement), `hd60 firmware install|status`.
- Automatic recovery from unplugging, USB errors and sources switching on and off.
- `install.sh`, a Debian package, a systemd user unit with a configuration file
  (`~/.config/hd60/hd60d.env`), and `scripts/fetch-firmware.sh` to install Elgato's firmware.
- Uses Ubuntu's precompiled, signed v4l2loopback modules where available (works with Secure Boot
  without signing anything); `v4l2loopback-dkms` elsewhere.

[0.1.0]: https://github.com/adorabledev/hd60-linux/releases/tag/v0.1.0
