# The HD60's USB protocol

What the original Elgato Game Capture HD60 (`0fd9:005c`) expects on USB, as implemented in
`src/protocol.rs`, `src/device.rs` and `src/input.rs`. Most of the protocol was worked out by
[hd60-macos](https://github.com/fbritoferreira/hd60-macos) and
[elgato-gchd](https://github.com/tolga9009/elgato-gchd); the input-timing and detection parts were
added here.

## USB interface

USB 2.0 high speed, one vendor-specific interface:

| Endpoint | Use |
|---|---|
| EP0 | vendor control requests (device recipient) |
| `0x01` bulk OUT | firmware upload |
| `0x82` bulk IN | the MPEG-TS stream |

| Request | Direction | Use |
|---|---|---|
| `0x02` | IN, 4 bytes, `wValue 0x01a1` | VID/PID; **stalls until the bridge firmware runs** |
| `0x06` | IN, 2 bytes | status; `byte1 & 1` = I²C engine ready (polled before every I²C op, ~100 ms max) |
| `0x13` | OUT | I²C write: `13, addr, 0xC0\|len, 0x10, data…` |
| `0x12` | IN | I²C read: `wValue = (0xC0\|len)<<8 \| addr`, `wIndex = 0x0010` |
| `0x0c`, `0x0f`, `0x10` | OUT | GPIO and bridge setup |

## Boot

If request `0x02` stalls, the bridge firmware isn't running (it is lost on every power-off; a USB
reset does not clear it). The host sends the firmware as Intel-HEX-like records on EP `0x01`, one
record per bulk write (`len, addr_hi, addr_lo, type, data[len], checksum`; 1477 records), then
the 8-byte command `08 00 00 00 70 00 00 00` to start it at `0x70000000`.

The image comes from `BeddoLibrary.dylib` in Elgato's *Game Capture HD 2.11.14* for macOS, where
the records are stored in a 22-byte layout (`len, pad, addr LE, type, data[16], checksum`). The
tested wire image is 30975 bytes, SHA-256 `285bae6c7313fe12be513ca6c7a1c6790eb0ff8071a8e306170987004d941ebb`.

## Setup: replaying Elgato's sequence

After boot the card behaves like a USB-to-I²C bridge to an HDMI receiver, an encoder and other
chips (8-bit addresses `0x9c`, `0x98`, `0x66`, `0x64`, `0x02`). Setup replays the sequence Elgato's
app sends (about 2,300 steps, `src/init_seq.rs`): I²C writes and reads, polls for register bits,
and control requests. The `1080p30` and `720p60` output modes are derived from `1080p60` (the
traced versions contained an HDMI-receiver re-initialisation that never completes on replay).

Shutdown: a stop sequence, then the processor-off handshake from elgato-gchd (write
`ab a9 0f a4 55` to `0x66` until the read-back is `33 44 55`).

## Encoder parameters

The encoder (I²C `0x66`) takes parameter writes `a9 83 <reg> <value>` with an 8-byte payload:

- **Value scrambling:** bytes 4-5 = the high 16 bits (little-endian) XOR `e1 fe`, bytes 6-7 = the
  low 16 bits XOR `c7 3a`. For many registers only the low 16 bits carry the value; their high half
  is scrambled differently and has to be kept as Elgato writes it.
- **Address scrambling:** a register `r0 r1` (as written) maps to the encoder address
  `((r1 ^ 0x6e) << 8) | (r0 ^ 0xd7)`. This gives a coherent address space, but it is *not* the
  layout documented by elgato-gchd for its chip, so gchd's register names don't carry over.

Known registers (1080p60 values):

| Register | Address | Value | Meaning | Verified |
|---|---|---|---|---|
| `d77a` | `1400` | 12 | GOP length (frames between I-frames) | 24 → I every 24 frames |
| `f37a`, `fd7a`, `db7a`, `d97a`, `fd7e` | `14xx` | ≈40000 | average / max / min / mid / peak bitrate (kbit/s) | hd60-macos |
| `597b`, `5f7b` | `158e`, `1588` | 120, 68 | output size in 16-px macroblocks | mode tables |
| `5d7b` | `158a` | 1001 | num_units_in_tick | stream timing claim only |
| `517b` + `537b`·2¹⁶ | `1586`, `1584` | 120000 | time_scale | stream timing claim only |
| `577b`, `557b` | `1580`, `1582` | 1 | colour primaries, matrix (BT.709) | |
| `dd7b`, `d37b` | `150a`, `1504` | 1920, 1080 | input size | input formats |
| `bd7b` | `156a` | 2199 | total pixels per line − 1 | input formats |
| `b37b` | `1564` | 1125 | total lines | input formats |
| `b17b` | `1566` | 191 | horizontal sync + back porch − 1 | input formats |
| `b77b` | `1560` | 42 | vertical sync + back porch + 1 | input formats |
| `ab7b`, `a97b` | `157c`, `157e` | 1920, 1080 | capture window | input formats |
| `d57b`, `cb7b` | `1502`, `151c` | 1920, 1080 | output size | mode tables |

`hd60 record --param REG=VALUE` and `hd60d --param` override parameter writes (register as
written, full 32-bit value). **Experimental:** some values stop the encoder until the card is
power-cycled (unplugged); a USB reset is not enough. Known examples: `f77a = 1`, and a structure
byte in `d77a` (`0x0118`).

## Input timing and detection

Elgato's sequences set the encoder's input timing for 1080p only; any other input format then
comes out black (or, for a 1080p source with 720p timing, cropped). `src/input.rs` rewrites the
input timing registers above per CEA-861 format and uses the 720p output mode:

| Input | Width × height | Total (h × v) | h sync + back porch | v sync + back porch |
|---|---|---|---|---|
| 1080p | 1920 × 1080 | 2200 × 1125 | 192 | 41 |
| 720p60 | 1280 × 720 | 1650 × 750 | 260 | 25 |
| 720p50 | 1280 × 720 | 1980 × 750 | 260 | 25 |
| 576p50 | 720 × 576 | 864 × 625 | 132 | 44 |

The HDMI receiver measures the incoming signal. Select receiver bank 0 (write `00 cc` to `0x9c`;
receiver values are XOR `0xcc`), then read receiver registers through the encoder bridge (write
`9d cd <reg>` to `0x66`, read one byte):

| `64:63` | `66:65` | Input |
|---|---|---|
| `0xb6d7` | `0xba95` (60 Hz) / `0xbb74` (50 Hz) | 1080p |
| `0xb05c` | `0xba95` | 720p 60 |
| `0xb05c` | `0xbb74`-`75` | 720p 50 |
| `0xb0c3` | `0xbb74` | 576p 50 |
| any | `0xad4d` | no signal |

These match elgato-gchd's constants. `hd60 probe` prints them.

## The stream

MPEG-TS on EP `0x82`: H.264 High@4.0, 59.94 fps, GOP 12 with two B-frames (`IBBP`), up to
~40 Mbit/s; MPEG-1 Layer II audio, 48 kHz stereo. Video PES have no declared length, but the last
TS packet of each is padded with adaptation-field stuffing, which marks the end of a frame.

The frame rate is generated by the card at 59.94 fps (60000/1001) regardless of the timing
registers above, which only change what the stream claims.

## Signal states in the picture

| Raw luma | Meaning |
|---|---|
| 0 on every pixel | the card blanks the picture: HDCP, or an input it isn't set up for |
| 29 on every pixel | the card's own no-signal screen |
| 16 (TV-range black) | real black content |
