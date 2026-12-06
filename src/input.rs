//! HDMI input formats. Elgato's recorded init sequences set up the encoder's input timing for
//! 1080p only; other inputs give a black picture until that timing is rewritten (see
//! docs/hardware-notes.md). Each smaller input needs the card's 720p output mode.

use crate::init_seq::INIT_1080P60;
use crate::ops::Op;
use crate::protocol::decode_param;

/// An HDMI input format and its CEA-861 timing.
#[derive(Debug, PartialEq, Eq)]
pub struct InputFormat {
    pub name: &'static str,
    pub width: u16,
    pub height: u16,
    pub h_total: u16,
    pub v_total: u16,
    /// Horizontal sync + back porch, in pixels.
    pub h_start: u16,
    /// Vertical sync + back porch, in lines.
    pub v_start: u16,
}

/// Inputs verified on hardware, in the order auto-detection tries them.
pub static INPUTS: &[InputFormat] = &[
    InputFormat {
        name: "1080p",
        width: 1920,
        height: 1080,
        h_total: 2200,
        v_total: 1125,
        h_start: 192,
        v_start: 41,
    },
    InputFormat {
        name: "720p60",
        width: 1280,
        height: 720,
        h_total: 1650,
        v_total: 750,
        h_start: 260,
        v_start: 25,
    },
    InputFormat {
        name: "720p50",
        width: 1280,
        height: 720,
        h_total: 1980,
        v_total: 750,
        h_start: 260,
        v_start: 25,
    },
    InputFormat {
        name: "576p50",
        width: 720,
        height: 576,
        h_total: 864,
        v_total: 625,
        h_start: 132,
        v_start: 44,
    },
];

pub fn input(name: &str) -> Option<&'static InputFormat> {
    INPUTS.iter().find(|i| i.name == name)
}

impl InputFormat {
    fn is_native(&self) -> bool {
        self.name == INPUTS[0].name
    }

    /// The output mode this input must use (`None`: any).
    pub fn output_mode(&self) -> Option<&'static str> {
        (!self.is_native()).then_some("720p60")
    }

    /// Encoder parameter overrides `(register, value)` that set up this input's timing. Only the
    /// low 16 bits carry the value; the high half (scrambled differently per register) is kept
    /// from Elgato's own write.
    pub fn overrides(&self) -> Vec<(u16, u32)> {
        if self.is_native() {
            return Vec::new();
        }
        let set: [(u16, u16); 8] = [
            (0xdd7b, self.width),       // input width
            (0xd37b, self.height),      // input height
            (0xbd7b, self.h_total - 1), // total pixels per line - 1
            (0xb37b, self.v_total),     // total lines
            (0xb17b, self.h_start - 1), // h sync + back porch - 1
            (0xb77b, self.v_start + 1), // v sync + back porch + 1
            (0xab7b, self.width),       // capture window width
            (0xa97b, self.height),      // capture window height
        ];
        set.iter()
            .map(|&(reg, low)| {
                let high = elgato_value(reg).expect("register written by the 1080p sequence")
                    & 0xffff_0000;
                (reg, high | u32::from(low))
            })
            .collect()
    }
}

/// The value Elgato's 1080p sequence first writes to encoder parameter `reg`.
fn elgato_value(reg: u16) -> Option<u32> {
    INIT_1080P60.iter().find_map(|op| match op {
        Op::I2cWrite { addr: 0x66, data } if data.len() == 8 && data[..2] == [0xa9, 0x83] => {
            (u16::from_be_bytes([data[2], data[3]]) == reg)
                .then(|| decode_param(data[4..8].try_into().expect("4 bytes")))
        }
        _ => None,
    })
}

/// Receiver measurement → input format (elgato-gchd's constants, confirmed on the HD60).
/// `None` for no signal or anything not recognised: callers keep their current setup.
pub fn detect(signature: (u16, u16)) -> Option<&'static InputFormat> {
    const TOLERANCE: i32 = 10;
    let near = |v: u16, target: u16| (i32::from(v) - i32::from(target)).abs() <= TOLERANCE;
    let (format, rate) = signature;
    let fifty_hz = near(rate, 0xbb75) || near(rate, 0xbb74);
    let sixty_hz = near(rate, 0xba95);
    if near(rate, 0xad4d) {
        return None; // no signal
    }
    let name = if near(format, 0xb6d7) && (fifty_hz || sixty_hz) {
        "1080p"
    } else if near(format, 0xb05c) && sixty_hz {
        "720p60"
    } else if near(format, 0xb05c) && fifty_hz {
        "720p50"
    } else if near(format, 0xb0c1) && fifty_hz {
        "576p50"
    } else {
        return None;
    };
    input(name)
}
