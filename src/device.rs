//! Talking to one HD60: firmware boot, init-sequence replay, and the clean-shutdown handshake.
//! Behaviour mirrors hd60-macos `src/device.c`, which mirrors Elgato's own app.

use crate::firmware::{Firmware, FirmwareError};
use crate::init_seq::STOP_SEQ;
use crate::ops::Op;
use crate::protocol::{
    EP_FW_OUT, EncoderSettings, FW_GO, I2C_ENCODER, I2C_READ_INDEX, REQ_I2C_R, REQ_I2C_W, REQ_ID,
    REQ_ID_VALUE, REQ_STATUS, i2c_read_value, i2c_write_payload,
};
use crate::transport::{Transport, UsbError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::Duration;

/// Status polls per I²C op before proceeding anyway (Elgato's app waits ~100 ms, then goes on).
const READY_POLLS: usize = 2500;
/// Consecutive "never became ready" waits before the I²C engine counts as wedged.
const MAX_READY_TIMEOUTS: u32 = 20;
const MAX_POLL_TRIES: usize = 5000;
const BOOT_CHECKS: usize = 100;
const BOOT_CHECK_INTERVAL: Duration = Duration::from_millis(10);
const SHUTDOWN_ROUNDS: usize = 50;
const SHUTDOWN_INTERVAL: Duration = Duration::from_millis(100);
const SHUTDOWN_PROBE: [u8; 5] = [0xab, 0xa9, 0x0f, 0xa4, 0x55];
const SHUTDOWN_ACK: [u8; 3] = [0x33, 0x44, 0x55];
const PROCESSOR_OFF: (u8, [u8; 3]) = (0x0c, [0x0c, 0x0b, 0x80]);

#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    /// `step` is the init-op index when the failure happened inside [`Card::run`].
    #[error("USB error{}: {source}", step.map(|s| format!(" at init step {s}")).unwrap_or_default())]
    Usb {
        step: Option<usize>,
        source: UsbError,
    },
    #[error(transparent)]
    Firmware(#[from] FirmwareError),
    #[error("the card did not start after the firmware upload")]
    BootTimeout,
    #[error("the card's I²C engine stayed busy (init step {step})")]
    I2cStuck { step: usize },
    #[error("a register never reached its expected value (init step {step})")]
    PollTimeout { step: usize },
    #[error("no HD60 (0fd9:005c) is plugged in")]
    NotFound,
    #[error("the HD60 is connected at USB full speed; unplug it and plug it back in")]
    FullSpeed,
    #[error("no permission to use the HD60; install udev/70-elgato-hd60.rules and replug the card")]
    Access,
    #[error(
        "another program is using the HD60 (usually the hd60d camera service: stop it with `systemctl --user stop hd60d`)"
    )]
    Busy,
}

/// One HD60 behind a [`Transport`].
pub struct Card<T: Transport> {
    t: T,
    ready_timeouts: u32,
    /// Index of the init op being executed, for error reports.
    step: Option<usize>,
}

impl<T: Transport> Card<T> {
    pub fn new(t: T) -> Self {
        Card {
            t,
            ready_timeouts: 0,
            step: None,
        }
    }

    pub fn into_inner(self) -> T {
        self.t
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.t
    }

    fn usb(&self, source: UsbError) -> DeviceError {
        DeviceError::Usb {
            step: self.step,
            source,
        }
    }

    /// True once the bridge firmware runs: `REQ_ID` answers instead of stalling.
    pub fn is_booted(&mut self) -> Result<bool, DeviceError> {
        match self.t.control_in(REQ_ID, REQ_ID_VALUE, 0, 4) {
            Ok(id) => Ok(id.len() == 4),
            Err(UsbError::Stall) => Ok(false),
            Err(e) => Err(self.usb(e)),
        }
    }

    /// Uploads the firmware records, starts it, and waits for it to answer.
    pub fn boot(&mut self, fw: &Firmware) -> Result<(), DeviceError> {
        self.step = None;
        for record in &fw.records {
            self.t
                .bulk_out(EP_FW_OUT, record)
                .map_err(|e| self.usb(e))?;
        }
        self.t
            .bulk_out(EP_FW_OUT, &FW_GO)
            .map_err(|e| self.usb(e))?;
        // The bridge restarts as the firmware takes over; like Elgato's app, treat errors in this
        // window as "not up yet" rather than failures.
        for _ in 0..BOOT_CHECKS {
            if self.is_booted().unwrap_or(false) {
                return Ok(());
            }
            sleep(BOOT_CHECK_INTERVAL);
        }
        Err(DeviceError::BootTimeout)
    }

    /// Replays `seq`. Returns `Ok(false)` if `stop` was set before the sequence finished.
    pub fn run(
        &mut self,
        seq: &[Op],
        encoder: &EncoderSettings,
        stop: &AtomicBool,
    ) -> Result<bool, DeviceError> {
        let finished = self.replay(seq, encoder, Some(stop), true);
        self.step = None;
        finished
    }

