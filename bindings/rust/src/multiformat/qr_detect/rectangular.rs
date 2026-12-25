//! rMQR symbols from their one finder: its grid is fitted to the gray levels, the format beside
//! it tells the size, and the timing rows lead along the symbol.
use super::micro_gray::{Known, affine, finder_grid, fixed_modules, quarter_turn, sums};
use super::{map, outer};
use crate::Format;
use crate::multiformat::numeric::{f32_usize, usize_f32 as f};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{Detection, binarization, qr, regions, rmqr, rmqr_tables as tables};
use std::iter;

type Transform = [f32; 8];
/// Upper left, upper right, lower right and lower left.
type Corners = [[f32; 2]; 4];

/// Symbols in a row that may fail to read.
const MAX_ATTEMPTS: usize = 48;
/// Least separation of the modules of a finder before its grid is fitted and after a round.
const SEPARATION: [f32; 2] = [0.5, 2.];
/// Most wrong modules of the format copy beside the finder, and most of these and of the timing
/// above and below it.
const FORMAT_ERRORS: usize = 3;
const HEADER_ERRORS: usize = 5;
/// Columns that are placed together: those with the finder and the format, then the next ones.
const FIRST: usize = 12;
const NEXT: usize = 4;
/// Steps by which the corners of columns move, in modules, and how often each at most.
const STEPS: [f32; 3] = [0.5, 0.25, 0.12];
const MAX_MOVES: usize = 12;
/// Share of the contrast of the first columns that a corner loses for a shift by one module from
/// where the columns before lead.
const STIFFNESS: f32 = 0.05;
/// Least contrast of columns that may leave the way of those before, as a share of that of the
/// first ones: in a second attempt a damaged part does not lead astray.
const CLEAR: [f32; 2] = [0., 0.7];
/// Share of its four neighbours that a module loses in a first and in a second look: blur of
/// about half a module mixes them into it.
const SHARPENING: [f32; 2] = [0., 0.2];
/// Greatest share of wrong ones among the known modules of a symbol that may read, and of one
/// that is there even if it does not.
const READABLE: f32 = 0.25;
const VISIBLE: f32 = 0.125;
/// Columns on both sides whose known modules tell the gray level between dark and light.
const NEAR: usize = 6;

/// Some columns of a symbol and the corners of their picture.
#[derive(Clone, Copy)]
struct Columns {
    from: f32,
    to: f32,
    corners: Corners,
}

impl Columns {
    /// The place in the image of one in modules of a symbol `height` modules high.
    #[inline]
    fn place(&self, height: f32) -> impl Fn([f32; 2]) -> [f32; 2] {
        let ([a, .., d], from) = (self.corners, self.from);
        let [upper, lower] = self.ways();
        move |[x, y]| {
            let (right, down) = (x - from, y / height);
            let along = |axis: usize| {
                let above = a[axis] + right * upper[axis];
                above + down * (d[axis] + right * lower[axis] - above)
            };
            [along(0), along(1)]
        }
    }

    /// The ways of the upper and the lower border along one module.
    #[inline]
    fn ways(&self) -> [[f32; 2]; 2] {
        let ([a, b, c, d], length) = (self.corners, self.to - self.from);
        [[a, b], [d, c]].map(|[a, b]| [0, 1].map(|axis| (b[axis] - a[axis]) / length))
    }

    /// Move the corners together as in `moves`, in `steps` of pixels, as long as the `score`
    /// rises. Returns the best one.
    fn climb(&mut self, moves: &[&[usize]], steps: &[f32], score: impl Fn(&Self) -> f32) -> f32 {
        let mut best = score(self);
        for &step in steps {
            for _ in 0..MAX_MOVES {
                let before = best;
                for corners in moves {
                    for shift in [[step, 0.], [-step, 0.], [0., step], [0., -step]] {
                        let start = self.corners;
                        for &corner in *corners {
                            self.corners[corner][0] += shift[0];
                            self.corners[corner][1] += shift[1];
                        }
                        let new = score(self);
                        if new > best {
                            best = new;
                        } else {
                            self.corners = start;
                        }
                    }
                }
                if best <= before {
                    break;
                }
            }
        }
        best
    }
}

