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
use crate::multiformat::numeric::{f32_usize, f64_f32, usize_f32, usize_f64};
use bands::{Band, Frame};
use fit::Kind;
use std::borrow::Cow;
use std::ops::RangeInclusive;

/// A kind of symbols and the numbers of bars that they can have.
type Shape = (Kind, Vec<usize>);

/// The shapes of the formats in `mask`: free bars get one for each number of bars.
fn shapes(mask: u64) -> Vec<Shape> {
    let characters = |edges: usize, count: RangeInclusive<usize>| -> Vec<usize> {
        count.map(|c| 4 * c + edges).collect()
    };
    let shapes = [
        (POSTNET, Kind::Two { tall: 2 }, vec![32, 52, 62]),
        (PLANET, Kind::Two { tall: 3 }, vec![62, 72]),
        // The shortest postcodes and a check character.
        (RM4SCC, Kind::Royal { framed: true }, characters(2, 6..=21)),
        (KIX, Kind::Royal { framed: false }, characters(0, 7..=18)),
        (AUSTRALIA_POST, Kind::Free, vec![37]),
        (AUSTRALIA_POST, Kind::Free, vec![52]),
        (INTELLIGENT_MAIL, Kind::Free, vec![65]),
        (MAILMARK, Kind::Free, vec![66]),
        (AUSTRALIA_POST | JAPAN_POST, Kind::Free, vec![67]),
        (MAILMARK, Kind::Free, vec![78]),
    ];
    let shapes = shapes.into_iter().filter(|shape| mask & shape.0 != 0);
    shapes.map(|(_, kind, bars)| (kind, bars)).collect()
}

/// What is tried in a whole frame, and in a box around light bars or the edge of a shadow: the
/// strongest pieces of bands, the most evenly striped bands that may also be symbols seen at an
/// angle, and the ways to lay the bars of a shape into a band that are worth a fit.
const WHOLE: [usize; 3] = [30, 6, 4];
const BOX: [usize; 3] = [4, 1, 1];

/// Light pieces of each copy of a frame that may be bars.
const LIGHT_PIECES: usize = 4;

/// Height in pixels up to which bars are read from gray levels, as higher ones stand apart.
const HIGHEST: f32 = 45.;

/// How a row was looked for: in the picture as it is, as a symbol seen at an angle, or with the
/// steps in the light gone.
#[derive(Clone, Copy)]
pub(crate) enum Look {
    Plain,
    Slanted,
    Levelled,
}

/// The rows of dark bars of the symbols in a frame that `readable` accepts, or if it is a `whole`
/// one without any, boxes around what may be light bars: left, top, right and bottom.
pub(crate) fn read(
    gray: &[u8],
    size: [usize; 2],
    mask: u64,
    whole: bool,
    readable: impl Fn(&Row, Look) -> bool,
) -> (Vec<Row>, Vec<[usize; 4]>) {
    let light = Cow::Borrowed(&gray[..size[0] * size[1]]);
    let frames = Frame::copies(light, size);
    let ([most, slanted, ways], light) = if whole {
        (WHOLE, LIGHT_PIECES)
    } else {
        (BOX, 0)
    };
    let [dark, light] = bands::pieces(&frames, [most, light]);
    let mut bands = bands::bands(&frames, &dark, HIGHEST);
    let frame = &frames[0];
    let wanted = shapes(mask);
    if !whole {
        bands.retain(|band| starts::may_hold(frame, band, &wanted));
    }
    let read = |band, slanted, look| {
        row(frame, band, &wanted, slanted, ways, |row| {
            readable(row, look)
        })
    };
    let rows = bands.iter();
    let mut found: Vec<Row> = rows
        .filter_map(|&band| read(band, false, Look::Plain))
        .collect();
    if found.is_empty() {
        // A second look, as symbols seen at an angle.
        let rows = evenest(frame, bands).take(slanted);
        found.extend(rows.filter_map(|band| read(band, true, Look::Slanted)));
        // Bars that a shadow crosses, in even light. That hides what covers the end of a
        // symbol, and KIX has no check that would tell.
        let mask = mask & !KIX;
        if found.is_empty() && mask != 0 {
            found.extend(level_row(&frames, &dark, &shapes(mask), |row| {
                readable(row, Look::Levelled)
            }));
        }
    }
    let boxes = if whole && found.is_empty() {
        light_boxes(&frames, &light, &wanted)
    } else {
        Vec::new()
    };
    (found, boxes)
}

/// The bands, the most evenly striped first.
fn evenest(frame: &Frame<'_>, bands: Vec<Band>) -> impl Iterator<Item = Band> {
    let even = |band: Band| (starts::evenness(frame, &band.piece()), band);
    let mut rated: Vec<(f32, Band)> = bands.into_iter().map(even).collect();
    rated.sort_by(|a, b| b.0.total_cmp(&a.0));
    rated.into_iter().map(|(_, band)| band)
}

