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
