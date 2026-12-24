//! Han Xin Code localization from its four corner finders.
//!
//! Every finder is a block of 3 x 3 dark modules inside two nested L shapes. The block and
//! the inner L have the same area, and their second moments and the way between their
//! centers are in the same ratios however the symbol is turned and tilted. They show how the
//! modules lie at this corner but for the corner itself. Two finders opposite each other fit
//! together at one size and in one pair of corners; the symbol's other finders lie where
//! these two expect them.
use crate::Format;
use crate::multiformat::binarization::{Images, dark_ink};
use crate::multiformat::blurred_matrix::{Kind, Reader};
use crate::multiformat::numeric::{f32_usize, usize_f32, usize_u32};
use crate::multiformat::patches::Patch;
use crate::multiformat::qr_detect::{homography, map, sample};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{Detection, han_xin, regions};
use std::f32::consts::FRAC_1_SQRT_2;

type Point = [f32; 2];
type Grid = [f32; 8];

/// Finders kept per binary image.
const MAX_FINDERS: usize = 64;
/// Pairs of finders per binary image whose symbol is read.
const MAX_PAIRS: usize = 64;
/// Of these, pairs per image whose symbol is read from its gray levels.
const GRAY_PAIRS: usize = 8;
/// Fewest pixels of a block.
const LEAST_AREA: u32 = 6;
/// Modules from the center of a block to that of its inner L.
const APART: f32 = 2.671;
/// How much the modules at the finders of one symbol may differ, as a share of their size.
const UNLIKE: f32 = 0.5;
/// How far one finder may be from where the others expect it, as a share of the way there.
const ASTRAY: f32 = 0.2;

/// A block and its inner L.
#[derive(Clone, Copy, Debug)]
struct Finder {
    /// The center of the block.
    center: Point,
    /// The way of one module from the block towards the corner of the L in the image, and of
    /// one module a quarter turn after it.
    steps: [Point; 2],
    /// How far its shape is from that of a finder.
    error: f32,
}

impl Finder {
    /// The finder of this block and inner L.
    fn new(block: &Patch, inner: &Patch) -> Option<Self> {
        let (center, corner) = (block.center(), inner.center());
        let way = [corner[0] - center[0], corner[1] - center[1]];
        // The triangular square root of the block's moments; those of a module square are 0.75.
        let [xx, yy, xy] = block.spread().map(|v| v / 0.75);
        let right = xx.sqrt();
        let slant = xy / right;
        let down = (yy - slant * slant).sqrt();
        let to_modules = |[x, y]: Point| [x / right, (y - slant * x / right) / down];
        let [x, y] = to_modules(way);
        let length = x.hypot(y);
        let shapes = [length / APART, inner.area() / block.area()];
        let error: f32 = shapes.map(|ratio| ratio.ln().abs()).iter().sum();
        if error.is_nan() || error > 0.8 {
            return None;
        }
        let [x, y] = [x / length, y / length];
        // The moments of the inner L along and across its diagonal.
        let [xx, yy, xy] = inner.spread();
        let columns = [to_modules([xx, xy]), to_modules([xy, yy])];
        let [xx, xy] = to_modules(columns.map(|column| column[0]));
        let yy = to_modules(columns.map(|column| column[1]))[1];
        let along = x * x * xx + 2. * x * y * xy + y * y * yy;
        if along > 0.5 * (xx + yy - along) {
            return None;
        }
        Some(Self {
            center,
            steps: [
                [right * x, slant * x + down * y],
                [-right * y, down * x - slant * y],
            ],
            error,
        })
    }

    /// The ways of one column and of one row in the image if its diagonal is that of `corner`.
    fn module(&self, corner: Corner) -> [Point; 2] {
        let [along, across] = self.steps;
        let [x, y] = corner.diagonal;
        [
            [0, 1].map(|axis| FRAC_1_SQRT_2 * (x * along[axis] - y * across[axis])),
            [0, 1].map(|axis| FRAC_1_SQRT_2 * (y * along[axis] + x * across[axis])),
        ]
    }
}

/// Where the finder of a corner lies.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Corner {
    /// The center of its block, from the left or right and from the top or bottom end.
    block: Point,
    /// The columns and rows from the block towards the corner of the L.
    diagonal: Point,
}

impl Corner {
    /// The center of the block in a symbol with `side` modules per side.
    fn at(self, side: f32) -> Point {
        self.block.map(|v| if v < 0. { side + v } else { v })
    }
}

