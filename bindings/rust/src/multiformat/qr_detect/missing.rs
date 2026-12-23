//! QR symbols that show only one or two of their finder patterns.
//!
//! The frame of a finder pattern gives the size and slant of the modules around it (see
//! [`super::surface`]). Two finders of one symbol so place its whole grid, up to the
//! corner that is missing; one finder beside intact version information (version 7 and
//! up) places it alone. This only proposes grids; the QR payload and error correction
//! validate them.
//! Version bit placement/BCH polynomial verified against Nayuki's MIT encoder:
//! <https://github.com/nayuki/QR-Code-generator/blob/master/rust/src/lib.rs>
use super::surface::{self, Found, Frame, Read, WORK};
use super::{Finder, Framed, Grid, View, add_region, claimed, micro::inside, outline, sizes};
use crate::multiformat::numeric::{f32_i32, usize_f32};
use crate::multiformat::regions::Regions;

/// The smallest version with version information.
const FIRST_VERSION: usize = 7;

/// The version information of the versions from [`FIRST_VERSION`] on.
const WORDS: [u32; 34] = {
    let mut words = [0; 34];
    let mut version = 7_u32;
    while version <= 40 {
        let mut remainder = version << 12;
        let mut bit = 18;
        while bit > 12 {
            bit -= 1;
            if remainder & (1 << bit) != 0 {
                remainder ^= 0x1f25 << (bit - 12);
            }
        }
        words[version as usize - 7] = (version << 12) | remainder;
        version += 1;
    }
    words
};

/// Finders of a threshold image that pairs are formed from, the cleanest first.
const PAIRED: usize = 12;

/// The symbols of `view` that show one or two of the finders `found`, each with the support
/// of its finders, and whether the work limit ended the search. The finders `used` belong to
/// symbols that are read, and those `unread` to symbols whose surface did not decode, which
/// get no second one. Adds to `unread` and to `work`.
pub(super) fn recover(
    view: &View<'_>,
    found: &Framed,
    regions: &mut Regions,
    used: &[Finder],
    unread: &mut Vec<Finder>,
    work: &mut usize,
) -> (Vec<(Read, usize)>, bool) {
    let mut reads: Vec<(Read, usize)> = Vec::new();
    let mut whole: Vec<(&Finder, Frame)> = (0..found.finders.len())
        .map(|i| (i, &found.finders[i]))
        .filter(|(_, finder)| !claimed(finder, used))
        .filter_map(|(i, finder)| Some((finder, found.frame(view, i)?)))
        .collect();
    whole.sort_by_key(|(finder, frame)| (frame.errors, std::cmp::Reverse(finder.support)));
    let read_already = |reads: &[(Read, usize)], finder: &Finder| {
        reads
            .iter()
            .any(|((_, polygon), _)| inside(polygon, finder.x, finder.y))
    };
    for (finder, frame) in &whole {
        if *work < WORK
            && !claimed(finder, unread)
            && !read_already(&reads, finder)
            && let Some(read) = alone(view, frame, work)
        {
            reads.push((read, finder.support));
        }
    }
    whole.retain(|(finder, _)| finder.support >= 2);
    whole.truncate(PAIRED);
    // The flat grids of all pairs cost less than the surfaces of one.
    for bent in [false, true] {
        for (at, (finder, frame)) in whole.iter().enumerate() {
            for (other, second) in &whole[at + 1..] {
                if *work >= WORK {
                    return (reads, true);
                }
                let done = |finder: &Finder| {
                    read_already(&reads, finder) || bent && claimed(finder, unread)
                };
                if !done(finder)
                    && !done(other)
                    && let Some(pair) = Pair::of(frame, second)
                {
                    let support = finder.support.min(other.support);
                    let read = if bent {
                        let found = pair.surface(view, work);
                        if matches!(found, Found::Unread) {
                            unread.extend([finder, other].map(|&finder| finder.clone()));
                        }
                        found.read()
                    } else {
                        pair.flat(view, regions, support)
                    };
                    reads.extend(read.map(|read| (read, support)));
                }
            }
        }
    }
    (reads, false)
}