    /// Stops the encoder and powers the card's processor down, as Elgato's app does on quit.
    /// Returns `Ok(true)` once the card acknowledged the power-down.
    pub fn shutdown(&mut self) -> Result<bool, DeviceError> {
        self.replay(STOP_SEQ, &EncoderSettings::default(), None, false)?;
        for _ in 0..SHUTDOWN_ROUNDS {
            self.i2c_write(I2C_ENCODER, &SHUTDOWN_PROBE)?;
            let ack = self.i2c_read(I2C_ENCODER, 3)?;
            // Elgato's app ignores the result of this request; so do we.
            let _ = self.t.control_out(PROCESSOR_OFF.0, 0, 0, &PROCESSOR_OFF.1);
            if ack == SHUTDOWN_ACK {
                return Ok(true);
            }
            sleep(SHUTDOWN_INTERVAL);
        }
        Ok(false)
    }

    /// The HDMI receiver's input measurement: registers `64:63` and `66:65` of its bank 0, read
    /// through the encoder bridge (`9d cd <reg>`), as elgato-gchd does to detect the resolution.
    pub fn input_signature(&mut self) -> Result<(u16, u16), DeviceError> {
        const RECEIVER: u8 = 0x9c;
        self.i2c_write(RECEIVER, &[0x00, 0xcc])?; // bank 0 (values are XOR 0xcc)
        let mut read = |reg: u8| -> Result<u16, DeviceError> {
            self.i2c_write(I2C_ENCODER, &[0x9d, 0xcd, reg])?;
            Ok(u16::from(
                self.i2c_read(I2C_ENCODER, 1)?.first().copied().unwrap_or(0),
            ))
        };
        let a = read(0x64)? << 8 | read(0x63)?;
        let b = read(0x66)? << 8 | read(0x65)?;
        Ok((a, b))
    }

    fn replay(
        &mut self,
        seq: &[Op],
        encoder: &EncoderSettings,
        stop: Option<&AtomicBool>,
        track: bool,
    ) -> Result<bool, DeviceError> {
        for (i, op) in seq.iter().enumerate() {
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                return Ok(false);
            }
            if track {
                self.step = Some(i);
            }
            self.exec(op, encoder)?;
        }
        Ok(true)
    }

    fn exec(&mut self, op: &Op, encoder: &EncoderSettings) -> Result<(), DeviceError> {
        match *op {
            Op::I2cWrite { addr, data } => match encoder.rewrite(data) {
                Some(rewritten) if addr == I2C_ENCODER => self.i2c_write(addr, &rewritten),
                _ => self.i2c_write(addr, data),
            },
            Op::I2cRead { addr, len } => self.i2c_read(addr, len).map(drop),
            Op::I2cPoll {
                addr,
                data,
                mask,
                expect,
            } => {
                for _ in 0..MAX_POLL_TRIES {
                    self.i2c_write(addr, data)?;
                    if self
                        .i2c_read(addr, 1)?
                        .first()
                        .is_some_and(|b| b & mask == expect)
                    {
                        return Ok(());
                    }
                }
                Err(DeviceError::PollTimeout {
                    step: self.step.unwrap_or(0),
                })
            }
            Op::CtrlOut {
                req,
                value,
                index,
                data,
            } => self
                .t
                .control_out(req, value, index, data)
                .map_err(|e| self.usb(e)),
            Op::CtrlIn {
                req,
                value,
                index,
                len,
            } => self
                .t
                .control_in(req, value, index, len)
                .map(drop)
                .map_err(|e| self.usb(e)),
        }
    }

    /// Waits for the I²C engine like Elgato's app: bounded, then proceeds anyway.
    fn wait_ready(&mut self) -> Result<(), DeviceError> {
        for _ in 0..READY_POLLS {
            let status = self
                .t
                .control_in(REQ_STATUS, 0, 0, 2)
                .map_err(|e| self.usb(e))?;
            if status.get(1).is_some_and(|b| b & 1 == 1) {
                self.ready_timeouts = 0;
                return Ok(());
            }
        }
        self.ready_timeouts += 1;
        if self.ready_timeouts > MAX_READY_TIMEOUTS {
            return Err(DeviceError::I2cStuck {
                step: self.step.unwrap_or(0),
            });
        }
        Ok(())
    }

    fn i2c_write(&mut self, addr: u8, data: &[u8]) -> Result<(), DeviceError> {
        self.wait_ready()?;
        self.t
            .control_out(REQ_I2C_W, 0, 0, &i2c_write_payload(addr, data))
            .map_err(|e| self.usb(e))
    }

    fn i2c_read(&mut self, addr: u8, len: u8) -> Result<Vec<u8>, DeviceError> {
        self.wait_ready()?;
        self.t
            .control_in(
                REQ_I2C_R,
                i2c_read_value(addr, len),
                I2C_READ_INDEX,
                u16::from(len),
            )
            .map_err(|e| self.usb(e))
    }
}
