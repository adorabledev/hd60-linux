use hd60::audio::{AudioDecoder, AudioRing, CHANNELS, RATE};
use hd60::ts::{Demuxer, StreamKind};

const TINY: &[u8] = include_bytes!("fixtures/tiny.ts");

#[test]
fn ring_passes_samples_through_in_order() {
    let ring = AudioRing::new(1000);
    ring.push(&[1.0, 2.0, 3.0, 4.0]);
    let mut out = [0.0; 4];
    assert_eq!(ring.pop_into(&mut out), 4);
    assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn ring_pads_with_silence_when_empty() {
    let ring = AudioRing::new(1000);
    ring.push(&[0.5, 0.5]);
    let mut out = [9.0; 6];
    assert_eq!(ring.pop_into(&mut out), 2);
    assert_eq!(out, [0.5, 0.5, 0.0, 0.0, 0.0, 0.0]);
}

#[test]
fn ring_drops_oldest_instead_of_building_latency() {
    let ring = AudioRing::new(4);
    ring.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let mut out = [0.0; 4];
    ring.pop_into(&mut out);
    assert_eq!(out, [3.0, 4.0, 5.0, 6.0]);
}

#[test]
fn ring_keeps_channels_aligned_when_dropping() {
    let ring = AudioRing::new(4); // capacity in samples; must drop whole stereo frames
    ring.push(&[1.0, 1.5, 2.0, 2.5, 3.0]);
    let mut out = [0.0; 4];
    ring.pop_into(&mut out);
    assert_eq!(out[0], 2.0, "a stereo frame was split: {out:?}");
}

#[test]
fn decodes_mp2_tone_to_48k_stereo_float() {
    assert_eq!((RATE, CHANNELS), (48_000, 2));
    let mut d = Demuxer::new();
    let mut pes = d.push(TINY);
    pes.extend(d.flush());
    let mut dec = AudioDecoder::new().unwrap();
    let mut samples = Vec::new();
    for p in pes.iter().filter(|p| p.kind == StreamKind::Audio) {
        dec.decode(&p.data, &mut |s| samples.extend_from_slice(s))
            .unwrap();
    }
    let frames = samples.len() / 2;
    assert!(
        (40_000..=52_000).contains(&frames),
        "{frames} frames for 1 s of audio"
    );
    // The fixture is a 440 Hz tone: count rising swings through ±0.05 (hysteresis, so the
    // near-silent encoder padding at the edges doesn't add noise crossings).
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    let (mut rising, mut armed) = (0usize, false);
    for v in &left {
        if *v < -0.05 {
            armed = true;
        } else if *v > 0.05 && armed {
            rising += 1;
            armed = false;
        }
    }
    let hz = rising as f64 / (frames as f64 / 48_000.0);
    assert!((430.0..450.0).contains(&hz), "tone measured at {hz:.1} Hz");
    // ffmpeg's sine source has amplitude 1/8; MP2 coding keeps the peak close to it.
    let peak = left.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!((0.08..=0.16).contains(&peak), "peak {peak}");
}

#[test]
fn realtime_read_never_waits_for_the_writer() {
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let ring = Arc::new(AudioRing::new(1000));
    ring.push(&[0.5; 8]);
    let held = ring.clone();
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        held.with_lock_held(|| {
            locked_tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        })
    });
    locked_rx.recv().unwrap();
    let mut out = [9.0f32; 8];
    let t = Instant::now();
    let n = ring.pop_into_realtime(&mut out);
    assert!(
        t.elapsed() < Duration::from_millis(50),
        "real-time read blocked for {:?}",
        t.elapsed()
    );
    assert_eq!(n, 0);
    assert_eq!(out, [0.0; 8], "contended read must output silence");
    holder.join().unwrap();
    assert_eq!(
        ring.pop_into_realtime(&mut out),
        8,
        "audio is still there afterwards"
    );
}
