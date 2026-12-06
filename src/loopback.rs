//! The writer side of a v4l2loopback device: what apps see as the "Elgato HD60" camera.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

const V4L2_BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
const V4L2_FIELD_NONE: u32 = 1;
const V4L2_COLORSPACE_REC709: u32 = 3;
const V4L2_CAP_TIMEPERFRAME: u32 = 0x1000;
const V4L2_PIX_FMT_YUYV: u32 = u32::from_le_bytes(*b"YUYV");
/// v4l2loopback's client-usage event: `V4L2_EVENT_PRIVATE_START + 0x08E00000 + 1`.
const V4L2_EVENT_PRI_CLIENT_USAGE: u32 = 0x0800_0000 + 0x08E0_0000 + 1;

#[repr(C)]
#[derive(Default)]
struct PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
union FormatUnion {
    pix: std::mem::ManuallyDrop<PixFormat>,
    raw: [u8; 200],
    _align: [u64; 25],
}

#[repr(C)]
struct Format {
    type_: u32,
    fmt: FormatUnion,
}

#[repr(C)]
#[derive(Default)]
struct OutputParm {
    capability: u32,
    outputmode: u32,
    timeperframe_num: u32,
    timeperframe_den: u32,
    extendedmode: u32,
    writebuffers: u32,
    reserved: [u32; 4],
}

#[repr(C)]
union ParmUnion {
    output: std::mem::ManuallyDrop<OutputParm>,
    raw: [u8; 200],
}

#[repr(C)]
struct StreamParm {
    type_: u32,
    parm: ParmUnion,
}

#[repr(C)]
#[derive(Default)]
struct EventSubscription {
    type_: u32,
    id: u32,
    flags: u32,
    reserved: [u32; 5],
}

#[repr(C)]
struct Event {
    type_: u32,
    u: [u64; 8],
    pending: u32,
    sequence: u32,
    timestamp: libc::timespec,
    id: u32,
    reserved: [u32; 8],
}

const fn ioc(dir: u32, nr: u32, size: usize) -> libc::c_ulong {
    ((dir << 30) | ((size as u32) << 16) | ((b'V' as u32) << 8) | nr) as libc::c_ulong
}
const IOC_W: u32 = 1;
const IOC_R: u32 = 2;
const VIDIOC_S_FMT: libc::c_ulong = ioc(IOC_R | IOC_W, 5, size_of::<Format>());
const VIDIOC_S_PARM: libc::c_ulong = ioc(IOC_R | IOC_W, 22, size_of::<StreamParm>());
const VIDIOC_DQEVENT: libc::c_ulong = ioc(IOC_R, 89, size_of::<Event>());
const VIDIOC_SUBSCRIBE_EVENT: libc::c_ulong = ioc(IOC_W, 90, size_of::<EventSubscription>());

const V4L2_EVENT_SUB_FL_SEND_INITIAL: u32 = 1;

/// The usage-event subscription `(type, flags)`; asks for the current state on subscribe.
pub fn usage_subscription() -> (u32, u32) {
    (V4L2_EVENT_PRI_CLIENT_USAGE, V4L2_EVENT_SUB_FL_SEND_INITIAL)
}

/// `sizeof` of the ioctl structs as laid out here, for checking against the kernel ABI.
pub fn abi_sizes() -> (usize, usize, usize, usize) {
    (
        size_of::<Format>(),
        size_of::<StreamParm>(),
        size_of::<EventSubscription>(),
        size_of::<Event>(),
    )
}

fn ioctl<T>(file: &File, req: libc::c_ulong, arg: &mut T) -> io::Result<()> {
    // SAFETY: `arg` is a live, correctly sized #[repr(C)] struct for `req`.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), req, arg as *mut T) };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub struct Loopback {
    file: File,
    frame_len: usize,
}

impl Loopback {
    /// Opens `path` as the producer of `w`×`h` YUYV frames at `fps` = (num, den) frames/s.
    pub fn open(path: &Path, w: u32, h: u32, fps: (u32, u32)) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        let pix = PixFormat {
            width: w,
            height: h,
            pixelformat: V4L2_PIX_FMT_YUYV,
            field: V4L2_FIELD_NONE,
            bytesperline: w * 2,
            sizeimage: w * h * 2,
            colorspace: V4L2_COLORSPACE_REC709,
            ..Default::default()
        };
        let mut fmt = Format {
            type_: V4L2_BUF_TYPE_VIDEO_OUTPUT,
            fmt: FormatUnion { raw: [0; 200] },
        };
        fmt.fmt.pix = std::mem::ManuallyDrop::new(pix);
        ioctl(&file, VIDIOC_S_FMT, &mut fmt)?;

        let out = OutputParm {
            capability: V4L2_CAP_TIMEPERFRAME,
            timeperframe_num: fps.1,
            timeperframe_den: fps.0,
            ..Default::default()
        };
        let mut parm = StreamParm {
            type_: V4L2_BUF_TYPE_VIDEO_OUTPUT,
            parm: ParmUnion { raw: [0; 200] },
        };
        parm.parm.output = std::mem::ManuallyDrop::new(out);
        ioctl(&file, VIDIOC_S_PARM, &mut parm)?;

        // The one subscription the daemon uses; see usage_subscription().
        let (type_, flags) = usage_subscription();
        let mut sub = EventSubscription {
            type_,
            flags,
            ..Default::default()
        };
        ioctl(&file, VIDIOC_SUBSCRIBE_EVENT, &mut sub)?;
        Ok(Loopback {
            file,
            frame_len: (w * h * 2) as usize,
        })
    }

    /// Publishes one frame. A full queue (no reader keeping up) drops the frame.
    pub fn write_frame(&mut self, yuyv: &[u8]) -> io::Result<()> {
        debug_assert_eq!(yuyv.len(), self.frame_len);
        match self.file.write(yuyv) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Waits up to `timeout` for usage changes; returns the latest state if one arrived:
    /// `Some(true)` = at least one app is streaming from the camera.
    pub fn poll_usage(&mut self, timeout: Duration) -> io::Result<Option<bool>> {
        let mut pfd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLPRI,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        let r = unsafe {
            libc::poll(
                &mut pfd,
                1,
                timeout.as_millis().min(i32::MAX as u128) as i32,
            )
        };
        if r < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::Interrupted {
                Ok(None)
            } else {
                Err(e)
            };
        }
        if r == 0 || pfd.revents & libc::POLLPRI == 0 {
            return Ok(None);
        }
        let mut latest = None;
        loop {
            // SAFETY: all-zero is a valid Event.
            let mut ev: Event = unsafe { std::mem::zeroed() };
            match ioctl(&self.file, VIDIOC_DQEVENT, &mut ev) {
                Ok(()) if ev.type_ == V4L2_EVENT_PRI_CLIENT_USAGE => {
                    // struct v4l2_event_client_usage { __u32 count; } at the start of the union.
                    let count =
                        u32::from_ne_bytes(ev.u[0].to_ne_bytes()[..4].try_into().expect("4 bytes"));
                    latest = Some(count != 0);
                }
                Ok(()) => {}
                Err(e) if e.raw_os_error() == Some(libc::ENOENT) => return Ok(latest),
                Err(e) => return Err(e),
            }
            if ev.pending == 0 {
                return Ok(latest);
            }
        }
    }
}
