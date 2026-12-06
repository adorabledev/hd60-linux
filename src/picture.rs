//! Telling the card's own screens apart from real pictures, and drawing status screens.
//!
//! The HD60 encodes a flat grey (luma ≈ 29) when it has no HDMI signal and pure black when the
//! picture is withheld (HDCP) or the input format isn't set up — see docs/hardware-notes.md.

use font8x8::{BASIC_FONTS, LATIN_FONTS, UnicodeFonts};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// A real picture.
    Live,
    /// The card's flat-grey "no input" screen.
    NoSignal,
    /// The card's own luma-0 black: HDCP, or an input format it wasn't set up for.
    Blank,
}

/// Luma samples taken per frame (spread over the image).
const SAMPLES: usize = 4096;
/// A card screen is flat: the 2nd–98th percentile spread stays within this.
const FLAT_SPREAD: u8 = 6;
/// The card blanks to luma 0 exactly; video-range black (16) is real content.
const BLANK_MAX: u8 = 4;
const NO_SIGNAL_LUMA: std::ops::RangeInclusive<u8> = 25..=33;

/// Classifies a YUYV frame of `width`×`height`.
pub fn classify(yuyv: &[u8], width: usize, height: usize) -> Signal {
    let pixels = (width * height).min(yuyv.len() / 2);
    if pixels == 0 {
        return Signal::Blank;
    }
    let step = (pixels / SAMPLES).max(1);
    let mut hist = [0u32; 256];
    let mut n = 0u32;
    for i in (0..pixels).step_by(step) {
        hist[usize::from(yuyv[i * 2])] += 1;
        n += 1;
    }
    let percentile = |p: u32| -> u8 {
        let target = n * p / 100;
        let mut seen = 0;
        for (v, c) in hist.iter().enumerate() {
            seen += c;
            if seen > target {
                return v as u8;
            }
        }
        255
    };
    let (lo, hi) = (percentile(2), percentile(98));
    if hi - lo > FLAT_SPREAD {
        Signal::Live
    } else if hi <= BLANK_MAX {
        Signal::Blank
    } else if NO_SIGNAL_LUMA.contains(&lo) && NO_SIGNAL_LUMA.contains(&hi) {
        Signal::NoSignal
    } else {
        Signal::Live
    }
}

const BACKGROUND_Y: u8 = 40;
const TEXT_Y: u8 = 235;
const NEUTRAL_UV: u8 = 128;
const GLYPH: usize = 8;

/// Renders a status screen: dark grey, `lines` centred, the first line larger.
pub fn render_status(width: usize, height: usize, lines: &[&str]) -> Vec<u8> {
    let mut f = Vec::with_capacity(width * height * 2);
    for _ in 0..width * height {
        f.extend_from_slice(&[BACKGROUND_Y, NEUTRAL_UV]);
    }
    let lines: Vec<Vec<[u8; 8]>> = lines.iter().map(|l| glyphs(l)).collect();
    let scale_for = |i: usize, len: usize| {
        let wanted = if i == 0 { height / 135 } else { height / 216 };
        let fits = width * 9 / 10 / (GLYPH * len.max(1));
        wanted.min(fits).max(1)
    };
    let scales: Vec<usize> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| scale_for(i, l.len()))
        .collect();
    let line_h = |s: usize| GLYPH * s * 2; // glyph plus the same again as spacing
    let total: usize = scales.iter().map(|&s| line_h(s)).sum();
    let mut y0 = height.saturating_sub(total) / 2;
    for (line, &s) in lines.iter().zip(&scales) {
        let w = line.len() * GLYPH * s;
        let x0 = width.saturating_sub(w) / 2;
        for (ci, glyph) in line.iter().enumerate() {
            for (gy, row) in glyph.iter().enumerate() {
                for gx in 0..GLYPH {
                    if row >> gx & 1 == 0 {
                        continue;
                    }
                    for dy in 0..s {
                        for dx in 0..s {
                            let (x, y) = (x0 + (ci * GLYPH + gx) * s + dx, y0 + gy * s + dy);
                            if x < width && y < height {
                                f[(y * width + x) * 2] = TEXT_Y;
                            }
                        }
                    }
                }
            }
        }
        y0 += line_h(s);
    }
    f
}

/// Bitmaps for `s`; characters outside the font become '?', and '…' becomes "...".
fn glyphs(s: &str) -> Vec<[u8; 8]> {
    let question = BASIC_FONTS.get('?').expect("'?' is in the basic font");
    s.replace('…', "...")
        .chars()
        .map(|c| {
            BASIC_FONTS
                .get(c)
                .or_else(|| LATIN_FONTS.get(c))
                .unwrap_or(question)
        })
        .collect()
}
