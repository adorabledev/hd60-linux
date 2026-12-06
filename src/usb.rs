//! The real HD60 over Linux usbfs, via nusb. The only module that touches hardware.

use crate::device::DeviceError;
use crate::protocol::{EP_FW_OUT, EP_TS_IN, INTERFACE, PID, VID};
use crate::session::TsSource;
use crate::transport::{Transport, UsbError};
use nusb::transfer::{
    Buffer, Bulk, ControlIn, ControlOut, ControlType, In, Out, Recipient, TransferError,
};
use nusb::{Device, Endpoint, Interface, MaybeFuture, Speed};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(1000);
/// Bulk-IN transfers kept in flight on the TS endpoint.
const TS_TRANSFERS: usize = 16;
/// Bytes per TS transfer: small (16 KB, a multiple of the 512-byte max packet size) so data
/// reaches the demuxer as it arrives rather than in large batches.
const TS_TRANSFER_LEN: usize = 16 * 1024;

fn map_err(e: TransferError) -> UsbError {
    match e {
        TransferError::Stall => UsbError::Stall,
        TransferError::Disconnected => UsbError::Disconnected,
        TransferError::Cancelled => UsbError::Timeout,
        other => UsbError::Io(other.to_string()),
    }
}

fn io_err(e: impl std::fmt::Display) -> DeviceError {
    DeviceError::Usb {
        step: None,
        source: UsbError::Io(e.to_string()),
    }
}

/// Opening/claiming failures that retrying or replugging cannot fix get their own errors.
fn open_err(e: nusb::Error) -> DeviceError {
    match e.kind() {
        nusb::ErrorKind::PermissionDenied => DeviceError::Access,
        nusb::ErrorKind::Busy => DeviceError::Busy,
        nusb::ErrorKind::NotFound | nusb::ErrorKind::Disconnected => DeviceError::NotFound,
        _ => io_err(e),
    }
}

/// An opened, claimed HD60.
pub struct NusbCard {
    device: Device,
    interface: Interface,
    fw_out: Option<Endpoint<Bulk, Out>>,
}

/// Finds the HD60, insists on high speed, opens it and claims its interface.
pub fn open() -> Result<NusbCard, DeviceError> {
    let info = nusb::list_devices()
        .wait()
        .map_err(io_err)?
        .find(|d| d.vendor_id() == VID && d.product_id() == PID)
        .ok_or(DeviceError::NotFound)?;
    if info.speed() != Some(Speed::High) {
        return Err(DeviceError::FullSpeed);
    }
    let device = info.open().wait().map_err(open_err)?;
    let interface = device.claim_interface(INTERFACE).wait().map_err(open_err)?;
    Ok(NusbCard {
        device,
        interface,
        fw_out: None,
    })
}

impl NusbCard {
    /// USB port reset; the card re-enumerates and must be opened again.
    pub fn reset(&self) -> Result<(), UsbError> {
        self.device
            .reset()
            .wait()
            .map_err(|e| UsbError::Io(e.to_string()))
    }

    /// Starts streaming from the TS endpoint.
    pub fn ts_stream(&self) -> Result<TsStream, UsbError> {
        let ep = self
            .interface
            .endpoint::<Bulk, In>(EP_TS_IN)
            .map_err(|e| UsbError::Io(e.to_string()))?;
        Ok(TsStream { ep })
    }
}

impl Transport for NusbCard {
    fn control_in(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        len: u16,
    ) -> Result<Vec<u8>, UsbError> {
        let data = ControlIn {
            control_type: ControlType::Vendor,
            recipient: Recipient::Device,
            request: req,
            value,
            index,
            length: len,
        };
        self.device
            .control_in(data, TIMEOUT)
            .wait()
            .map_err(map_err)
    }

    fn control_out(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> Result<(), UsbError> {
        let data = ControlOut {
            control_type: ControlType::Vendor,
            recipient: Recipient::Device,
            request: req,
            value,
            index,
            data,
        };
        self.device
            .control_out(data, TIMEOUT)
            .wait()
            .map_err(map_err)
    }

    fn bulk_out(&mut self, ep: u8, data: &[u8]) -> Result<(), UsbError> {
        debug_assert_eq!(ep, EP_FW_OUT, "the HD60 has one bulk OUT endpoint");
        if self.fw_out.is_none() {
            let e = self
                .interface
                .endpoint::<Bulk, Out>(ep)
                .map_err(|e| UsbError::Io(e.to_string()))?;
            self.fw_out = Some(e);
        }
        let out = self.fw_out.as_mut().expect("just set");
        out.submit(Buffer::from(data.to_vec()));
        match out.wait_next_complete(TIMEOUT) {
            Some(c) => c.status.map_err(map_err),
            None => {
                out.cancel_all();
                Err(UsbError::Timeout)
            }
        }
    }
}

/// The MPEG-TS stream, with [`TS_TRANSFERS`] reads always queued so the card never stalls.
pub struct TsStream {
    ep: Endpoint<Bulk, In>,
}

impl TsSource for TsStream {
    fn next(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, UsbError> {
        while self.ep.pending() < TS_TRANSFERS {
            let buf = self.ep.allocate(TS_TRANSFER_LEN);
            self.ep.submit(buf);
        }
        let Some(c) = self.ep.wait_next_complete(timeout) else {
            return Ok(None);
        };
        c.status.map_err(map_err)?;
        let chunk = c.buffer[..c.actual_len].to_vec();
        let mut buf = c.buffer;
        buf.clear();
        self.ep.submit(buf);
        Ok(Some(chunk))
    }
}

/// `(bus, address)` of the plugged-in HD60, if any. The address changes on every
/// re-enumeration, so a changed value proves the card was replugged or reset.
pub fn address() -> Option<(u8, u8)> {
    nusb::list_devices()
        .wait()
        .ok()?
        .find(|d| d.vendor_id() == VID && d.product_id() == PID)
        .map(|d| (d.busnum(), d.device_address()))
}

/// What the system knows about the plugged-in HD60, without opening it.
#[derive(Debug, Clone)]
pub struct CardInfo {
    pub bus: u8,
    pub address: u8,
    pub high_speed: bool,
}

impl CardInfo {
    /// The usbfs node apps open (`/dev/bus/usb/BBB/DDD`).
    pub fn device_node(&self) -> std::path::PathBuf {
        format!("/dev/bus/usb/{:03}/{:03}", self.bus, self.address).into()
    }
}

/// The plugged-in HD60, if any.
pub fn info() -> Option<CardInfo> {
    let d = nusb::list_devices()
        .wait()
        .ok()?
        .find(|d| d.vendor_id() == VID && d.product_id() == PID)?;
    Some(CardInfo {
        bus: d.busnum(),
        address: d.device_address(),
        high_speed: d.speed() == Some(Speed::High),
    })
}