/// The symbols of one format, which have a size and many modules alike.
struct Layout {
    width: usize,
    height: usize,
    /// Those modules and the paper around the symbol, by column.
    known: Vec<Known>,
}

impl Layout {
    fn new(info: usize) -> Self {
        let (width, height) = (tables::WIDTH[info % 32], tables::HEIGHT[info % 32]);
        // Both count from the paper before the symbol.
        let mut modules = vec![Some(false); (width + 2) * (height + 2)];
        let at = |x: usize, y: usize| (x + 1) * (height + 2) + y + 1;
        for (x, y) in (0..width).flat_map(|x| (0..height).map(move |y| (x, y))) {
            modules[at(x, y)] = rmqr::shared(width, height, x, y);
        }
        for (right, words) in [
            (false, tables::FORMAT_INFO_LEFT),
            (true, tables::FORMAT_INFO_RIGHT),
        ] {
            for bit in 0..18 {
                let (x, y) = rmqr::format_position(bit, width, height, right);
                modules[at(x, y)] = Some(words[info] >> bit & 1 == 1);
            }
        }
        let center = |i: usize| [i / (height + 2), i % (height + 2)].map(|at| f(at) - 0.5);
        let modules = modules.into_iter().enumerate();
        Self {
            width,
            height,
            known: modules
                .filter_map(|(i, dark)| Some((center(i), dark?)))
                .collect(),
        }
    }

    /// The known modules with their centers in the columns `from..to`.
    fn known(&self, from: f32, to: f32) -> &[Known] {
        let before = |end: f32| self.known.partition_point(|(at, _)| at[0] < end);
        &self.known[before(from)..before(to)]
    }

    /// The known modules of the symbol itself in these columns: their places in packed rows and
    /// whether they are dark.
    fn printed(&self, from: f32, to: f32) -> impl Iterator<Item = (usize, bool)> {
        let known = self.known(from.max(0.), to.min(f(self.width))).iter();
        let printed = known.filter(|(at, _)| at[1] > 0. && at[1] < f(self.height));
        printed.map(|&([x, y], dark)| (f32_usize(y) * self.width + f32_usize(x), dark))
    }

    /// The first `to` columns on the grid `frame` of the finder.
    fn start(&self, frame: &Transform, to: usize) -> Columns {
        let (to, height) = (f(to), f(self.height));
        Columns {
            from: 0.,
            to,
            corners: [[0., 0.], [to, 0.], [to, height], [0., height]]
                .map(|[x, y]| map(frame, x, y)),
        }
    }

    /// How much lighter the light ones of these modules are than the dark ones.
    fn contrast(&self, image: Gray<'_>, columns: &Columns, known: &[Known]) -> f32 {
        let sums = sums(image, known, columns.place(f(self.height)));
        let [light, dark] = sums.map(|[count, sum, _]| sum / count);
        light - dark
    }

    /// The first columns near the grid `frame` of the finder and their contrast.
    fn first(&self, image: Gray<'_>, frame: &Transform) -> (Columns, f32) {
        let steps = STEPS.map(|step| step * frame[0].hypot(frame[3]));
        let mut first = self.start(frame, FIRST);
        let known = self.known(-1., first.to);
        let moves = [&[2, 3][..], &[1, 2], &[0], &[1], &[3], &[2]];
        let clear = first.climb(&moves, &steps, |columns| {
            self.contrast(image, columns, known)
        });
        (first, clear)
    }

