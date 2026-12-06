//! A scripted stand-in for the HD60, so protocol logic can be tested without hardware.

use crate::protocol::{FW_GO, REQ_I2C_R, REQ_I2C_W, REQ_ID, REQ_STATUS};
use crate::transport::{Transport, UsbError};
use std::collections::VecDeque;

/// The processor-off probe write (`ab a9 0f a4 55` to the encoder) and its answer.
const SHUTDOWN_PROBE: [u8; 5] = [0xab, 0xa9, 0x0f, 0xa4, 0x55];
const SHUTDOWN_ACK: [u8; 3] = [0x33, 0x44, 0x55];

/// One recorded transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    CtrlIn {
        req: u8,
        value: u16,
        index: u16,
        len: u16,
    },
    CtrlOut {
        req: u8,
        value: u16,
        index: u16,
        data: Vec<u8>,
    },
    BulkOut {
        ep: u8,
        data: Vec<u8>,
    },
}

/// Behaves like the card: `REQ_ID` stalls until [`FW_GO`] is sent, the I²C engine is always
/// ready, I²C reads come from `i2c_reads` (then zeros), and the shutdown probe is acknowledged
/// from the `shutdown_ok_after`-th probe on. Call number `fail_at_call` (0-based) fails.
#[derive(Debug, Default)]
pub struct FakeCard {
    pub booted: bool,
    pub calls: Vec<Call>,
    pub fail_at_call: Option<usize>,
    pub i2c_reads: VecDeque<u8>,
    pub shutdown_ok_after: usize,
    /// HDMI receiver registers readable through the encoder bridge (`9d cd <reg>`).
    pub receiver: std::collections::HashMap<u8, u8>,
    /// After this many receiver reads, the receiver registers change to the given values.
    pub receiver_after: Option<(usize, std::collections::HashMap<u8, u8>)>,
    receiver_reads: usize,
    last_receiver_reg: Option<u8>,
    probes: usize,
    last_write_was_probe: bool,
}

impl FakeCard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the call and returns the injected failure if this is call `fail_at_call`.
    fn record(&mut self, call: Call) -> Result<(), UsbError> {
        let n = self.calls.len();
        self.calls.push(call);
        if self.fail_at_call == Some(n) {
            return Err(UsbError::Io("injected".into()));
        }
        Ok(())
    }
}

impl Transport for FakeCard {
    fn control_in(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        len: u16,
    ) -> Result<Vec<u8>, UsbError> {
        self.record(Call::CtrlIn {
            req,
            value,
            index,
            len,
        })?;
        let len = len as usize;
        match req {
            REQ_ID if self.booted => Ok(vec![0xd9, 0x0f, 0x5c, 0x00]),
            REQ_ID => Err(UsbError::Stall),
            REQ_STATUS => Ok(vec![0x00, 0x01]),
            REQ_I2C_R
                if self
                    .last_receiver_reg
                    .is_some_and(|r| self.receiver.contains_key(&r)) =>
            {
                let value = self.receiver[&self.last_receiver_reg.expect("checked")];
                self.receiver_reads += 1;
                if self
                    .receiver_after
                    .as_ref()
                    .is_some_and(|(n, _)| *n == self.receiver_reads)
                {
                    self.receiver = self.receiver_after.take().expect("checked").1;
                }
                Ok(vec![value; len])
            }
            REQ_I2C_R if self.last_write_was_probe => {
                let ack = self.probes >= self.shutdown_ok_after;
                Ok(if ack {
                    SHUTDOWN_ACK[..len.min(3)].to_vec()
                } else {
                    vec![0; len]
                })
            }
            REQ_I2C_R => Ok((0..len)
                .map(|_| self.i2c_reads.pop_front().unwrap_or(0))
                .collect()),
            _ => Ok(vec![0; len]),
        }
    }

    fn control_out(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), UsbError> {
        self.record(Call::CtrlOut {
            req,
            value,
            index,
            data: data.to_vec(),
        })?;
        if req == REQ_I2C_W {
            self.last_receiver_reg = match data.get(4..) {
                Some([0x9d, 0xcd, reg]) => Some(*reg),
                _ => None,
            };
            self.last_write_was_probe = data.get(4..) == Some(&SHUTDOWN_PROBE[..]);
            if self.last_write_was_probe {
                self.probes += 1;
            }
        }
        Ok(())
    }

    fn bulk_out(&mut self, ep: u8, data: &[u8]) -> Result<(), UsbError> {
        self.record(Call::BulkOut {
            ep,
            data: data.to_vec(),
        })?;
        if data == FW_GO {
            self.booted = true;
        }
        Ok(())
    }
}
