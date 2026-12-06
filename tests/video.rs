use hd60::picture::{Signal, classify};
use hd60::ts::{Demuxer, StreamKind};
use hd60::video::VideoDecoder;

const TINY: &[u8] = include_bytes!("fixtures/tiny.ts");

fn video_aus(ts: &[u8]) -> Vec<(Vec<u8>, Option<i64>)> {
    let mut d = Demuxer::new();
    let mut pes = d.push(ts);
    pes.extend(d.flush());
    pes.into_iter()
        .filter(|p| p.kind == StreamKind::Video)
        .map(|p| (p.data, p.pts))
        .collect()
}

fn decode_all(dec: &mut VideoDecoder, aus: &[(Vec<u8>, Option<i64>)], w: usize, h: usize) -> usize {
    let mut frames = 0;
    for (au, pts) in aus {
        dec.decode(au, *pts, &mut |f| {
            assert_eq!(f.len(), w * h * 2);
            frames += 1;
        })
        .unwrap();
    }
    dec.flush(&mut |_| frames += 1).unwrap();
    frames
}

#[test]
fn software_decodes_every_frame_to_yuyv() {
    let mut dec = VideoDecoder::new(320, 180, false).unwrap();
    assert_eq!(dec.backend(), "h264");
    assert_eq!(decode_all(&mut dec, &video_aus(TINY), 320, 180), 25);
}

#[test]
fn decoded_testsrc_is_live() {
    let mut dec = VideoDecoder::new(320, 180, false).unwrap();
    let mut signals = Vec::new();
    for (au, pts) in video_aus(TINY) {
        dec.decode(&au, pts, &mut |f| signals.push(classify(f, 320, 180)))
            .unwrap();
    }
    assert!(!signals.is_empty() && signals.iter().all(|s| *s == Signal::Live));
}

#[test]
fn corrupt_access_unit_is_survived() {
    let mut aus = video_aus(TINY);
    let mid = &mut aus[10].0;
    let n = mid.len();
    mid[n / 3..2 * n / 3].fill(0xa5);
    let mut dec = VideoDecoder::new(320, 180, false).unwrap();
    assert!(decode_all(&mut dec, &aus, 320, 180) >= 20);
}

#[test]
#[ignore = "needs an NVIDIA GPU"]
fn nvdec_decodes_fixture() {
    let mut dec = VideoDecoder::new(320, 180, true).unwrap();
    assert_eq!(dec.backend(), "h264_cuvid");
    assert!(decode_all(&mut dec, &video_aus(TINY), 320, 180) >= 20);
}

/// Real recordings from the card (not committed): no-signal, HDCP-blanked and live picture.
#[test]
#[ignore = "needs recordings in ~/Videos/hd60"]
fn classifies_real_card_recordings() {
    let home = std::env::var("HOME").unwrap();
    for (file, want) in [
        ("test.ts", Signal::NoSignal),
        ("test3.ts", Signal::Blank),
        ("test5.ts", Signal::Live),
    ] {
        let ts = std::fs::read(format!("{home}/Videos/hd60/{file}")).unwrap();
        let ts = &ts[..ts.len().min(8 << 20)];
        let mut dec = VideoDecoder::new(1920, 1080, false).unwrap();
        let mut got = Vec::new();
        for (au, pts) in video_aus(ts) {
            dec.decode(&au, pts, &mut |f| got.push(classify(f, 1920, 1080)))
                .unwrap();
        }
        let n = got.iter().filter(|s| **s == want).count();
        assert!(
            n * 10 >= got.len() * 9,
            "{file}: {n}/{} frames were {want:?}",
            got.len()
        );
    }
}

/// Frames must come out in display order (the fixture has B-frames, like the card's IBBP GOP).
#[test]
fn frames_come_out_in_display_order() {
    // Reference: FFmpeg's own decode, scaled the same way (made once with
    // `ffmpeg -i tiny.ts -map 0:v -vf scale=320:180:flags=bilinear -pix_fmt yuyv422 -f rawvideo`);
    // compared by per-frame mean luma, which changes as testsrc's counter and gradient move.
    let mut dec = VideoDecoder::new(320, 180, false).unwrap();
    let mut ours = Vec::new();
    let mean = |f: &[u8]| {
        f.iter().step_by(2).map(|&y| u64::from(y)).sum::<u64>() as f64 / (f.len() / 2) as f64
    };
    for (au, pts) in video_aus(TINY) {
        dec.decode(&au, pts, &mut |f| ours.push(mean(f))).unwrap();
    }
    dec.flush(&mut |f| ours.push(mean(f))).unwrap();
    let reference = include_bytes!("fixtures/tiny-ref-luma.txt");
    let reference: Vec<f64> = std::str::from_utf8(reference)
        .unwrap()
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    assert_eq!(ours.len(), reference.len());
    for (i, (a, b)) in ours.iter().zip(&reference).enumerate() {
        assert!(
            (a - b).abs() < 0.5,
            "frame {i}: ours {a:.2}, reference {b:.2} — out of order?\nours {ours:.2?}\nref  {reference:.2?}"
        );
    }
}

#[test]
fn keyframes_only_mode_decodes_just_the_i_frames() {
    // The fixture's GOP is 12 frames: I-frames at 0, 12 and 24.
    let mut dec = VideoDecoder::new(320, 180, false).unwrap();
    dec.set_keyframes_only(true);
    assert_eq!(decode_all(&mut dec, &video_aus(TINY), 320, 180), 3);
}

#[test]
fn leaving_keyframes_only_resumes_cleanly_at_the_next_keyframe() {
    let aus = video_aus(TINY);
    let mut dec = VideoDecoder::new(320, 180, false).unwrap();
    dec.set_keyframes_only(true);
    let mut n = 0;
    for (au, pts) in &aus[..6] {
        dec.decode(au, *pts, &mut |_| n += 1).unwrap();
    }
    // Back to full decoding mid-GOP: frames before the next I-frame would reference skipped
    // frames, so nothing is output until then; after it, every frame.
    dec.set_keyframes_only(false);
    let mut after = Vec::new();
    for (i, (au, pts)) in aus[6..].iter().enumerate() {
        dec.decode(au, *pts, &mut |_| after.push(i + 6)).unwrap();
    }
    dec.flush(&mut |_| after.push(usize::MAX)).unwrap();
    assert!(!after.is_empty());
    assert!(
        after.len() >= 12 && after.len() <= 14,
        "{} frames after resuming: {after:?}",
        after.len()
    );
}