/// The symbol of a finder beside intact version information.
fn alone(view: &View<'_>, frame: &Frame, work: &mut usize) -> Option<Read> {
    let [a, b] = frame.axes;
    let back = |v: [f32; 2]| v.map(|c| -c);
    [(a, b), (b, a)]
        .into_iter()
        .flat_map(|(x, y)| [(x, y), (back(x), y), (x, back(y)), (back(x), back(y))])
        .find_map(|(x, y)| {
            // Bit i lies at column i % 3 - 7 and row i / 3 - 3 from the centre of the
            // top-right finder; the copy at the bottom-left one is its transpose.
            let read = (0..18_u8).try_fold(0, |read, bit| {
                let (along, across) = (f32::from(bit % 3) - 7., f32::from(bit / 3) - 3.);
                let p = [0, 1].map(|i| frame.centre[i] + along * x[i] + across * y[i]);
                Some(read | u32::from(view.pixel(p)?) << bit)
            })?;
            let version = FIRST_VERSION + WORDS.iter().position(|&word| word == read)?;
            let corners = [None, Some(frame.along(x, y)), None];
            surface::recover(view, 17 + 4 * version, &corners, work).read()
        })
}

/// Two finders on a side or on the diagonal of a possible symbol.
struct Pair {
    /// The version their distance suggests.
    version: i32,
    /// The ways the symbol can lie; [`View::read`] tries the mirrored ones.
    placings: Vec<Placing>,
}
/// The top-left, top-right and bottom-left finders and the directions of the axes.
struct Placing {
    corners: [Option<Frame>; 3],
    axes: [[f32; 2]; 2],
}
impl Pair {
    fn of(a: &Frame, b: &Frame) -> Option<Self> {
        let b = &b.along(a.axes[0], a.axes[1]);
        // The way from one to the other in modules, along their mean axes.
        let [x, y] = [0, 1].map(|k| [0, 1].map(|i| f32::midpoint(a.axes[k][i], b.axes[k][i])));
        let way = [0, 1].map(|i| b.centre[i] - a.centre[i]);
        let area = x[0] * y[1] - x[1] * y[0];
        let across = (way[0] * y[1] - way[1] * y[0]) / area;
        let down = (x[0] * way[1] - x[1] * way[0]) / area;
        let toward = |v: [f32; 2], by: f32| v.map(|c| c * by.signum());
        let back = |v: [f32; 2]| v.map(|c| -c);
        let (x, y) = (toward(x, across), toward(y, down));
        let (short, long, to, side) = if across.abs() < down.abs() {
            (across.abs(), down.abs(), y, x)
        } else {
            (down.abs(), across.abs(), x, y)
        };
        let placing = |corners: [Option<&Frame>; 3], ex, ey| Placing {
            corners: corners.map(|frame| frame.map(|frame| frame.along(ex, ey))),
            axes: [ex, ey],
        };
        let (span, placings) = if short < long * 0.3 {
            let placings = [side, back(side)].into_iter().flat_map(|side| {
                [
                    placing([Some(a), Some(b), None], to, side),
                    placing([Some(b), Some(a), None], back(to), side),
                ]
            });
            (long, placings.collect())
        } else if short > long * 0.6 {
            let corners = [None, Some(a), Some(b)];
            let placings = vec![placing(corners, back(x), y), placing(corners, back(y), x)];
            (f32::midpoint(short, long), placings)
        } else {
            return None;
        };
        (span >= 10.).then(|| Self {
            version: f32_i32(((span + 7. - 17.) / 4.).round()),
            placings,
        })
    }
    /// Reads the symbol as a flat square through the two centres.
    fn flat(&self, view: &View<'_>, regions: &mut Regions, support: usize) -> Option<Read> {
        sizes(self.version).find_map(|n| {
            self.placings.iter().find_map(|placing| {
                let ([tl, x, y], span) = (placing.square()?, usize_f32(n) - 7.);
                let at = |u: f32, v: f32| {
                    [0, 1].map(|i| tl[i] + ((u - 3.5) * x[i] + (v - 3.5) * y[i]) / span)
                };
                match view.read(n, at) {
                    Grid::Read(read) => Some((read, outline(n, at))),
                    Grid::Unread { bits, .. } => {
                        add_region(regions, &bits, n, outline(n, at), support);
                        None
                    }
                    Grid::Empty => None,
                }
            })
        })
    }
    /// Reads the symbol on the surface through the two frames.
    fn surface(&self, view: &View<'_>, work: &mut usize) -> Found {
        for n in sizes(self.version) {
            let mut unread = false;
            for placing in &self.placings {
                match surface::recover(view, n, &placing.corners, work) {
                    Found::Nothing => {}
                    Found::Unread => unread = true,
                    read @ Found::Read(_) => return read,
                }
            }
            if unread {
                return Found::Unread;
            }
        }
        Found::Nothing
    }
}
impl Placing {
    /// The centre of the top-left finder and the ways from it to the other two, if the
    /// symbol is square.
    fn square(&self) -> Option<[[f32; 2]; 3]> {
        // The quarter turn of `v` that points along `axis`.
        let turned = |v: [f32; 2], axis: [f32; 2]| {
            let turn = [-v[1], v[0]];
            let sign = (turn[0] * axis[0] + turn[1] * axis[1]).signum();
            turn.map(|c| c * sign)
        };
        let [tl, tr, bl] = self.corners.map(|frame| frame.map(|frame| frame.centre));
        let tr = tr?;
        Some(if let Some(tl) = tl {
            let x = [0, 1].map(|i| tr[i] - tl[i]);
            [tl, x, turned(x, self.axes[1])]
        } else {
            let bl = bl?;
            let way = [0, 1].map(|i| bl[i] - tr[i]);
            let across = turned(way, [0, 1].map(|i| self.axes[0][i] + self.axes[1][i]));
            let x = [0, 1].map(|i| f32::midpoint(across[i], -way[i]));
            let y = [0, 1].map(|i| f32::midpoint(across[i], way[i]));
            [[0, 1].map(|i| tr[i] - x[i]), x, y]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Pair, WORDS, WORK, recover};
    use crate::multiformat::binarization::Images;
    use crate::multiformat::numeric::usize_f32;
    use crate::multiformat::qr_detect::surface::tests::{TEXT, draw, medium_reads};
    use crate::multiformat::qr_detect::{Framed, View};
    use crate::multiformat::regions::Regions;

    #[test]
    fn version_information_matches_the_standard() {
        assert_eq!([WORDS[0], WORDS[1], WORDS[33]], [0x07c94, 0x085bc, 0x28c69]);
    }

    const ORIENTATIONS: [[bool; 2]; 4] = [[false; 2], [true, false], [false, true], [true; 2]];

    /// The place in the symbol that shows at `u`, `v`, if it does not lie in one of the
    /// `covered` corners, given as whether they are at the right and at the bottom.
    fn seen(covered: &[[bool; 2]], [u, v]: [f32; 2], upside_down: bool) -> [f32; 2] {
        let [u, v] = if upside_down {
            [45. - u, 45. - v]
        } else {
            [u, v]
        };
        let near = |m: f32, far: bool| if far { m >= 37. } else { m < 8. };
        let mut covered = covered.iter();
        if covered.any(|&[right, low]| near(u, right) && near(v, low)) {
            [-1.; 2]
        } else {
            [u, v]
        }
    }

    #[test]
    fn symbols_with_one_or_two_finders_read() {
        let [top_left, top_right, bottom_left] = [[false, false], [true, false], [false, true]];
        for covered in [
            vec![top_left],
            vec![top_right],
            vec![bottom_left],
            vec![top_left, bottom_left],
            vec![top_left, top_right],
        ] {
            for [mirror, upside_down] in ORIENTATIONS {
                let (gray, size) = draw(|u, v| seen(&covered, [u, v], upside_down), mirror);
                let case = format!("{covered:?} mirror {mirror} upside down {upside_down}");
                assert_eq!(medium_reads(&gray, size), [TEXT], "{case}");
            }
        }
    }

    #[test]
    fn one_finder_reads_a_tilted_symbol() {
        // Turned by 15 degrees about its upright axis, seen from three times its size.
        let (sin, cos) = 15_f32.to_radians().sin_cos();
        let tilt = |u: f32, v: f32| {
            let across = (u - 22.5) / (cos - (u - 22.5) * sin / 135.);
            let scale = 1. + across * sin / 135.;
            [across + 22.5, (v - 22.5) * scale + 22.5]
        };
        for covered in [
            [[false, false], [false, true]],
            [[false, false], [true, false]],
        ] {
            for [mirror, upside_down] in ORIENTATIONS {
                let source = |u, v| seen(&covered, tilt(u, v), upside_down);
                let (gray, size) = draw(source, mirror);
                let case = format!("{covered:?} mirror {mirror} upside down {upside_down}");
                assert_eq!(medium_reads(&gray, size), [TEXT], "{case}");
            }
        }
    }

    #[test]
    fn pairs_read_on_the_surface_through_their_frames() {
        // Around a pole: a cylinder that shows the symbol over 40 degrees.
        let round = |u: f32| {
            let across = (u / 22.5 - 1.) * 20_f32.to_radians().sin();
            22.5 * (1. + across.clamp(-1., 1.).asin().to_degrees() / 20.)
        };
        for covered in [[false, false], [true, false], [false, true]] {
            for [mirror, upside_down] in ORIENTATIONS {
                let source = |u, v| seen(&[covered], [round(u), v], upside_down);
                let (gray, size) = draw(source, mirror);
                let mut images = Images::new(&gray, size, size);
                let found = Framed::new(images.finders(0).0.clone());
                let view = View {
                    image: images.get(0),
                    gray: &gray,
                    size: [size, size],
                };
                let frames: Vec<_> = (0..found.finders.len())
                    .filter_map(|i| found.frame(&view, i))
                    .filter(|frame| frame.errors < 3)
                    .collect();
                assert_eq!(frames.len(), 2);
                let pair = Pair::of(&frames[0], &frames[1]).unwrap();
                let case = format!("{covered:?} mirror {mirror} upside down {upside_down}");
                assert!(pair.surface(&view, &mut 0).read().is_some(), "{case}");
            }
        }
    }

    #[test]
    fn finders_of_no_symbol_spend_bounded_work() {
        // Sixteen finder patterns in rows and columns.
        let size = 480;
        let gray: Vec<u8> = (0..size * size)
            .map(|i| {
                let [x, y] = [i % size, i / size].map(|v: usize| (v % 120).abs_diff(60) / 4);
                let ring = usize_f32(x.max(y));
                if ring < 2. || (3. ..4.).contains(&ring) {
                    30
                } else {
                    220
                }
            })
            .collect();
        let mut images = Images::new(&gray, size, size);
        let found = Framed::new(images.finders(0).0.clone());
        assert_eq!(found.finders.len(), 16);
        let view = View {
            image: images.get(0),
            gray: &gray,
            size: [size, size],
        };
        let regions = &mut Regions::default();
        for (mut work, ends) in [(0, false), (WORK - 1, true)] {
            let (reads, limited) = recover(&view, &found, regions, &[], &mut Vec::new(), &mut work);
            assert!(reads.is_empty());
            assert_eq!(limited, ends, "{work}");
        }
    }

    #[test]
    fn a_symbol_that_does_not_decode_costs_its_work_once() {
        // The data in the middle is transposed; the lower left finder is covered.
        let source = |u: f32, v: f32| {
            let middle = 9_f32..36.;
            if middle.contains(&u) && middle.contains(&v) {
                [v, u]
            } else {
                seen(&[[false, true]], [u, v], false)
            }
        };
        let (gray, size) = draw(source, false);
        let mut images = Images::new(&gray, size, size);
        let found = Framed::new(images.finders(0).0.clone());
        let view = View {
            image: images.get(0),
            gray: &gray,
            size: [size, size],
        };
        let (regions, mut unread) = (&mut Regions::default(), Vec::new());
        for again in [false, true] {
            let mut work = 0;
            let (reads, _) = recover(&view, &found, regions, &[], &mut unread, &mut work);
            assert!(reads.is_empty());
            assert_eq!(work == 0, again, "{work}");
        }
    }
}