/// The bars of one of the `shapes` in a band that `readable` accepts, after a fit of the `most`
/// best ways to lay each of them, `slanted` as they lie if they are seen at an angle.
fn row(
    frame: &Frame<'_>,
    band: Band,
    shapes: &[Shape],
    slanted: bool,
    most: usize,
    readable: impl Fn(&Row) -> bool,
) -> Option<Row> {
    starts::find(frame, band, shapes, slanted, most)
        .find_map(|(band, starts)| fit::row(frame, band, &starts).filter(&readable))
}

/// The row that `readable` accepts around the most evenly striped of the `pieces` with uneven
/// light, once it is even.
fn level_row(
    frames: &[Frame<'_>],
    pieces: &[(usize, Piece)],
    shapes: &[Shape],
    readable: impl Fn(&Row) -> bool,
) -> Option<Row> {
    let [frame, half, ..] = frames else {
        return None;
    };
    let gains = level::Gains::new(half);
    let whole = pieces
        .iter()
        .map(|&(k, piece)| piece.scaled(usize_f64(1 << k)));
    let lines = whole.map(|piece| (piece, line(&piece)));
    // The piece may end at the edge of the shadow.
    let uneven = lines.filter(|(_, (along, [length, height]))| {
        gains.differ(*along, [2. * (length + height), *height])
    });
    let rated = uneven.map(|(piece, line)| (starts::evenness(frame, &piece), line));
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
    let [most, _, ways] = BOX;
    let [pieces, _] = bands::pieces(&copies, [most, 0]);
    let mut bands = bands::bands(&copies, &pieces, HIGHEST);
    bands.retain(|band| {
        let centre = shifted(band.centre);
        let length = band.length + 2. * band.height;
        gains.differ((centre, band.axis), [length, band.height])
    });
    let frame = &copies[0];
    let band = evenest(frame, bands).next()?;
    let placed = |row: &Row| Row {
        polygon: row.polygon.map(shifted),
        ..row.clone()
    };
    // One way each: more of them also read more symbols wrongly whose end is covered.
    let read = |slanted| {
        row(frame, band, shapes, slanted, ways, |row| {
            readable(&placed(row))
        })
    };
    let found = [false, true].into_iter().find_map(read)?;
    Some(placed(&found))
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

/// Boxes around light bars, with room for the ends of the symbols: around the bands that the
/// `pieces` belong to where they look like bars, and as uneven light hides the ends of a band,
/// around evenly striped pieces.
fn light_boxes(
    frames: &[Frame<'_>],
    pieces: &[(usize, Piece)],
    shapes: &[Shape],
) -> Vec<[usize; 4]> {
    /// Boxes, the least evenness, and lengths of a symbol in heights.
    const BOXES: usize = 2;
    const EVEN: f32 = 0.5;
    const LONGEST: f64 = 40.;
    let inverted: Vec<Frame> = frames.iter().map(Frame::inverted).collect();
    let frame = &inverted[0];
    let bands = bands::bands(&inverted, pieces, 2. * HIGHEST).into_iter();
    let bars = bands.filter(|band| starts::may_hold(frame, band, shapes));
    let whole = pieces
        .iter()
        .map(|&(k, piece)| piece.scaled(usize_f64(1 << k)));
    let striped = whole.filter(|piece| {
        piece.length < LONGEST * piece.width
            && starts::evenness(frame, piece) > EVEN
            && starts::stands_out(frame, piece)
    });
    let area = |[left, top, right, bottom]: [usize; 4]| (right - left) * (bottom - top);
    let mut boxes: Vec<[usize; 4]> = Vec::new();
    for piece in bars.map(|band| band.piece()).chain(striped) {
        let (along, [length, width]) = line(&piece);
        let next = around(frame, along, [length / 2. + 6. * width, 2. * width]);
        let joined = |b: &[usize; 4]| {
            let [left, top] = [0, 1].map(|k| next[k].min(b[k]));
            let [right, bottom] = [2, 3].map(|k| next[k].max(b[k]));
            [left, top, right, bottom]
        };
        // Pieces of one symbol share a box.
        let near = |b: &&mut [usize; 4]| area(joined(b)) <= area(**b) + area(next);
        if let Some(b) = boxes.iter_mut().find(near) {
            *b = joined(b);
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
                read(&stripes(light), size, u64::MAX, true, |_, _| true)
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
                let rows = read(&gray, [width, height], POSTNET | PLANET, true, |_, _| true).0;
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
        let (rows, _) = read(gray, [width, width], AUSTRALIA_POST, true, same);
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
        let boxes = |gray: &[u8]| read(gray, [width, height], KIX, true, |_, _| false).1;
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