const TOP_LEFT: Corner = Corner {
    block: [5.5, 5.5],
    diagonal: [-1., -1.],
};
const TOP_RIGHT: Corner = Corner {
    block: [-5.5, 5.5],
    diagonal: [1., -1.],
};
const BOTTOM_RIGHT: Corner = Corner {
    block: [-5.5, -5.5],
    diagonal: [1., 1.],
};
const BOTTOM_LEFT: Corner = Corner {
    block: [1.5, -1.5],
    diagonal: [1., -1.],
};
/// Two corners opposite each other and the other two.
const OPPOSITE: [[Corner; 4]; 2] = [
    [TOP_LEFT, BOTTOM_RIGHT, TOP_RIGHT, BOTTOM_LEFT],
    [TOP_RIGHT, BOTTOM_LEFT, TOP_LEFT, BOTTOM_RIGHT],
];

/// The finders of a binary image, best first; `true` when there are too many.
fn finders(patches: Vec<Patch>, size: [usize; 2]) -> (Vec<Finder>, bool) {
    // The share that a patch fills of a parallelogram with its moments.
    let filled = |patch: &Patch| {
        let [xx, yy, xy] = patch.spread();
        patch.area() / (12. * (xx * yy - xy * xy).sqrt())
    };
    let widest = usize_u32(size[0].min(size[1]) / 3);
    let (mut blocks, mut inners) = (Vec::new(), Vec::new());
    for patch in patches {
        if patch.pixels < LEAST_AREA || patch.extent().into_iter().any(|side| side > widest) {
            continue;
        }
        match filled(&patch) {
            0.8..=1.25 => blocks.push(patch),
            0.3..=0.65 => inners.push((patch.center(), patch)),
            _ => {}
        }
    }
    inners.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let mut found: Vec<Finder> = blocks
        .iter()
        .filter_map(|block| {
            let (center, [spread, ..]) = (block.center(), block.spread());
            let reach = 5. * spread.sqrt();
            let from = inners.partition_point(|(at, _)| at[0] < center[0] - reach);
            let near = inners[from..]
                .iter()
                .take_while(|(at, _)| at[0] <= center[0] + reach);
            near.filter_map(|(_, inner)| Finder::new(block, inner))
                .min_by(|a, b| a.error.total_cmp(&b.error))
        })
        .collect();
    found.sort_by(|a, b| a.error.total_cmp(&b.error));
    let limited = found.len() > MAX_FINDERS;
    found.truncate(MAX_FINDERS);
    (found, limited)
}

fn between(from: Point, to: Point) -> Point {
    [to[0] - from[0], to[1] - from[1]]
}

/// The way of `by` columns and rows.
fn way([column, row]: [Point; 2], by: Point) -> Point {
    [0, 1].map(|axis| by[0] * column[axis] + by[1] * row[axis])
}

/// Whether the modules `a` and `b` are alike in size and turn.
fn alike(a: [Point; 2], b: [Point; 2]) -> bool {
    let sum = |f: fn(f32, f32) -> f32| -> f32 {
        let pairs = a.as_flattened().iter().zip(b.as_flattened());
        pairs.map(|(&a, &b)| f(a, b).powi(2)).sum()
    };
    sum(|a, b| a - b) <= UNLIKE * UNLIKE * sum(f32::midpoint)
}

/// A symbol between finders.
struct Symbol {
    /// The finders in the corners that have one.
    finders: Vec<(usize, Corner)>,
    /// Its likely number of modules per side.
    side: f32,
    /// Where its other corners lie in the image.
    expected: Vec<(Corner, Point)>,
}

