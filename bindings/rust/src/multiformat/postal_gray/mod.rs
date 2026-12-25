//! Postal symbols read from gray levels where their bars are too narrow or blurred to
//! stand apart: long dark bands are found, bars are laid into them in every way, and the
//! best ways are fitted as whole symbols.
mod bands;
mod fit;
mod starts;

use crate::multiformat::formats::{
    AUSTRALIA_POST, INTELLIGENT_MAIL, JAPAN_POST, KIX, MAILMARK, PLANET, POSTNET, RM4SCC,
};
use crate::multiformat::four_state::{Piece, Row};
use crate::multiformat::numeric::{f32_usize, f64_f32};
use bands::{Band, Frame};
use fit::Kind;
use std::borrow::Cow;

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

/// The strongest bands searched in a frame, and in a box around light bars.
pub(crate) const BANDS: [usize; 2] = [bands::PIECES, 4];

/// The bands that are also tried as symbols seen at an angle.
const SLANTED: usize = 4;

/// The rows of dark bars of the symbols in a frame that `readable` accepts, and boxes
/// around what may be rows of light bars: left, top, right and bottom.
pub(crate) fn read(
    gray: &[u8],
    size: [usize; 2],
    mask: u64,
    most: usize,
    readable: impl Fn(&Row) -> bool,
) -> (Vec<Row>, Vec<[usize; 4]>) {
    let light = Cow::Borrowed(&gray[..size[0] * size[1]]);
    let frames = Frame::copies(light, size);
    let (bands, light) = bands::find(&frames, most);
    let frame = &frames[0];
    let whole = shapes(mask);
    let plain = |band, two| fit(frame, band, &whole, two).filter(|row| readable(row));
    let rows = bands.iter().filter_map(|&band| row(band, plain));
    let mut found: Vec<Row> = rows.collect();
    if found.is_empty() {
        // A second look at the most evenly striped, as symbols seen at an angle.
        let even = |band: Band| (starts::evenness(frame, &band.piece())[1], band);
        let mut rated: Vec<(f32, Band)> = bands.into_iter().map(even).collect();
        rated.sort_by(|a, b| b.0.total_cmp(&a.0));
        let slanted = |band, two| plain(starts::slanted(frame, &band, &whole, two)?, two);
        let rows = rated.into_iter().take(SLANTED);
        found = rows.filter_map(|(_, band)| row(band, slanted)).collect();
    }
    (found, light_boxes(frame, &light))
}

/// The bars of one of the `shapes` in a band.
fn fit(frame: &Frame<'_>, band: Band, shapes: &[(Kind, Vec<usize>)], two: bool) -> Option<Row> {
    let starts = starts::find(frame, &band, shapes, two);
    fit::row(frame, band, &starts)
}

/// The centre and the axis of a piece, and its length and width.
fn line(piece: &Piece) -> (([f32; 2], [f32; 2]), [f32; 2]) {
    let [centre, axis] = [piece.centre, piece.axis].map(|p| p.map(f64_f32));
    ((centre, axis), [piece.length, piece.width].map(f64_f32))
}

/// The box around what reaches so far along and across an axis: left, top, right and bottom.
fn around(
    frame: &Frame<'_>,
    (centre, axis): ([f32; 2], [f32; 2]),
    [along, over]: [f32; 2],
) -> [usize; 4] {
    let [x, y] = axis.map(f32::abs);
    let reach = [along * x + over * y, along * y + over * x];
    let from = |k: usize| f32_usize((centre[k] - reach[k]).max(0.));
    let to = |k: usize, side: usize| f32_usize(centre[k] + reach[k]).min(side);
    [from(0), from(1), to(0, frame.width), to(1, frame.height)]
}

/// What `read` finds in a band, for two kinds of bars or for four.
fn row(band: Band, read: impl Fn(Band, bool) -> Option<Row>) -> Option<Row> {
    // Short bars of two kinds reach one side only, which may lie above.
    let whole = band.whole();
    [(band, false), (whole, true), (whole.turned(), true)]
        .into_iter()
        .find_map(|(band, two)| read(band, two))
}

