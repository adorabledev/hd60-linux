# Development

## Building

Requirements (Debian/Ubuntu names): Rust ≥ 1.88, `pkg-config`, `clang`, `libclang-dev`, FFmpeg
development packages (`libavcodec-dev libavformat-dev libavutil-dev libswscale-dev
libswresample-dev libavdevice-dev libavfilter-dev`) and `libpipewire-0.3-dev`. At runtime:
the v4l2loopback module (on Ubuntu `linux-main-modules-v4l2loopback-$(uname -r)`, elsewhere
`v4l2loopback-dkms`) and PipeWire.

```sh
make build          # target/release/hd60 and hd60d
make check          # cargo fmt --check, clippy -D warnings, tests: what CI runs
make deb            # Debian package (cargo install cargo-deb)
make help           # everything else
```

## Tests

- `cargo test` runs without hardware. Everything above the USB layer is tested against
  `src/fake.rs`, a scripted card (firmware boot, I²C engine, receiver registers, shutdown
  handshake). The real init tables are replayed in full. Media code uses
  `tests/fixtures/tiny.ts` (how it was made is in `tests/fixtures/README.md`).
- `make test-hardware` runs the `#[ignore]` tests: the card, v4l2loopback (`/dev/video60`), the
  PipeWire source, NVDEC and real recordings. It pauses the service while it runs and restarts it afterwards.
- New behaviour gets a failing test first; hardware findings get a test that pins the measured
  values (see `tests/input.rs`, `tests/picture.rs`).

## Using your PC as the HDMI source

A PC's GPU output into the card's HDMI IN makes a fully controllable test source. With GNOME on
Wayland:

| Tool | What it does |
|---|---|
| `scripts/gpu-hdmi-mode.py [MODE \| --extend \| --mirror]` | list or set the mode the GPU sends to the card (e.g. `1280x720@59.943`), or make the card its own screen |
| `scripts/measure-latency.py --monitor HDMI-1` | screen-to-camera latency |
| `scripts/frame-cadence.py --monitor HDMI-1` | dropped/repeated frames |
| `scripts/smoke.sh SECONDS` | record and check a clip (no-signal / HDCP / live) |
| `hd60 probe [--input …]` | print the receiver's input measurement |

GNOME only mirrors screens at the same resolution, so `--extend` (the card as a separate screen)
is the practical setup; the test tools draw fullscreen on that screen. A locked session turns the
monitors off, which the card sees as "no signal".

## Protocol research

`--param REG=VALUE` overrides encoder parameter writes ([protocol.md](protocol.md)). Wrong values
can stop the encoder until the card is unplugged, so do this with the card within reach, one
register at a time, and check after each change that a normal recording still works.
`tools/gen_init_seq.py` regenerates `src/init_seq.rs` from hd60-macos's `init_seq.h` (and derives
the 720p60/1080p30 modes); the generated file is never edited by hand.

## Releasing

1. Update `version` in `Cargo.toml` and add a `## [x.y.z] - date` section to `CHANGELOG.md`.
2. `make check`, commit, and push to `main`; wait for CI.
3. `git tag vx.y.z && git push origin vx.y.z`. The `Release` workflow checks that the tag matches
   `Cargo.toml`, runs the tests, builds the `.deb` in Ubuntu 26.04, and publishes a GitHub release
   with the package, `SHA256SUMS` and the changelog section.

## Layout

```
src/            library and the two binaries (src/bin)
tests/          integration tests and fixtures
packaging/      systemd unit, v4l2loopback config, Debian maintainer scripts
udev/           device permissions
scripts/        install-time and test tools
tools/          code generation
docs/           this documentation
```
