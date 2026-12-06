use hd60::ts::{Demuxer, Pes, StreamKind};

const TINY: &[u8] = include_bytes!("fixtures/tiny.ts");

fn demux_all(chunks: impl Iterator<Item = Vec<u8>>) -> Vec<Pes> {
    let mut d = Demuxer::new();
    let mut out = Vec::new();
    for c in chunks {
        out.extend(d.push(&c));
    }
    out.extend(d.flush());
    out
}

fn count(p: &[Pes], k: StreamKind) -> usize {
    p.iter().filter(|x| x.kind == k).count()
}

#[test]
fn finds_all_frames() {
    let pes = demux_all(std::iter::once(TINY.to_vec()));
    assert_eq!(count(&pes, StreamKind::Video), 25);
    // Several MP2 frames share a PES; 42 frames of 384 bytes (128 kbit/s at 48 kHz) in total.
    let audio: usize = pes
        .iter()
        .filter(|p| p.kind == StreamKind::Audio)
        .map(|p| p.data.len())
        .sum();
    assert_eq!(audio, 42 * 384);
    assert!(
        pes.iter()
            .filter(|p| p.kind == StreamKind::Audio)
            .all(|p| p.data.starts_with(&[0xff]))
    );
}

#[test]
fn video_starts_with_annexb_start_code_and_has_pts() {
    let pes = demux_all(std::iter::once(TINY.to_vec()));
    for v in pes.iter().filter(|p| p.kind == StreamKind::Video) {
        assert!(v.data.starts_with(&[0, 0, 0, 1]) || v.data.starts_with(&[0, 0, 1]));
        assert!(v.pts.is_some());
    }
}

#[test]
fn audio_pts_increase() {
    let pes = demux_all(std::iter::once(TINY.to_vec()));
    let pts: Vec<i64> = pes
        .iter()
        .filter(|p| p.kind == StreamKind::Audio)
        .map(|p| p.pts.unwrap())
        .collect();
    assert!(pts.windows(2).all(|w| w[1] > w[0]), "{pts:?}");
}

#[test]
fn chunking_does_not_matter() {
    let whole = demux_all(std::iter::once(TINY.to_vec()));
    let bytewise = demux_all(TINY.iter().map(|b| vec![*b]));
    let odd = demux_all(TINY.chunks(1316 + 7).map(|c| c.to_vec()));
    assert_eq!(whole, bytewise);
    assert_eq!(whole, odd);
}

#[test]
fn garbage_prefix_is_skipped() {
    let mut data = vec![0x00, 0x47, 0x12, 0x99, 0x47];
    data.extend_from_slice(TINY);
    let pes = demux_all(std::iter::once(data));
    assert_eq!(count(&pes, StreamKind::Video), 25);
}

/// Index of the n-th 188-byte packet of `pid` that does not start a PES.
fn nth_continuation_packet(ts: &[u8], pid: u16, n: usize) -> usize {
    ts.chunks(188)
        .enumerate()
        .filter(|(_, p)| (u16::from(p[1] & 0x1f) << 8 | u16::from(p[2])) == pid && p[1] & 0x40 == 0)
        .nth(n)
        .map(|(i, _)| i)
        .unwrap()
}

#[test]
fn a_frame_missing_a_packet_is_dropped_not_passed_on() {
    let clean = demux_all(std::iter::once(TINY.to_vec()));
    // The fixture's video PID (ffmpeg's default first stream PID).
    let video_pid = 0x100;
    let victim = nth_continuation_packet(TINY, video_pid, 10);
    let mut damaged = TINY.to_vec();
    damaged.drain(victim * 188..(victim + 1) * 188);
    let got = demux_all(std::iter::once(damaged));
    assert_eq!(
        count(&got, StreamKind::Video),
        24,
        "exactly the damaged frame must be dropped"
    );
    // Every frame that survives is byte-identical to the clean one.
    for v in got.iter().filter(|p| p.kind == StreamKind::Video) {
        assert!(clean.contains(v), "a damaged frame leaked through");
    }
    assert_eq!(
        count(&got, StreamKind::Audio),
        count(&clean, StreamKind::Audio)
    );
}

/// The last packet of a video PES is padded with adaptation-field stuffing (the HD60 and ffmpeg
/// both do this); the frame must be released right then, not when the next frame starts (up to a
/// frame period later).
#[test]
fn video_frame_is_released_on_its_stuffed_last_packet() {
    let mut d = Demuxer::new();
    let mut released = 0;
    let mut video_starts_seen = 0;
    for p in TINY.chunks(188) {
        let pid = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
        if pid == 0x100 && p[1] & 0x40 != 0 {
            // A new video frame starts: every earlier frame must already be out.
            assert_eq!(
                released, video_starts_seen,
                "frame {video_starts_seen} was held until the next one started"
            );
            video_starts_seen += 1;
        }
        released += d
            .push(p)
            .iter()
            .filter(|x| x.kind == StreamKind::Video)
            .count();
    }
    assert_eq!(released, 25);
}