/// Boxes around the most evenly striped of the light `pieces`, with room for the ends of the
/// symbols.
fn light_boxes(frame: &Frame<'_>, pieces: &[Piece]) -> Vec<[usize; 4]> {
    /// Boxes, and the least evenness.
    const BOXES: usize = 2;
    const EVEN: f32 = 0.5;
    let even = pieces
        .iter()
        .map(|piece| (starts::evenness(frame, piece)[0], piece));
    let mut even: Vec<_> = even.filter(|(even, _)| *even > EVEN).collect();
    even.sort_by(|a, b| b.0.total_cmp(&a.0));
    let bounds = |(_, piece): (f32, &Piece)| {
        let (along, [length, width]) = line(piece);
        around(frame, along, [length / 2. + 6. * width, 2. * width])
    };
    // Several pieces of one symbol share a box.
    let mut boxes: Vec<[usize; 4]> = Vec::new();
    for [left, top, right, bottom] in even.into_iter().map(bounds) {
        let area = |[left, top, right, bottom]: [usize; 4]| {
            right.saturating_sub(left) * bottom.saturating_sub(top)
        };
        let next = [left, top, right, bottom];
        let shared = |b: [usize; 4]| {
            let common = [
                left.max(b[0]),
                top.max(b[1]),
                right.min(b[2]),
                bottom.min(b[3]),
            ];
            10 * area(common) > 3 * area(b).min(area(next))
        };
        if let Some(b) = boxes.iter_mut().find(|b| shared(**b)) {
            *b = [
                left.min(b[0]),
                top.min(b[1]),
                right.max(b[2]),
                bottom.max(b[3]),
            ];
        } else if boxes.len() < BOXES {
            boxes.push(next);
        }
    }
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::four_state::{Bar, testing::render_on_paper};
    use crate::multiformat::numeric::usize_f32;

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
            assert!(
                read(&stripes(light), size, u64::MAX, bands::PIECES, |_| true)
                    .0
                    .is_empty()
            );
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
                let rows = read(
                    &gray,
                    [width, height],
                    POSTNET | PLANET,
                    bands::PIECES,
                    |_| true,
                )
                .0;
                assert!(rows.is_empty(), "every {every} module {module}");
            }
        }
    }

    /// A symbol without any groups.
    fn symbol() -> Vec<Bar> {
        let bar = |i: usize| Bar::new(i * i % 11 < 5, i * i % 5 < 2);
        (0..67).map(bar).collect()
    }

    /// Whether `bars` are read from a square picture.
    fn reads(gray: &[u8], width: usize, bars: &[Bar]) -> bool {
        let same = |row: &Row| row.bars == bars || row.rotated().bars == bars;
        let (rows, _) = read(gray, [width, width], AUSTRALIA_POST, bands::PIECES, same);
        !rows.is_empty()
    }

    #[test]
    fn symbols_seen_at_an_angle_read() {
        // The end is a fifth farther away than the start.
        let bars = symbol();
        let (flat, width, _) = render_on_paper(&bars, 2.4, 0., 2);
        let middle = usize_f32(width / 2);
        let pixel = |i: usize| {
            let [x, y] = [i % width, i / width].map(|p| (usize_f32(p) - middle) / middle);
            let near = 1. - 0.18 * x;
            let [u, v] = [x / near, y / near].map(|p| middle + p * middle);
            let inside = |p: f32| p >= 0. && p < usize_f32(width);
            if inside(u) && inside(v) {
                flat[f32_usize(v) * width + f32_usize(u)]
            } else {
                230
            }
        };
        let gray: Vec<u8> = (0..width * width).map(pixel).collect();
        assert!(reads(&gray, width, &bars));
    }

    #[test]
    fn small_symbols_read_at_any_angle() {
        let bars = symbol();
        for step in -5_i16..=5 {
            for blur in [1, 2] {
                let degrees = 1.4 * f32::from(step);
                let (gray, width, _) = render_on_paper(&bars, 1.6, degrees, blur);
                assert!(reads(&gray, width, &bars), "{degrees} degrees, blur {blur}");
            }
        }
    }

    #[test]
    fn boxes_hold_light_bars_and_no_plain_stripes() {
        let bars = [Bar::Full, Bar::Tracker, Bar::Ascender, Bar::Descender].repeat(16);
        let (gray, width, height) = render_on_paper(&bars, 2., 10., 1);
        let light: Vec<u8> = gray.iter().map(|g| 255 - g).collect();
        let boxes = |gray: &[u8]| read(gray, [width, height], KIX, bands::PIECES, |_| false).1;
        let none: Vec<[usize; 4]> = Vec::new();
        assert_eq!(boxes(&gray), none);
        let found = boxes(&light);
        assert_ne!(found, none);
        // Every one goes beyond both ends of the symbol, 64 bars 4 pixels apart.
        for [left, _, right, _] in found {
            assert!(left + 126 < width / 2 && width / 2 + 126 < right);
        }
        let stripe = |i: usize| {
            let far = (i / width).abs_diff(height / 2) > 6 || (i % width).abs_diff(width / 2) > 130;
            if far { 25 } else { 225 }
        };
        let stripe: Vec<u8> = (0..width * height).map(stripe).collect();
        assert_eq!(boxes(&stripe), none);
    }
}
