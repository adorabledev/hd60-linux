use hd60::loopback::{Loopback, abi_sizes};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[test]
fn ioctl_structs_match_the_kernel_abi() {
    // sizeof() on x86_64 Linux: v4l2_format, v4l2_streamparm, v4l2_event_subscription, v4l2_event.
    assert_eq!(abi_sizes(), (208, 204, 32, 136));
}

#[test]
#[ignore = "needs v4l2loopback at /dev/video60 and ffmpeg"]
fn apps_can_read_frames_and_usage_is_reported() {
    let (w, h) = (640u32, 360u32);
    let mut lb = Loopback::open(Path::new("/dev/video60"), w, h, (60000, 1001)).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let reader = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let out = Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "v4l2",
                    "-i",
                    "/dev/video60",
                    "-frames:v",
                    "5",
                    "-f",
                    "null",
                    "-",
                ])
                .output()
                .unwrap();
            stop.store(true, Ordering::Relaxed);
            out
        })
    };
    let frame = vec![128u8; (w * h * 2) as usize];
    let mut usage = Vec::new();
    for _ in 0..300 {
        lb.write_frame(&frame).unwrap();
        if let Some(u) = lb.poll_usage(Duration::from_millis(16)).unwrap() {
            usage.push(u);
        }
        if stop.load(Ordering::Relaxed) && usage.last() == Some(&false) {
            break;
        }
    }
    let out = reader.join().unwrap();
    assert!(
        out.status.success(),
        "ffmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(usage.contains(&true), "never saw a reader: {usage:?}");
    assert_eq!(
        usage.last(),
        Some(&false),
        "reader exit not reported: {usage:?}"
    );
}

#[test]
fn usage_subscription_asks_for_the_current_state() {
    // V4L2_EVENT_SUB_FL_SEND_INITIAL = 1: a daemon that (re)starts while an app is already
    // streaming must learn that immediately, not wait for the next open/close.
    let (event_type, flags) = hd60::loopback::usage_subscription();
    assert_eq!(event_type, 0x0800_0000 + 0x08E0_0000 + 1);
    assert_eq!(flags & 1, 1);
}