impl Symbol {
    /// The symbol with the finders `pair` in the first two of `corners`.
    fn between(finders: &[Finder], pair: [usize; 2], corners: &[Corner; 4]) -> Option<Self> {
        let [first, second] = pair.map(|at| &finders[at]);
        let modules = [first.module(corners[0]), second.module(corners[1])];
        if !alike(modules[0], modules[1]) {
            return None;
        }
        let module: [Point; 2] = [0, 1].map(|step| {
            [0, 1].map(|axis| f32::midpoint(modules[0][step][axis], modules[1][step][axis]))
        });
        // The way between the blocks grows by the same with every module per side.
        let apart = |side: f32| way(module, between(corners[0].at(side), corners[1].at(side)));
        let (none, growth) = (apart(0.), between(apart(0.), apart(1.)));
        let seen = between(first.center, second.center);
        let rest = between(none, seen);
        let side = (rest[0] * growth[0] + rest[1] * growth[1])
            / (growth[0] * growth[0] + growth[1] * growth[1]);
        let off = between(apart(side), seen);
        let [smallest, largest] = [22., 200.];
        if !(smallest..=largest).contains(&side)
            || off[0].hypot(off[1]) > ASTRAY * seen[0].hypot(seen[1])
        {
            return None;
        }
        let mut found = vec![(pair[0], corners[0]), (pair[1], corners[1])];
        let mut expected = Vec::new();
        for &corner in &corners[2..] {
            // From the middle between the two, which are off by the same.
            let from = |k: usize| {
                let step = way(module, between(corners[k].at(side), corner.at(side)));
                [0, 1].map(|axis| finders[pair[k]].center[axis] + step[axis])
            };
            let (a, b) = (from(0), from(1));
            let place = [0, 1].map(|axis| f32::midpoint(a[axis], b[axis]));
            let reach = ASTRAY * seen[0].hypot(seen[1]);
            let distance = |finder: &Finder| {
                let way = between(place, finder.center);
                way[0].hypot(way[1])
            };
            let near = finders.iter().enumerate().filter(|(at, finder)| {
                !pair.contains(at)
                    && distance(finder) < reach
                    && alike(finder.module(corner), module)
            });
            match near.min_by(|a, b| distance(a.1).total_cmp(&distance(b.1))) {
                Some((at, _)) => found.push((at, corner)),
                None => expected.push((corner, place)),
            }
        }
        if let ([a, b, c], [(corner, place)]) = (&found[..], &mut expected[..]) {
            // Three finders tell the place of the fourth better.
            let [at_a, at_b, at_c] = [a, b, c].map(|(_, corner)| corner.at(side));
            let [to_a, to_b, to_c] = [a, b, c].map(|&(at, _)| finders[at].center);
            let [u, v, w] = [
                between(at_a, at_b),
                between(at_a, at_c),
                between(at_a, corner.at(side)),
            ];
            let cross = |p: Point, q: Point| p[0] * q[1] - p[1] * q[0];
            let shares = [cross(w, v) / cross(u, v), cross(u, w) / cross(u, v)];
            let step = way([between(to_a, to_b), between(to_a, to_c)], shares);
            *place = [to_a[0] + step[0], to_a[1] + step[1]];
        }
        found.sort_by_key(|&(at, _)| at);
        Some(Self {
            finders: found,
            side,
            expected,
        })
    }

    /// The grids of the sizes that it may have, likeliest first.
    fn grids(&self, finders: &[Finder]) -> Vec<(usize, Grid)> {
        let places = self
            .finders
            .iter()
            .map(|&(at, corner)| (corner, finders[at].center));
        let places: Vec<_> = places.chain(self.expected.iter().copied()).collect();
        // Perspective changes the modules across the symbol: its size is known to an eighth.
        let spread = (self.side / 8.).max(4.);
        let sides = han_xin::VERSIONS.map(han_xin::size);
        let off = |side: usize| (usize_f32(side) - self.side).abs();
        let mut sides: Vec<usize> = sides.filter(|&side| off(side) <= spread).collect();
        sides.sort_by(|&a, &b| off(a).total_cmp(&off(b)));
        let grid = |side: usize| {
            let from = |k: usize| places[k].0.at(usize_f32(side));
            let grid = homography(
                std::array::from_fn(from),
                std::array::from_fn(|k| places[k].1),
            );
            Some((side, grid?))
        };
        sides.into_iter().filter_map(grid).collect()
    }
}

/// How many bits of the function information read through `grid` differ from the nearest
/// valid ones.
fn info_errors(bits: &[bool], [width, height]: [usize; 2], grid: &Grid, side: usize) -> u32 {
    let dark = |at: usize| {
        let [x, y] = map(grid, usize_f32(at % side) + 0.5, usize_f32(at / side) + 0.5);
        x >= 0.
            && y >= 0.
            && f32_usize(x) < width
            && f32_usize(y) < height
            && bits[f32_usize(y) * width + f32_usize(x)]
    };
    han_xin::version(side).map_or(u32::MAX, |version| {
        let positions = han_xin::info_positions(side);
        let read = [0, 1].map(|copy| {
            let bits = positions.iter().map(|pair| u64::from(dark(pair[copy])));
            bits.fold(0, |word, bit| word << 1 | bit)
        });
        han_xin::nearest_info(version, read).2
    })
}

