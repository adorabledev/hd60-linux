//! The seam between protocol logic and real USB: everything above talks to a [`Transport`].

/// A USB-level failure, independent of the USB library underneath.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UsbError {
    #[error("endpoint stalled")]
    Stall,
    #[error("transfer timed out")]
    Timeout,
    #[error("device disconnected")]
    Disconnected,
    #[error("USB I/O error: {0}")]
    Io(String),
}

/// Vendor control transfers (device recipient) and bulk OUT, as the HD60 needs them.
pub trait Transport {
    fn control_in(
        &mut self,
        req: u8,
        value: u16,
        index: u16,
        len: u16,
    ) -> Result<Vec<u8>, UsbError>;
    fn control_out(&mut self, req: u8, value: u16, index: u16, data: &[u8])
    -> Result<(), UsbError>;
    fn bulk_out(&mut self, ep: u8, data: &[u8]) -> Result<(), UsbError>;
}