    /// The columns of the symbol from its `first` ones on: each next ones are placed where the
    /// last ones lead and then so that the known modules stand out most, if they do so by
    /// `bound` of the contrast of the first ones.
    fn follow(
        &self,
        image: Gray<'_>,
        (first, clear): (Columns, f32),
        pitch: f32,
        bound: f32,
    ) -> Vec<Columns> {
        let width = f(self.width);
        let steps = STEPS.map(|step| step * pitch);
        let contrast = |columns: &Columns, known: &[Known]| self.contrast(image, columns, known);
        let (mut last, mut lead) = (first, first.ways());
        let mut symbol = Vec::new();
        while last.to < width {
            let (from, to) = (last.to, (last.to + f(NEXT)).min(width));
            let [_, upper, lower, _] = last.corners;
            let on = |at: [f32; 2], way: [f32; 2]| [0, 1].map(|i| at[i] + way[i] * (to - from));
            let ends = [on(upper, lead[0]), on(lower, lead[1])];
            let corners = [upper, ends[0], ends[1], lower];
            symbol.push(std::mem::replace(&mut last, Columns { from, to, corners }));
            // The paper behind the last column belongs to it.
            let known = self.known(from - 1., if to < width { to } else { to + 1. });
            last.climb(&[&[1, 2], &[1], &[2]], &steps[1..], |columns| {
                let [_, upper, lower, _] = columns.corners;
                let off = |at: [f32; 2], end: [f32; 2]| {
                    ((at[0] - end[0]) / pitch).powi(2) + ((at[1] - end[1]) / pitch).powi(2)
                };
                let off = off(upper, ends[0]) + off(lower, ends[1]);
                contrast(columns, known) - STIFFNESS * clear * off
            });
            let share = (contrast(&last, known) / clear).clamp(0., 1.);
            if share < bound {
                last.corners = corners;
                continue;
            }
            // Clear and complete columns turn the way most.
            let share = 0.5 * share * (to - from) / f(NEXT);
            let turned = last.ways();
            lead = [0, 1].map(|side| {
                [0, 1].map(|axis| {
                    let before = lead[side][axis];
                    before + share * (turned[side][axis] - before)
                })
            });
        }
        symbol.push(last);
        symbol
    }

    /// The modules of a `symbol`, dark below the gray level halfway between the dark and the
    /// light known ones nearby, each less the share `sharpening` of its four neighbours.
    fn sample(&self, image: Gray<'_>, symbol: &[Columns], sharpening: f32) -> Vec<bool> {
        // With one module of paper on each side.
        let row = self.width + 2;
        let mut around = vec![0.; row * (self.height + 2)];
        for column in 0..row {
            let x = f(column) - 0.5;
            let columns = symbol.iter().find(|columns| x < columns.to);
            let place = columns
                .unwrap_or(&symbol[symbol.len() - 1])
                .place(f(self.height));
            for y in 0..self.height + 2 {
                let at = place([x, f(y) - 0.5]).map(|at| [at - 0.5]);
                [around[y * row + column]] = image.levels(at);
            }
        }
        let level = |i: usize| {
            let at = (i / self.width + 1) * row + i % self.width + 1;
            let beside = [at - 1, at + 1, at - row, at + row].map(|at| around[at]);
            around[at] - sharpening * beside.iter().sum::<f32>()
        };
        let levels: Vec<f32> = (0..self.width * self.height).map(level).collect();
        let cut = |x: usize| {
            let mut sums = [[0_f32; 2]; 2];
            for (at, dark) in self.printed(f(x) - f(NEAR), f(x + 1 + NEAR)) {
                let [count, sum] = &mut sums[usize::from(dark)];
                *count += 1.;
                *sum += levels[at];
            }
            let [light, dark] = sums.map(|[count, sum]| sum / count);
            f32::midpoint(light, dark)
        };
        let cuts: Vec<f32> = (0..self.width).map(cut).collect();
        let dark = |at: usize| levels[at] < cuts[at % self.width];
        (0..levels.len()).map(dark).collect()
    }
}

