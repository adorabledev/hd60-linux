# Contributing

Thanks for helping! Useful contributions, roughly in order of how much they help:

1. **Reports from real setups.** A bug report with `hd60 doctor`, the service log and (for picture
   problems) `hd60 probe` output; or a note that a source or format works. 480p and 1080i sources
   haven't been tested yet.
2. **Fixes and features** with tests.
3. **Protocol research**, e.g. the encoder's B-frame setting or the audio attenuation
   ([hardware-notes.md](docs/hardware-notes.md#b-frames-open-research)).

## Working on the code

- Read [docs/architecture.md](docs/architecture.md) and [docs/development.md](docs/development.md).
- Write the failing test first; most logic can be tested against the fake card (`src/fake.rs`).
- `make check` must pass (format, clippy with `-D warnings`, tests). CI runs the same in
  Ubuntu 26.04, plus a check with the minimum supported Rust (1.88) and the Debian package.
- Describe hardware testing in the pull request: source, input format, what you checked.
- Don't add Elgato's firmware, Elgato software, or recordings of copyrighted content to the
  repository.

## Ground rules

- HDCP circumvention is out of scope and won't be merged.
- Be kind; see the [Code of Conduct](CODE_OF_CONDUCT.md).

By contributing you agree that your contribution is licensed under the MIT License.
