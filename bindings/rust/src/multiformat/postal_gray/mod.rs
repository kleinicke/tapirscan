//! Postal symbols read from gray levels where their bars are too narrow or blurred to
//! stand apart: long dark bands are found, bars are laid into them in every way, and the
//! best ways are fitted as whole symbols.
mod bands;
mod fit;
mod level;
mod starts;

use crate::multiformat::formats::{
    AUSTRALIA_POST, INTELLIGENT_MAIL, JAPAN_POST, KIX, MAILMARK, PLANET, POSTNET, RM4SCC,
};
use crate::multiformat::four_state::{Piece, Row};
use crate::multiformat::numeric::{f32_usize, f64_f32, usize_f32};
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

/// The strongest bands searched in a frame, and in a box around light bars or a shadow.
pub(crate) const BANDS: [usize; 2] = [bands::PIECES, 4];

/// The most evenly striped bands that are also tried as symbols seen at an angle.
const SLANTED: usize = 4;

/// Ways to lay bars into a band that are worth a fit.
const STARTS: usize = 4;

/// How a row was looked for: in the picture as it is, as a symbol seen at an angle, or with the
/// steps in the light gone.
#[derive(Clone, Copy)]
pub(crate) enum Look {
    Plain,
    Slanted,
    Levelled,
}

/// The rows of dark bars of the symbols in a frame that `readable` accepts, and boxes
/// around what may be rows of light bars: left, top, right and bottom.
pub(crate) fn read(
    gray: &[u8],
    size: [usize; 2],
    mask: u64,
    most: usize,
    readable: impl Fn(&Row, Look) -> bool,
) -> (Vec<Row>, Vec<[usize; 4]>) {
    let light = Cow::Borrowed(&gray[..size[0] * size[1]]);
    let frames = Frame::copies(light, size);
    let (bands, [dark, light]) = bands::find(&frames, [most, bands::LIGHT_PIECES]);
    let frame = &frames[0];
    let whole = shapes(mask);
    let read =
        |band, two, look| fit(frame, band, &whole, two, STARTS).filter(|row| readable(row, look));
    let plain = |band, two| read(band, two, Look::Plain);
    let rows = bands.iter().filter_map(|&band| row(band, plain));
    let mut found: Vec<Row> = rows.collect();
    if found.is_empty() {
        // A second look, as symbols seen at an angle.
        let slanted = |band, two| {
            let band = starts::slanted(frame, &band, &whole, two)?;
            read(band, two, Look::Slanted)
        };
        let rows = evenest(frame, bands).take(SLANTED);
        found = rows.filter_map(|band| row(band, slanted)).collect();
        // Bars that a shadow crosses, in even light. That hides what covers the end of a
        // symbol, and KIX has no check that would tell.
        let mask = mask & !KIX;
        if found.is_empty() && mask != 0 {
            found.extend(level_row(&frames, &dark, &shapes(mask), |row| {
                readable(row, Look::Levelled)
            }));
        }
    }
    (found, light_boxes(frame, &light))
}

/// The bands, the most evenly striped first.
fn evenest(frame: &Frame<'_>, bands: Vec<Band>) -> impl Iterator<Item = Band> {
    let even = |band: Band| (starts::evenness(frame, &band.piece()).one, band);
    let mut rated: Vec<(f32, Band)> = bands.into_iter().map(even).collect();
    rated.sort_by(|a, b| b.0.total_cmp(&a.0));
    rated.into_iter().map(|(_, band)| band)
}

/// The bars of one of the `shapes` in a band, after a fit of the `most` best ways to lay them.
fn fit(
    frame: &Frame<'_>,
    band: Band,
    shapes: &[(Kind, Vec<usize>)],
    two: bool,
    most: usize,
) -> Option<Row> {
    let starts = starts::find(frame, &band, shapes, two, most);
    fit::row(frame, band, &starts)
}

/// The row that `readable` accepts around the most evenly striped of the `pieces` with uneven
/// light, once it is even.
fn level_row(
    frames: &[Frame<'_>],
    pieces: &[Piece],
    shapes: &[(Kind, Vec<usize>)],
    readable: impl Fn(&Row) -> bool,
) -> Option<Row> {
    let [frame, half, ..] = frames else {
        return None;
    };
    let gains = level::Gains::new(half);
    let lines = pieces.iter().map(|piece| (piece, line(piece)));
    // The piece may end at the edge of the shadow.
    let uneven = lines.filter(|(_, (along, [length, height]))| {
        gains.differ(*along, [2. * (length + height), *height])
    });
    let rated = uneven.map(|(piece, line)| (starts::evenness(frame, piece).one, line));
    let best = rated.max_by(|a, b| a.0.total_cmp(&b.0));
    let (_, (along, [length, height])) = best?;
    // The edge of a shadow leaves at least half of a symbol to one of its pieces, and from the
    // middle of a half it is 1.5 times its length to the far end. The rest is paper to search.
    let mut around = around(frame, along, [1.5 * length + 6. * height, 2.5 * height]);
    for side in &mut around[..2] {
        *side -= *side % level::CELL;
    }
    let corner = [around[0], around[1]].map(usize_f32);
    let shifted = |[x, y]: [f32; 2]| [x + corner[0], y + corner[1]];
    let part = gains.level(frame, around);
    let size = [part.width, part.height];
    let copies = Frame::copies(part.light, size);
    let (mut bands, _) = bands::find(&copies, [BANDS[1], 0]);
    bands.retain(|band| {
        let centre = shifted(band.centre);
        let length = band.length + 2. * band.height;
        gains.differ((centre, band.axis), [length, band.height])
    });
    let frame = &copies[0];
    // One fit each keeps the work on bars that cannot be read small.
    let read = |band: Band, two: bool| {
        let slanted = || {
            let band = starts::slanted(frame, &band, shapes, two)?;
            fit(frame, band, shapes, two, 1)
        };
        let row = fit(frame, band, shapes, two, 1).or_else(slanted)?;
        let polygon = row.polygon.map(shifted);
        Some(Row { polygon, ..row }).filter(&readable)
    };
    row(evenest(frame, bands).next()?, read)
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
        .map(|piece| (starts::evenness(frame, piece).both, piece));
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
                read(&stripes(light), size, u64::MAX, bands::PIECES, |_, _| true)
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
                    |_, _| true,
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
        let same = |row: &Row, _| row.bars == bars || row.rotated().bars == bars;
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
    fn symbols_across_the_edge_of_a_shadow_read() {
        let bars = symbol();
        let (mut gray, width, _) = render_on_paper(&bars, 1.6, 0., 1);
        for (i, light) in gray.iter_mut().enumerate() {
            if i % width + i / width / 3 > width * 2 / 3 {
                *light /= 3;
            }
        }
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
        let boxes = |gray: &[u8]| read(gray, [width, height], KIX, bands::PIECES, |_, _| false).1;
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