/// Reads the symbol of a binary image on one of its `grids`.
fn read(
    bits: &[bool],
    size: [usize; 2],
    grids: &[(usize, Grid)],
    support: usize,
) -> Option<Detection> {
    let errors = |(side, grid): &(usize, Grid)| info_errors(bits, size, grid, *side);
    let mut likely: Vec<_> = grids.iter().map(|grid| (errors(grid), grid)).collect();
    likely.retain(|(errors, _)| *errors <= han_xin::MAX_INFO_ERRORS);
    likely.sort_by_key(|(errors, _)| *errors);
    likely.into_iter().find_map(|(_, &(side, grid))| {
        let modules = sample(bits, size[0], size[1], side, &grid, 0.)?;
        let payload = han_xin::decode_matrix(&modules, side)?;
        let end = usize_f32(side);
        let polygon = [[0., 0.], [end, 0.], [end, end], [0., end]].map(|[x, y]| map(&grid, x, y));
        Some(Detection::from_payload(
            Format::HanXin,
            payload,
            polygon,
            support,
        ))
    })
}

/// Reads Han Xin symbols from the binary images, or from the gray levels where a symbol
/// between finders does not read.
pub fn detect(
    width: usize,
    height: usize,
    regions: &mut regions::Regions,
    images: &mut Images<'_>,
) -> (Vec<Detection>, bool) {
    let size = [width, height];
    let mut results: Vec<Detection> = Vec::new();
    let mut limited = false;
    let gray = images.gray();
    let mut inverted = Vec::new();
    let mut reader = Reader::default();
    let mut gray_pairs = GRAY_PAIRS;
    for mode in 0..4 {
        if images.is_duplicate(mode) {
            continue;
        }
        let (finders, cut) = finders(images.patches(mode), size);
        let bits = images.get(mode);
        limited |= cut;
        let mut tried: Vec<Vec<(usize, Corner)>> = Vec::new();
        let pairs = (0..finders.len()).flat_map(|a| (0..finders.len()).map(move |b| [a, b]));
        for pair in pairs.filter(|[a, b]| a != b) {
            for corners in &OPPOSITE {
                let is_read = |at: usize| {
                    let read =
                        |read: &Detection| regions::inside(&read.polygon, finders[at].center);
                    results.iter().any(read)
                };
                if pair.into_iter().any(is_read) {
                    break;
                }
                let Some(symbol) = Symbol::between(&finders, pair, corners) else {
                    continue;
                };
                if tried.contains(&symbol.finders) {
                    continue;
                }
                if tried.len() == MAX_PAIRS {
                    limited = true;
                    break;
                }
                let grids = symbol.grids(&finders);
                let support = symbol.finders.len();
                let mut found = read(bits, size, &grids, support);
                if found.is_none() && support > 2 && gray_pairs > 0 {
                    gray_pairs -= 1;
                    let gray = dark_ink(gray, mode, &mut inverted);
                    let image = Gray::new(gray, width, height);
                    let grids = grids.into_iter().map(|(side, grid)| ([side; 2], grid));
                    found = reader.read_on_grids(image, Kind::HanXin, grids);
                }
                tried.push(symbol.finders);
                if let Some(read) = found {
                    regions.add(Format::HanXin, read.polygon, 1. - read.error, support);
                    results.push(read);
                }
            }
        }
    }
    (results, limited)
}

#[cfg(test)]
pub(crate) mod testing {
    use crate::multiformat::four_state::testing::draw;

    /// Modules of a `zint --dump` matrix, rows of hex bytes, leftmost module
    /// in the high bit.
    pub fn zint_modules(rows: &[&str]) -> (Vec<bool>, usize) {
        let s = rows.len();
        let mut modules = Vec::with_capacity(s * s);
        for row in rows {
            let bits = row
                .split(' ')
                .flat_map(|h| {
                    let byte = u8::from_str_radix(&format!("{h:0<2}"), 16).unwrap();
                    (0..8).map(move |i| byte & 0x80 >> i != 0)
                })
                .take(s);
            modules.extend(bits);
        }
        (modules, s)
    }

