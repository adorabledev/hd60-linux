//! Userspace driver for the original Elgato Game Capture HD60 (USB 0fd9:005c).

pub mod device;
pub mod fake;
pub mod firmware;
pub mod init_seq;
pub mod ops;
pub mod protocol;
pub mod session;
pub mod transport;
pub mod usb;
