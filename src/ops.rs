//! One step of a card init/shutdown sequence, replayed verbatim against the HD60.

/// A recorded USB operation. `addr` is the 8-bit I²C address; `req` a vendor request number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// I²C write of `data` to `addr`.
    I2cWrite { addr: u8, data: &'static [u8] },
    /// I²C read of `len` bytes from `addr`; the value is not checked.
    I2cRead { addr: u8, len: u8 },
    /// Write `data`, read one byte, repeat until `byte & mask == expect`.
    I2cPoll {
        addr: u8,
        data: &'static [u8],
        mask: u8,
        expect: u8,
    },
    /// Vendor control OUT request.
    CtrlOut {
        req: u8,
        value: u16,
        index: u16,
        data: &'static [u8],
    },
    /// Vendor control IN request; the reply is not checked.
    CtrlIn {
        req: u8,
        value: u16,
        index: u16,
        len: u16,
    },
}

/// A named output mode and the init sequence that configures it.
#[derive(Debug)]
pub struct Mode {
    pub name: &'static str,
    pub seq: &'static [Op],
}
