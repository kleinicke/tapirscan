//! Postal symbols read from gray levels where their bars are too narrow or blurred to
//! stand apart: long dark bands are found, bars are laid into them in every way, and the
//! best ways are fitted as whole symbols.
mod bands;
mod fit;
mod starts;

use crate::multiformat::formats::{
    AUSTRALIA_POST, INTELLIGENT_MAIL, JAPAN_POST, KIX, MAILMARK, PLANET, POSTNET, RM4SCC,
};
use crate::multiformat::four_state::Row;
use bands::Frame;
use fit::Kind;

/// The kinds of symbols of the formats in `mask` and their numbers of bars.
fn shapes(mask: u64) -> Vec<(Kind, Vec<usize>)> {
    let mut shapes = Vec::new();
    let [postnet, planet] = [POSTNET, PLANET].map(|f| mask & f != 0);
    if postnet || planet {
        let mut bars = Vec::new();
        if postnet {
            bars.extend([32, 52, 62]);
        }
        if planet {
            bars.extend([62, 72]);
        }
        bars.dedup();
        shapes.push((Kind::Two { postnet, planet }, bars));
    }
    if mask & RM4SCC != 0 {
        // The shortest postcodes and a check character.
        shapes.push((
            Kind::Royal { framed: true },
            (6..=21).map(|c| 4 * c + 2).collect(),
        ));
    }
    if mask & KIX != 0 {
        shapes.push((
            Kind::Royal { framed: false },
            (7..=18).map(|c| 4 * c).collect(),
        ));
    }
    let mut free = Vec::new();
    for (format, bars) in [
        (AUSTRALIA_POST, &[37, 52, 67][..]),
        (JAPAN_POST, &[67]),
        (INTELLIGENT_MAIL, &[65]),
        (MAILMARK, &[66, 78]),
    ] {
        if mask & format != 0 {
            free.extend(bars);
        }
    }
    free.sort_unstable();
    free.dedup();
    if !free.is_empty() {
        shapes.push((Kind::Free, free));
    }
    shapes
}

/// The rows of bars of the symbols in a frame that `readable` accepts.
pub(crate) fn read(
    gray: &[u8],
    size: [usize; 2],
    mask: u64,
    readable: impl Fn(&Row) -> bool,
) -> Vec<Row> {
    let frames = Frame::copies(gray, size);
    let shapes = shapes(mask);
    let mut rows = Vec::new();
    for band in bands::find(&frames) {
        // Short bars of two kinds reach one side only, which may lie above.
        let whole = band.whole();
        let read = [(band, false), (whole, true), (whole.turned(), true)]
            .into_iter()
            .find_map(|(band, two)| {
                let starts = starts::find(&frames[0], &band, &shapes, two);
                fit::row(&frames[0], band, &starts).filter(|row| readable(row))
            });
        rows.extend(read);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::four_state::{Bar, testing::render_on_paper};

    #[test]
    fn even_stripes_and_flat_frames_hold_no_symbols() {
        let size = [240, 120];
        let stripes = |light: u8| -> Vec<u8> {
            let inside = |x: usize, y: usize| (40..200).contains(&x) && (50..64).contains(&y);
            let pixel = |i: usize| {
                let (x, y) = (i % size[0], i / size[0]);
                if inside(x, y) && x % 4 < 2 {
                    light
                } else {
                    230
                }
            };
            (0..size[0] * size[1]).map(pixel).collect()
        };
        for light in [40, 230] {
            assert!(read(&stripes(light), size, u64::MAX, |_| true).is_empty());
        }
    }

    #[test]
    fn scales_hold_no_symbols() {
        // Every second or fifth tick is longer, which no digit is made of.
        for every in [2, 5] {
            let tick = |i: usize| Bar::new(i.is_multiple_of(every), true);
            let ticks: Vec<Bar> = (0..52).map(tick).collect();
            for (module, degrees, blur) in [(1.25, 0., 1), (1.5, 10., 2), (3., 5., 2)] {
                let (gray, width, height) = render_on_paper(&ticks, module, degrees, blur);
                let rows = read(&gray, [width, height], POSTNET | PLANET, |_| true);
                assert!(rows.is_empty(), "every {every} module {module}");
            }
        }
    }

    #[test]
    fn small_symbols_read_at_any_angle() {
        let bars: Vec<Bar> = (0..67_usize)
            .map(|i| Bar::new(i * i % 11 < 5, i * i % 5 < 2))
            .collect();
        for step in -5_i16..=5 {
            for blur in [1, 2] {
                let degrees = 1.4 * f32::from(step);
                let (gray, width, height) = render_on_paper(&bars, 1.6, degrees, blur);
                let same = |row: &Row| row.bars == bars || row.rotated().bars == bars;
                let rows = read(&gray, [width, height], AUSTRALIA_POST, same);
                assert!(!rows.is_empty(), "{degrees} degrees, blur {blur}");
            }
        }
    }
}