/// The symbols that the finder `grid` may belong to, as their frames and formats, those with the
/// fewest wrong modules beside the finder first.
fn headers(image: Gray<'_>, grid: Transform) -> Vec<(usize, usize, Transform)> {
    let sums = sums(image, &fixed_modules(7), affine(&grid));
    let [light, dark] = sums.map(|[count, sum, _]| sum / count);
    if light <= dark {
        return Vec::new();
    }
    let is_dark = |t: &Transform, (x, y): (usize, usize)| {
        let level = image.projected(t, f(x) + 0.5, f(y) + 0.5)?;
        Some(level < f32::midpoint(light, dark))
    };
    let turns = iter::successors(Some(grid), |grid| Some(quarter_turn(grid))).take(4);
    let poses = turns.flat_map(|t| [t, [t[1], t[0], t[2], t[4], t[3], t[5], 0., 0.]]);
    let header = |t: Transform| {
        let word = (0..18).try_fold(0u32, |word, bit| {
            Some(word | u32::from(is_dark(&t, rmqr::left_format_position(bit))?) << bit)
        })?;
        let codes = tables::FORMAT_INFO_LEFT.iter();
        let (info, errors) = qr::nearest(codes.map(|code| (word ^ code).count_ones()))?;
        let errors = usize::try_from(errors).ok()?;
        let last = tables::HEIGHT[info % 32] - 1;
        let timing = (8..FIRST).flat_map(|x| [(x, 0), (x, last)]);
        let wrong = timing.filter(|&at| is_dark(&t, at) != Some(at.0.is_multiple_of(2)));
        let all = errors + wrong.count();
        (errors <= FORMAT_ERRORS && all <= HEADER_ERRORS).then_some((all, info, t))
    };
    let mut headers: Vec<_> = poses.filter_map(header).collect();
    headers.sort_by_key(|(errors, ..)| *errors);
    headers
}

