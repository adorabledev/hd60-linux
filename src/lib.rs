//! Userspace driver for the original Elgato Game Capture HD60 (USB 0fd9:005c).

pub mod audio;
pub mod capture;
pub mod device;
pub mod fake;
pub mod firmware;
#[rustfmt::skip]
pub mod init_seq;
pub mod input;
pub mod loopback;
pub mod ops;
pub mod picture;
pub mod protocol;
pub mod pwsource;
pub mod recovery;
pub mod session;
pub mod supervisor;
pub mod transport;
pub mod ts;
pub mod usb;
pub mod video;