    /// The matrix [drawn](draw) with a quiet zone of three modules.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    #[allow(clippy::cast_sign_loss)] // test renderer: small positive coordinates
    pub fn render(
        modules: &[bool],
        s: usize,
        module: f32,
        degrees: f32,
        blur: usize,
    ) -> (Vec<u8>, usize, usize) {
        let extent = (s as f32 + 6.) * module;
        let half = s as f32 / 2.;
        draw((extent * 1.45) as usize, module, degrees, blur, |u, v| {
            let (u, v) = (u + half, v + half);
            u >= 0.
                && v >= 0.
                && (u as usize) < s
                && (v as usize) < s
                && modules[v as usize * s + u as usize]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{render, zint_modules};
    use super::*;
    use crate::multiformat::blurred_matrix::tests::HAN_XIN_ROWS;
    use crate::multiformat::numeric::f32_u8;

    fn scan(gray: &[u8], width: usize, height: usize) -> Vec<String> {
        let mut images = Images::new(gray, width, height);
        let mut regions = regions::Regions::default();
        detect(width, height, &mut regions, &mut images)
            .0
            .into_iter()
            .map(|d| d.text)
            .collect()
    }

    /// zint --dump --barcode=HANXIN --vers=4 -d "汉信码 Han Xin 2026"
    const VERSION_4: [&str; 29] = [
        "FE 2A D3 F8",
        "80 08 B0 08",
        "BE EF EB E8",
        "A0 D5 48 28",
        "AE 41 43 A8",
        "AE A8 93 A8",
        "AE 93 4B A8",
        "00 BD 08 00",
        "18 A7 66 00",
        "E3 BA 2B E8",
        "8A 60 67 50",
        "C4 27 4D 40",
        "A7 A3 35 58",
        "89 A5 E1 C0",
        "FF FF 2F A8",
        "00 02 DF 80",
        "3E 52 C3 C0",
        "CE 5A A9 E0",
        "CC 12 D2 48",
        "F7 52 CA E0",
        "03 22 98 C0",
        "00 D2 88 00",
        "FE E3 0B A8",
        "02 1B DB A8",
        "FA 53 D3 A8",
        "0A 92 28 28",
        "EA BA 8B E8",
        "EA 33 20 08",
        "EA 63 F3 F8",
    ];

    #[test]
    fn reads_rendered_symbols() {
        let (modules, s) = zint_modules(&VERSION_4);
        assert_eq!(
            han_xin::decode_matrix(&modules, s)
                .map(|r| r.text)
                .as_deref(),
            Some("汉信码 Han Xin 2026")
        );
        for (module, degrees, blur) in [(4., 0., 0), (3., 30., 0), (4., 135., 1), (3., 250., 1)] {
            let (gray, width, height) = render(&modules, s, module, degrees, blur);
            assert_eq!(
                scan(&gray, width, height),
                ["汉信码 Han Xin 2026"],
                "{module} {degrees} {blur}"
            );
        }
    }

    /// The pixels of a [rendered](render) symbol where it is tilted away from the camera.
    fn tilted(gray: &[u8], width: usize, height: usize) -> Vec<u8> {
        let [w, h] = [width, height].map(usize_f32);
        let from = [
            [0.05 * w, 0.04 * h],
            [0.97 * w, 0.01 * h],
            [w, h],
            [0., 0.96 * h],
        ];
        let grid = homography(from, [[0., 0.], [w, 0.], [w, h], [0., h]]).unwrap();
        let image = Gray::new(gray, width, height);
        let level = |at: usize| {
            let [x, y] = [at % width, at / width].map(|v| usize_f32(v) + 0.5);
            f32_u8(image.projected(&grid, x, y).unwrap_or(255.))
        };
        (0..width * height).map(level).collect()
    }

    #[test]
    fn a_tilted_symbol_reads_with_a_finder_covered() {
        let (modules, s) = zint_modules(&VERSION_4);
        for degrees in [0., 40., 200.] {
            let (gray, width, height) = render(&modules, s, 5., degrees, 1);
            let mut gray = tilted(&gray, width, height);
            assert_eq!(
                scan(&gray, width, height),
                ["汉信码 Han Xin 2026"],
                "{degrees}"
            );
            let mut images = Images::new(&gray, width, height);
            let (finders, _) = finders(images.patches(0), [width, height]);
            assert_eq!(finders.len(), 4);
            for (at, level) in gray.iter_mut().enumerate() {
                let [x, y] = [at % width, at / width].map(usize_f32);
                let [left, top] = finders[1].center;
                if (x - left).abs().max((y - top).abs()) < 8. {
                    *level = 255;
                }
            }
            assert_eq!(
                scan(&gray, width, height),
                ["汉信码 Han Xin 2026"],
                "{degrees}"
            );
        }
    }

    #[test]
    fn a_symbol_that_fills_the_image_reads() {
        let side = 5 * HAN_XIN_ROWS.len();
        let level = |at: usize| match HAN_XIN_ROWS[at / side / 5].as_bytes()[at % side / 5] {
            b'1' => 30,
            _ => 220,
        };
        let gray: Vec<u8> = (0..side * side).map(level).collect();
        assert_eq!(scan(&gray, side, side), ["TAPIRSCAN"]);
    }

    #[test]
    fn rows_past_the_height_are_ignored() {
        let (modules, s) = zint_modules(&VERSION_4);
        let (mut gray, width, height) = render(&modules, s, 4., 0., 0);
        gray.extend((0..3 * width).map(|i| if i / 7 % 2 == 0 { 0 } else { 255 }));
        assert_eq!(scan(&gray, width, height), ["汉信码 Han Xin 2026"]);
    }
}
