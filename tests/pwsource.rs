use hd60::audio::AudioRing;
use hd60::pwsource::{NODE_NAME, PipeWireSource};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

#[test]
#[ignore = "needs a running PipeWire session"]
fn apps_can_record_the_source_and_usage_is_reported() {
    let ring = Arc::new(AudioRing::new(48_000 * 2));
    let src = PipeWireSource::start(ring.clone()).unwrap();
    assert!(!src.in_use());
    let feeder = {
        let ring = ring.clone();
        std::thread::spawn(move || {
            let mut phase = 0f32;
            for _ in 0..300 {
                let mut block = Vec::with_capacity(960);
                for _ in 0..480 {
                    let v = (phase * std::f32::consts::TAU).sin() * 0.5;
                    phase = (phase + 440.0 / 48_000.0).fract();
                    block.extend_from_slice(&[v, v]);
                }
                ring.push(&block);
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    };
    let out = std::env::temp_dir().join("hd60-pwsource-test.wav");
    let mut rec = Command::new("pw-record")
        .args([
            "--target",
            NODE_NAME,
            "--rate",
            "48000",
            "--channels",
            "1",
            "--format",
            "s16",
        ])
        .arg(&out)
        .spawn()
        .unwrap();
    let mut saw_use = false;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(100));
        saw_use |= src.in_use();
    }
    unsafe { libc::kill(rec.id() as i32, libc::SIGINT) };
    rec.wait().unwrap();
    assert!(saw_use, "recording did not mark the source as in use");
    // PipeWire suspends an unlinked node after its idle timeout (~5 s), not instantly.
    let released = std::time::Instant::now();
    while src.in_use() && released.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
    }
    eprintln!(
        "source released {:?} after the recorder exited",
        released.elapsed()
    );
    assert!(
        !src.in_use(),
        "source still in use 10 s after the recorder exited"
    );
    feeder.join().unwrap();

    let wav = std::fs::read(&out).unwrap();
    let pcm: Vec<i16> = wav[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();
    let loud: Vec<i16> = pcm.iter().copied().skip_while(|v| v.abs() < 3000).collect();
    assert!(
        loud.len() > 24_000,
        "only {} loud samples recorded",
        loud.len()
    );
    let rising = loud
        .windows(2)
        .filter(|w| w[0] < -3000 && w[1] >= -3000)
        .count();
    let hz = rising as f64 / (loud.len() as f64 / 48_000.0);
    assert!((420.0..460.0).contains(&hz), "recorded tone at {hz:.1} Hz");
}