/// Find rectangular symbols independently of QR triples; every attempt is bounded.
pub fn detect(
    size: [usize; 2],
    images: &mut binarization::Images<'_>,
    regions: &mut regions::Regions,
) -> (Vec<Detection>, bool) {
    let [w, h] = size;
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    let gray = images.gray();
    let (mut inverted, mut attempts) = (Vec::new(), 0);
    // Places on light and on dark paper that do not show a finder. A clear one of a symbol that
    // did not read may read from where the next threshold places it.
    let mut unclear: [Vec<Transform>; 2] = [Vec::new(), Vec::new()];
    for mode in 0..4 {
        if images.is_duplicate(mode) {
            continue;
        }
        let found = images.finders(mode);
        let (found, cut) = &*found;
        let image = images.get(mode);
        let unclear = &mut unclear[mode / 2];
        limited |= cut;
        limited |= found.len() > 64;
        for finder in found.iter().take(64) {
            let at = [finder.x, finder.y];
            let is_there = |grid: &Transform| {
                let center = map(grid, 3.5, 3.5);
                (center[0] - at[0]).hypot(center[1] - at[1]) < grid[0].hypot(grid[3])
            };
            let is_read = |read: &Detection| regions::inside(&read.polygon, at);
            if unclear.iter().any(is_there) || results.iter().any(is_read) {
                continue;
            }
            let ring = outer::quad(image, w, h, finder).map(|quad| (quad, 7.));
            let core = finder.quad.map(|quad| (quad, 3.));
            let places = [ring, core].map(|quad| {
                let (quad, span) = quad?;
                let [ax, ay, bx, by, x, y] = outer::frame(quad, 0, false, span);
                let [x, y] = [x - 3.5 * (ax + bx), y - 3.5 * (ay + by)];
                Some([ax, bx, x, ay, by, y, 0., 0.])
            });
            let Some(place) = places[0].or(places[1]) else {
                continue;
            };
            // Light and dark modules stand out from each other as much in the inverted image.
            let Some(grid) = finder_grid(Gray::new(gray, w, h), &place, SEPARATION) else {
                unclear.push(place);
                continue;
            };
            let gray = Gray::new(binarization::dark_ink(gray, mode, &mut inverted), w, h);
            // The fit to a damaged finder may leave a good place.
            let mut found = iter::once(grid)
                .chain(places.into_iter().flatten())
                .map(|place| headers(gray, place));
            for (_, info, frame) in found.find(|found| !found.is_empty()).unwrap_or_default() {
                if attempts == MAX_ATTEMPTS {
                    return (results, true);
                }
                attempts += 1;
                let layout = Layout::new(info);
                let mut look = |symbol: &[Columns], sharpening: f32| {
                    let modules = layout.sample(gray, symbol, sharpening);
                    let known = || layout.printed(f(FIRST), f(layout.width));
                    let wrong = known().filter(|&(at, dark)| modules[at] != dark).count();
                    let wrong = f(wrong) / f(known().count());
                    if wrong > READABLE {
                        return None;
                    }
                    let [first, last] = [&symbol[0], &symbol[symbol.len() - 1]].map(|c| c.corners);
                    let polygon = [first[0], last[1], last[2], first[3]];
                    let (format, support) = (Format::RmQrCode, finder.support);
                    if wrong <= VISIBLE {
                        regions.add(format, polygon, 0.9, support);
                    }
                    let payload = rmqr::decode_matrix(&modules, layout.width, layout.height)?;
                    Some(Detection::from_payload(format, payload, polygon, support))
                };
                let mut look_at = |symbol: Vec<Columns>| {
                    let mut looks = SHARPENING.iter();
                    looks.find_map(|&sharpening| look(&symbol, sharpening))
                };
                // A flat symbol lies on the grid of its finder.
                let read = look_at(vec![layout.start(&frame, layout.width)]).or_else(|| {
                    let (first, pitch) = (layout.first(gray, &frame), frame[0].hypot(frame[3]));
                    let mut bounds = CLEAR.iter();
                    bounds.find_map(|&bound| look_at(layout.follow(gray, first, pitch, bound)))
                });
                if let Some(read) = read {
                    results.push(read);
                    attempts = 0;
                    break;
                }
            }
        }
    }
    (results, limited)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::multiformat::module_fit::rectangle;
    use crate::multiformat::numeric::f32_u8;
    use crate::multiformat::qr_detect::homography;

    /// "TAPIR" as a symbol of 77 x 7 modules.
    pub const SYMBOL: [&str; 7] = [
        "11111110101010101010101011101010101010101010101010111010101010101010101010111",
        "10000010000110011001110110100100010110001110100100101000010010000010110000001",
        "10111010000110101010001111111000101101000110110001111011101000100000101011111",
        "10111010001101010111000110111101110100011000010001101000111110001010001010001",
        "10111010100010111100010011101001011101101000011110111010110000010000100110101",
        "10000010011011001001010110110101010000111100001111101111100101111110101010001",
        "11111110101010101010101011101010101010101010101010111010101010101010101011111",
    ];
    /// A module of the images in pixels.
    const MODULE: usize = 3;

    /// The corners of a symbol of `modules` columns and rows, in modules.
    fn outline(modules: [usize; 2]) -> Corners {
        rectangle([0., 0., f(modules[0]), f(modules[1])])
    }

    /// How many symbols are found, all of them "TAPIR".
    fn read(gray: &[u8], width: usize) -> usize {
        let size = [width, gray.len() / width];
        let mut images = binarization::Images::new(gray, size[0], size[1]);
        let (reads, _) = detect(size, &mut images, &mut regions::Regions::default());
        assert!(reads.iter().all(|read| read.text == "TAPIR"));
        reads.len()
    }

    /// The modules of [`SYMBOL`] and four light ones around them, `seen` at these corners in an
    /// image of `size`, in light that falls by `shade` from the left to the right. The rows
    /// `sag` by up to so many modules towards the ends of the symbol.
    fn photo(seen: Corners, size: [usize; 2], shade: f32, sag: f32) -> Vec<u8> {
        let modules = [SYMBOL[0].len(), SYMBOL.len()];
        let t = homography(seen, outline(modules)).unwrap();
        let is_dark = |x: f32, y: f32| {
            let [column, row] = map(&t, x, y);
            let row = row - sag * (2. * column / f(modules[0]) - 1.).powi(2);
            column >= 0.
                && row >= 0.
                && SYMBOL
                    .get(f32_usize(row))
                    .is_some_and(|modules| modules.as_bytes().get(f32_usize(column)) == Some(&b'1'))
        };
        let level = |i: usize| {
            let [x, y] = [i % size[0], i / size[0]].map(f);
            let part = |k: usize| f(k) / 4. + 0.125;
            let ink = (0..16).filter(|k| is_dark(x + part(k % 4), y + part(k / 4)));
            let light = 1. - shade * x / f(size[0]);
            f32_u8(light * (220. - 170. * f(ink.count()) / 16.))
        };
        (0..size[0] * size[1]).map(level).collect()
    }

    /// `gray` blurred by a standard deviation of the root of half of `passes` pixels.
    fn blurred(mut gray: Vec<u8>, width: usize, passes: usize) -> Vec<u8> {
        for _ in 0..passes {
            for step in [1, width] {
                let level = |at: usize| u16::from(gray.get(at).copied().unwrap_or(220));
                let soft = |at: usize| {
                    let sum = level(at.wrapping_sub(step)) + 2 * level(at) + level(at + step);
                    u8::try_from(sum / 4).unwrap()
                };
                gray = (0..gray.len()).map(soft).collect();
            }
        }
        gray
    }

    /// The corners of the symbol four modules inside an image, and the size of that one.
    fn straight(module: usize) -> (Corners, [usize; 2]) {
        let modules = [SYMBOL[0].len(), SYMBOL.len()];
        let corners = outline(modules).map(|corner| corner.map(|at| (at + 4.) * f(module)));
        (corners, modules.map(|side| (side + 8) * module))
    }

    /// A photo of the symbol turned about its middle and its width.
    fn turned(module: usize, degrees: u8) -> (Vec<u8>, usize) {
        let (sin, cos) = f32::from(degrees).to_radians().sin_cos();
        let (corners, [width, _]) = straight(module);
        let middle = [0, 1].map(|axis| f32::midpoint(corners[0][axis], corners[2][axis]));
        let seen = corners.map(|[x, y]| {
            let [x, y] = [x - middle[0], y - middle[1]];
            [x * cos - y * sin, x * sin + y * cos].map(|at| at + f(width) / 2.)
        });
        (photo(seen, [width, width], 0., 0.), width)
    }

    #[test]
    fn long_symbols_in_perspective_read_in_uneven_light() {
        for shade in [0.4, 0.7] {
            // Seen from the right: the edge at the finder is shorter by a twelfth of the height.
            let (mut seen, size) = straight(MODULE);
            let less = 0.04 * f(SYMBOL.len() * MODULE);
            seen[0][1] += less;
            seen[3][1] -= less;
            let gray = photo(seen, size, shade, 0.);
            assert_eq!(read(&gray, size[0]), 1, "shade {shade}");
            let light_on_dark: Vec<u8> = gray.iter().map(|level| 255 - level).collect();
            assert_eq!(read(&light_on_dark, size[0]), 1, "inverted, shade {shade}");
        }
    }

    #[test]
    fn symbols_read_at_any_angle() {
        for degrees in [10, 20, 30, 45, 60, 80] {
            let (gray, width) = turned(6, degrees);
            assert_eq!(read(&gray, width), 1, "{degrees} degrees");
        }
    }

    #[test]
    fn a_symbol_reads_without_a_corner_of_its_finder() {
        for module in [3, 5, 6] {
            let (corners, size) = straight(module);
            let mut gray = photo(corners, size, 0., 0.);
            // Four modules of margin, then the last two columns and rows of the finder.
            for y in 9 * module..11 * module {
                gray[y * size[0]..][9 * module..11 * module].fill(220);
            }
            assert_eq!(read(&gray, size[0]), 1, "{module} pixels");
        }
    }

    #[test]
    fn noisy_symbols_read() {
        let (clean, width) = turned(MODULE, 10);
        for seed in 1..=12_u32 {
            let mut state = seed;
            let mut noise = || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 16) % 60
            };
            // From -90 to 87, most of it near the middle.
            let level = |&level: &u8| u32::from(level) + noise() + noise() + noise();
            let levels = clean.iter().map(level);
            let gray: Vec<u8> = levels
                .map(|level| u8::try_from(level.saturating_sub(90).min(255)).unwrap())
                .collect();
            assert_eq!(read(&gray, width), 1, "seed {seed}");
        }
    }

    #[test]
    fn symbols_seen_from_the_side_read() {
        for degrees in [30_u8, 40, 50] {
            let (sin, cos) = f32::from(degrees).to_radians().sin_cos();
            let (corners, size) = straight(6);
            let [middle, away] = [f(size[0]) / 2., 3. * f(SYMBOL[0].len() * 6)];
            let seen = corners.map(|[x, y]| {
                let far = away / (away + (x - middle) * sin);
                let down = y - f(size[1]) / 2.;
                [
                    middle + (x - middle) * cos * far,
                    f(size[1]) / 2. + down * far,
                ]
            });
            assert_eq!(
                read(&photo(seen, size, 0., 0.), size[0]),
                1,
                "{degrees} degrees"
            );
        }
    }

    #[test]
    fn symbols_blurred_by_half_a_module_read() {
        let (corners, [width, height]) = straight(4);
        let gray = photo(corners, [width, height], 0., 0.);
        assert_eq!(read(&blurred(gray, width, 9), width), 1);
    }

    #[test]
    fn symbols_on_bent_paper_read() {
        let (corners, [width, height]) = straight(5);
        let gray = photo(corners, [width, height + 15], 0., 3.);
        assert_eq!(read(&gray, width), 1);
    }

    #[test]
    fn a_damaged_part_does_not_lead_astray() {
        // Seven columns of a symbol on bent paper are covered with other modules.
        for (sag, first) in [(1., 26), (3., 17)] {
            let (corners, [width, height]) = straight(5);
            let mut gray = photo(corners, [width, height + 15], 0., sag);
            for (i, level) in gray.iter_mut().enumerate() {
                let [x, y] = [i % width / 5, i / width / 5];
                if (first + 4..first + 11).contains(&x) && (4..12).contains(&y) {
                    *level = if (x * 13 + y * 7) % 5 < 2 { 50 } else { 220 };
                }
            }
            assert_eq!(read(&gray, width), 1, "from column {first}");
        }
    }

    #[test]
    fn a_sheet_of_more_symbols_than_attempts_reads() {
        const ROWS: usize = 17;
        let quiet = "0".repeat(4);
        let blank = "0".repeat(3 * (SYMBOL[0].len() + 4) + 4);
        let mut rows = vec![blank.clone(); 4];
        for _ in 0..ROWS {
            let three = |row: &&str| quiet.clone() + &[*row; 3].join(&quiet) + &quiet;
            rows.extend(SYMBOL.iter().map(three));
            rows.extend(vec![blank.clone(); 4]);
        }
        let level = |module: u8| if module == b'1' { 50 } else { 220 };
        let line = |row: &String| -> Vec<u8> {
            let wide = row.bytes().flat_map(|module| [level(module); MODULE]);
            wide.collect::<Vec<_>>().repeat(MODULE)
        };
        let gray: Vec<u8> = rows.iter().flat_map(line).collect();
        const { assert!(3 * ROWS > MAX_ATTEMPTS) };
        assert_eq!(read(&gray, blank.len() * MODULE), 3 * ROWS);
    }
}
