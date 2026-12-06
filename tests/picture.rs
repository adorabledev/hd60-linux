use hd60::picture::{Signal, classify, render_status};

const W: usize = 320;
const H: usize = 180;

/// A YUYV frame with every luma sample from `y(x, y)` and neutral chroma.
fn frame(y: impl Fn(usize, usize) -> u8) -> Vec<u8> {
    let mut f = Vec::with_capacity(W * H * 2);
    for row in 0..H {
        for col in 0..W {
            f.push(y(col, row));
            f.push(128);
        }
    }
    f
}

#[test]
fn classifies_card_screens() {
    assert_eq!(classify(&frame(|_, _| 0), W, H), Signal::Blank);
    // Video-range black (16) is real content (a black screen), not the card blanking (0).
    assert_eq!(classify(&frame(|_, _| 16), W, H), Signal::Live);
    assert_eq!(classify(&frame(|_, _| 29), W, H), Signal::NoSignal);
    assert_eq!(
        classify(&frame(|x, _| (x * 255 / W) as u8), W, H),
        Signal::Live
    );
    assert_eq!(classify(&frame(|_, _| 120), W, H), Signal::Live); // flat but not a card screen
}

#[test]
fn dark_scene_with_detail_is_live() {
    // A night scene: mostly black, a few bright pixels.
    assert_eq!(
        classify(
            &frame(|x, y| if (x + y) % 40 == 0 { 200 } else { 12 }),
            W,
            H
        ),
        Signal::Live
    );
}

#[test]
fn status_frame_has_text_in_the_middle_only() {
    let f = render_status(W, H, &["Elgato HD60", "No HDMI signal"]);
    assert_eq!(f.len(), W * H * 2);
    let luma = |x: usize, y: usize| f[(y * W + x) * 2];
    let bright_mid = (H / 3..2 * H / 3)
        .flat_map(|y| (0..W).map(move |x| (x, y)))
        .filter(|&(x, y)| luma(x, y) > 200)
        .count();
    assert!(
        bright_mid > 100,
        "only {bright_mid} bright pixels in the text band"
    );
    for (x, y) in [(0, 0), (W - 1, 0), (0, H - 1), (W - 1, H - 1)] {
        assert!(luma(x, y) < 64, "corner ({x},{y}) is bright");
    }
}

#[test]
fn status_frame_is_not_mistaken_for_a_card_screen() {
    let f = render_status(W, H, &["Elgato HD60", "Starting…"]);
    assert_eq!(classify(&f, W, H), Signal::Live);
}

#[test]
fn long_lines_and_unicode_do_not_panic() {
    let long = "x".repeat(500);
    let f = render_status(W, H, &[&long, "Starting…", "ß ✓ 日本"]);
    assert_eq!(f.len(), W * H * 2);
}

#[test]
fn only_the_cards_own_zero_black_is_blank() {
    // Measured: HDCP blanking is luma 0 on every pixel; a black desktop is 16 with UI at 235.
    assert_eq!(classify(&frame(|_, _| 0), W, H), Signal::Blank);
    assert_eq!(classify(&frame(|_, _| 3), W, H), Signal::Blank);
    assert_eq!(
        classify(&frame(|x, y| if x == 0 || y == 0 { 235 } else { 16 }), W, H),
        Signal::Live
    );
}
