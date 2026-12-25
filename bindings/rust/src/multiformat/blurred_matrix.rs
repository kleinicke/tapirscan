//! Data Matrix, Aztec, QR, rMQR and Han Xin symbols whose small modules blur into each other,
//! read from the outline of the symbol.
//!
//! No threshold separates such modules, and the lines and rings that the readers search for
//! are lost with them. The outline of the symbol is still known to half a module. Of the
//! symbols of every size that fit into it, the printed one has its borders, timing or
//! finder modules where the image is dark; they tell the size and place the grid, and
//! [`fit`] finds the modules between them.
//!
//! On a reduced copy of an image, larger symbols whose borders are cut look the same.
//! QR Codes of any size are read in the same way between three finder patterns or within a
//! region that another reader found, Han Xin and rMQR symbols where their finders place them.
use crate::Format;
use crate::multiformat::aztec_detect::rotate;
use crate::multiformat::module_fit::{Center, Line, fit, placed, rectangle, weights};
use crate::multiformat::numeric::{isize_f32, usize_f32};
use crate::multiformat::qr::Payload;
use crate::multiformat::qr_detect::{FinderTriple, homography, map};
use crate::multiformat::sampling::Gray;
use crate::multiformat::small_symbols::{Blob, sides};
use crate::multiformat::{Detection, aztec, blur, datamatrix, han_xin, qr, rmqr, rmqr_tables};
use std::sync::{LazyLock, OnceLock};

type Point = [f32; 2];
type Grid = [f32; 8];

/// Side of a module in pixels.
const MODULES: std::ops::Range<f32> = 1.0..4.0;
/// How far inside a line of dark and light modules its edge seems to be, in modules.
const INSIDE: f32 = 0.3;
/// Sizes in outlines that are tried, best first.
const TRIED: usize = 4;
/// Of these, those that are read.
const READ: usize = 2;
/// Blur in modules assumed before the modules are known.
const BLUR: f32 = 0.5;
/// Steps that place the grid by the shared modules alone.
const STEPS: usize = 2;
/// Least correlation of the shared modules of a QR or Aztec Code with the image in an outline.
const ROUGH_LIKENESS: f32 = 0.2;
/// Fits of the modules of a symbol. Its error correction decides on those that the fits
/// leave between dark and light.
const FITS: usize = 10;
/// Modules that the fits of unread symbols in an image may take. Every layout takes half of
/// the rest at most.
const WORK: usize = 60_000;
/// The same for symbols read between finder patterns or within a region.
const QR_WORK: usize = 300_000;
/// Largest share of the contrast that the modules may leave unexplained.
const UNEXPLAINED: f32 = 0.15;
/// Darkness of modules that a fit leaves undecided, and the largest share of them in a symbol
/// that later fits may still read: symbols had up to 0.223.
const UNDECIDED: std::ops::Range<f32> = 0.3..0.7;
const MOST_UNDECIDED: f32 = 0.23;
/// The distance of finder patterns over its measure in modules.
const MISJUDGED: std::ops::Range<f32> = 0.75..1.35;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// With the columns and rows of data in one of its regions.
    DataMatrix([usize; 2]),
    CompactAztec,
    FullAztec,
    Qr,
    RmQr,
    HanXin,
}

impl Kind {
    fn format(self) -> Format {
        match self {
            Kind::DataMatrix(_) => Format::DataMatrix,
            Kind::CompactAztec | Kind::FullAztec => Format::Aztec,
            Kind::Qr => Format::QrCode,
            Kind::RmQr => Format::RmQrCode,
            Kind::HanXin => Format::HanXin,
        }
    }

    /// Least correlation of the shared modules with the image once they are placed. More print
    /// looks like the border of a Data Matrix symbol than like finder patterns.
    fn likeness(self) -> f32 {
        match self {
            Kind::DataMatrix(_) => 0.9,
            Kind::RmQr | Kind::HanXin => 0.8,
            Kind::CompactAztec | Kind::FullAztec | Kind::Qr => 0.85,
        }
    }
}

/// How the symbols lie in outlines.
struct Pose {
    /// How many times longer than wide their modules look.
    stretched: std::ops::Range<f32>,
    /// Least correlation of the shared modules of a Data Matrix symbol with the image.
    rough: f32,
    /// Shorter side in pixels below which blur may hide the solid lines of a Data Matrix symbol.
    unclear: f32,
}

/// Flat print first, then tilted packages, where only the border of a Data Matrix symbol tells
/// its size.
const POSES: [Pose; 2] = [
    Pose {
        stretched: 1.0..1.3,
        rough: 0.45,
        unclear: 20.,
    },
    Pose {
        stretched: 1.3..2.5,
        rough: 0.6,
        unclear: 0.,
    },
];

/// The symbols of one kind and size, laid out for the first outline that they fit.
type Shared = (Kind, [usize; 2], OnceLock<Layout>);

static LAYOUTS: LazyLock<Vec<Shared>> = LazyLock::new(|| {
    symbols()
        .map(|(kind, size)| (kind, size, OnceLock::new()))
        .collect()
});

/// The symbols of one kind and size.
struct Layout {
    kind: Kind,
    /// Columns and rows.
    size: [usize; 2],
    /// The darkness of the modules that all of them share, and then of one light module around
    /// the symbol, under [`BLUR`] and with other modules of medium darkness.
    picture: Vec<Center>,
    /// How many modules they share.
    shared: usize,
    /// These modules row by row, and whether they are dark.
    known: Vec<Option<bool>>,
}

const QR_VERSIONS: std::ops::RangeInclusive<usize> = 1..=40;

const fn qr_side(version: usize) -> usize {
    17 + 4 * version
}

/// Columns and rows of all symbols.
fn symbols() -> impl Iterator<Item = (Kind, [usize; 2])> {
    let data_matrix = datamatrix::SIZES.iter();
    let data_matrix =
        data_matrix.map(|size| (Kind::DataMatrix([size.rw, size.rh]), [size.w, size.h]));
    let compact = (1..=4).map(|layers| (Kind::CompactAztec, [11 + 4 * layers; 2]));
    let full = (1..=32).map(|layers| {
        let side = aztec::symbol_dimension(14 + 4 * layers, false);
        (Kind::FullAztec, [side; 2])
    });
    let qr = QR_VERSIONS.map(|version| (Kind::Qr, [qr_side(version); 2]));
    let sides = rmqr_tables::WIDTH.into_iter().zip(rmqr_tables::HEIGHT);
    let rmqr = sides.map(|(columns, rows)| (Kind::RmQr, [columns, rows]));
    let han_xin = han_xin::VERSIONS.map(|version| (Kind::HanXin, [han_xin::size(version); 2]));
    let square = compact.chain(full).chain(qr).chain(han_xin);
    data_matrix.chain(square).chain(rmqr)
}

/// The modules, row by row, that all symbols of one kind and size have dark (`Some(true)`) or
/// light.
fn known(kind: Kind, [columns, rows]: [usize; 2]) -> Vec<Option<bool>> {
    if kind == Kind::HanXin {
        return han_xin::shared(columns);
    }
    let module = |x: usize, y: usize| match kind {
        Kind::DataMatrix([across, along]) => {
            let (x, y) = (x % (across + 2), y % (along + 2));
            if x == 0 || y == along + 1 {
                Some(true)
            } else if y == 0 {
                Some(x.is_multiple_of(2))
            } else {
                (x == across + 1).then_some(!y.is_multiple_of(2))
            }
        }
        Kind::CompactAztec | Kind::FullAztec => {
            let [x, y] = [x, y].map(|v| v.abs_diff(columns / 2));
            let ring = x.max(y);
            let full = kind == Kind::FullAztec;
            if ring <= if full { 6 } else { 4 } {
                Some(ring.is_multiple_of(2))
            } else if full && (x.is_multiple_of(16) || y.is_multiple_of(16)) {
                // The reference grid.
                Some((x + y).is_multiple_of(2))
            } else {
                None
            }
        }
        Kind::Qr => {
            let square = |x: usize, y: usize| x.abs_diff(3).max(y.abs_diff(3));
            // The place in the finder pattern of the nearest corner.
            let near = [(x, columns), (y, rows)].map(|(v, n)| v.min(n - 1 - v));
            let last = [x, y].map(|v| v.abs_diff(columns - 7));
            let alignment = last[0].max(last[1]);
            if near[0].max(near[1]) < 8 && (x < 8 || y < 8) {
                Some(!matches!(square(near[0], near[1]), 2 | 4))
            } else if x == 6 || y == 6 {
                Some((x + y).is_multiple_of(2))
            } else {
                (columns > 21 && alignment <= 2).then_some(alignment != 1)
            }
        }
        Kind::RmQr => rmqr::shared(columns, rows, x, y),
        Kind::HanXin => None,
    };
    let modules = 0..columns * rows;
    modules
        .map(|at| module(at % columns, at / columns))
        .collect()
}

impl Layout {
    fn new(kind: Kind, size: [usize; 2]) -> Self {
        let [columns, rows] = size;
        let stride = columns + 6;
        let mut plane = vec![0.; stride * (rows + 6)];
        // Counted from the light modules around the symbol.
        let mut centers = Vec::new();
        let known = known(kind, size);
        for (at, &dark) in known.iter().enumerate() {
            let [x, y] = [at % columns, at / columns];
            plane[(y + 3) * stride + x + 3] = dark.map_or(0.5, |dark| f32::from(u8::from(dark)));
            if dark.is_some() {
                centers.push([x + 1, y + 1]);
            }
        }
        let shared = centers.len();
        centers.extend((0..columns + 2).flat_map(|x| [[x, 0], [x, rows + 1]]));
        centers.extend((1..=rows).flat_map(|y| [[0, y], [columns + 1, y]]));
        let weights = weights(BLUR);
        let darkness = |[x, y]: [usize; 2]| -> f32 {
            let rows = weights.iter().zip(plane[y * stride + x..].chunks(stride));
            rows.map(|(share, row)| share * blur::dot(&weights, &row[..5]))
                .sum()
        };
        let picture = centers
            .into_iter()
            .map(|at| (at.map(|v| usize_f32(v) - 0.5), darkness(at)));
        Self {
            kind,
            size,
            picture: picture.collect(),
            shared,
            known,
        }
    }

    /// The corners in modules that an outline shows: a line with light modules seems to end
    /// within them.
    fn corners(&self) -> [Point; 4] {
        let [columns, rows] = self.size.map(usize_f32);
        let [left, top, right, bottom] = match self.kind {
            Kind::DataMatrix(_) => [0., INSIDE, INSIDE, 0.],
            Kind::CompactAztec | Kind::FullAztec | Kind::RmQr => [INSIDE; 4],
            Kind::Qr | Kind::HanXin => [0.; 4],
        };
        rectangle([left, top, columns - right, rows - bottom])
    }

    /// The symbol with these modules, in any orientation that the shared ones leave open.
    fn decode(&self, modules: &[bool]) -> Option<Payload> {
        let [columns, rows] = self.size;
        let transposed = (0..columns * rows).map(|at| modules[(at % rows) * columns + at / rows]);
        match self.kind {
            Kind::DataMatrix(_) => {
                datamatrix::decode_matrix(modules, columns, rows).or_else(|| {
                    // Mirrored at the other diagonal, which keeps the solid lines.
                    let mirrored: Vec<bool> = transposed.rev().collect();
                    datamatrix::decode_matrix(&mirrored, rows, columns)
                })
            }
            Kind::CompactAztec | Kind::FullAztec => (0..8).find_map(|side| {
                let turned = rotate(modules, columns, side % 4, side >= 4);
                aztec::decode_matrix(&turned, columns)
            }),
            Kind::Qr => qr::decode_matrix(modules, columns)
                .or_else(|| qr::decode_matrix(&transposed.collect::<Vec<_>>(), columns)),
            Kind::RmQr => rmqr::decode_matrix(modules, columns, rows),
            Kind::HanXin => han_xin::decode_matrix(modules, columns),
        }
    }
}

/// The line of the gray levels at `grid` over the darkness in `picture`.
fn line(image: Gray<'_>, grid: &Grid, picture: &[Center]) -> Line {
    let level = |&([x, y], dark): &Center| Some((dark, image.projected(grid, x, y)?));
    let levels: Vec<(f32, f32)> = picture.iter().filter_map(level).collect();
    Line::through(levels.iter().copied())
}

/// How often the corners of `quad` must be passed on for its last two sides, from corner 2 over
/// corner 3 to corner 0, to be the darkest that meet, as the solid lines of a Data Matrix symbol.
fn solid_turn(image: Gray<'_>, quad: &[Point; 4]) -> usize {
    /// Places along a side, and how far inside it they lie, as a share of the shorter side and
    /// at most in pixels, the least size of a module.
    const PLACES: usize = 16;
    const DEPTH: f32 = 0.03;
    const DEEPEST: f32 = MODULES.start;
    let lengths = sides(quad);
    let shorter = lengths[0].min(lengths[1]);
    let [across, down] = lengths.map(|length| length / shorter);
    let depth = DEPTH.min(DEEPEST / shorter);
    let Some(grid) = homography(rectangle([0., 0., across, down]), *quad) else {
        return 0;
    };
    let light: [f32; 4] = std::array::from_fn(|side| {
        let level = |i: usize| {
            let along = (usize_f32(i) + 0.5) / usize_f32(PLACES);
            let [x, y] = match side {
                0 => [along * across, depth],
                1 => [across - depth, along * down],
                2 => [along * across, down - depth],
                _ => [depth, along * down],
            };
            image.projected(&grid, x, y).unwrap_or(255.)
        };
        (0..PLACES).map(level).sum()
    });
    let lines = |turn: usize| light[(turn + 2) % 4] + light[(turn + 3) % 4];
    let darkest = (0..4).min_by(|&a, &b| lines(a).total_cmp(&lines(b)));
    darkest.unwrap_or(0)
}

/// Reads the symbols of an image from their outlines.
pub struct Reader {
    /// Whether the last outline looked like a symbol that did not decode.
    pub near_miss: bool,
    /// What is left of [`WORK`] and of [`QR_WORK`].
    work: usize,
    qr_work: usize,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            near_miss: false,
            work: WORK,
            qr_work: QR_WORK,
        }
    }
}

impl Reader {
    /// Reads a symbol of `formats` that fills the `blob` of `image`, a photo or a copy of it.
    pub fn read(&mut self, image: Gray<'_>, blob: &Blob, formats: u64) -> Option<Detection> {
        self.near_miss = false;
        // Only Data Matrix has solid sides.
        let is_solid = formats & Format::DataMatrix as u64 != 0;
        let with_solid_turn = |quad: [Point; 4]| {
            let turn = is_solid.then(|| solid_turn(image, &quad));
            (quad, turn)
        };
        let outlines = blob.outlines(image).into_iter().map(with_solid_turn);
        let outlines: Vec<_> = outlines.collect();
        let work = self.work;
        for (pose, formats) in POSES
            .iter()
            .zip([formats, formats & Format::DataMatrix as u64])
        {
            // The outlines from their corner `turn` on that a symbol may fill.
            let quads = |kind: Kind, size: [usize; 2], turn: usize| {
                outlines.iter().filter_map(move |(quad, solid)| {
                    let quad = std::array::from_fn(|i| quad[(turn + i) % 4]);
                    let [across, down] = sides(&quad);
                    let is_likely = match kind {
                        Kind::DataMatrix(_) => {
                            Some(turn) == *solid || across.min(down) < pose.unclear
                        }
                        Kind::CompactAztec | Kind::FullAztec => turn == 0,
                        Kind::Qr | Kind::RmQr | Kind::HanXin => true,
                    };
                    let [x, y] = [across / usize_f32(size[0]), down / usize_f32(size[1])];
                    let fits = MODULES.contains(&x)
                        && MODULES.contains(&y)
                        && pose.stretched.contains(&(x.max(y) / x.min(y)));
                    (is_likely && fits).then_some(quad)
                })
            };
            let mut found = Vec::new();
            for (kind, size, layout) in LAYOUTS.iter() {
                if formats & kind.format() as u64 == 0 {
                    continue;
                }
                let rough = match kind {
                    Kind::DataMatrix(_) => pose.rough,
                    _ => ROUGH_LIKENESS,
                };
                for turn in 0..4 {
                    let rated = quads(*kind, *size, turn).filter_map(|quad| {
                        let layout = layout.get_or_init(|| Layout::new(*kind, *size));
                        let grid = homography(layout.corners(), quad)?;
                        let shared = &layout.picture[..layout.shared];
                        Some((line(image, &grid, shared).likeness, layout, grid))
                    });
                    let best = rated.max_by(|a, b| a.0.total_cmp(&b.0));
                    found.extend(best.filter(|best| best.0 > rough));
                }
            }
            if let Some(read) = read_likely(image, &mut found, &mut self.work) {
                self.work = work;
                return Some(read);
            }
            self.near_miss |= found.first().is_some_and(is_alike);
        }
        None
    }

    /// Reads the QR Code with these finder patterns in `image`.
    pub fn read_between(&mut self, image: Gray<'_>, triple: &FinderTriple) -> Option<Detection> {
        let [middle, across, down] = triple.centers;
        let opposite = [0, 1].map(|i| across[i] + down[i] - middle[i]);
        let distance = |to: Point| (to[0] - middle[0]).hypot(to[1] - middle[1]);
        let modules = distance(across).midpoint(distance(down)) / triple.module;
        let likely = |side: f32| MISJUDGED.contains(&((side - 7.) / modules));
        self.read_code(image, likely, 3.5, &[[middle, across, opposite, down]])
    }

    /// Reads the QR Code that fills the `quad` of `image`, from any of its corners on.
    pub fn read_within(&mut self, image: Gray<'_>, quad: &[Point; 4]) -> Option<Detection> {
        let length = |to: Point| (to[0] - quad[0][0]).hypot(to[1] - quad[0][1]);
        let widest = length(quad[1]).min(length(quad[3])) / MODULES.start;
        let turned = |turn: usize| std::array::from_fn(|i| quad[(turn + i) % 4]);
        let quads: [_; 4] = std::array::from_fn(turned);
        self.read_code(image, |side| side <= widest, 0., &quads)
    }

    /// Reads the symbol of one kind that has one of these sizes and lies on its grid.
    pub(crate) fn read_on_grids(
        &mut self,
        image: Gray<'_>,
        kind: Kind,
        grids: impl Iterator<Item = ([usize; 2], Grid)>,
    ) -> Option<Detection> {
        let found = grids.filter_map(|(size, grid)| {
            let mut layouts = LAYOUTS.iter();
            let (.., layout) = layouts.find(|layout| (layout.0, layout.1) == (kind, size))?;
            let layout = layout.get_or_init(|| Layout::new(kind, size));
            let shared = &layout.picture[..layout.shared];
            Some((line(image, &grid, shared).likeness, layout, grid))
        });
        let mut found = found.collect();
        let mut left = self.qr_work;
        let read = read_likely(image, &mut found, &mut left);
        if read.is_none() {
            self.qr_work = left;
        }
        read
    }

    /// Reads the QR Code with a number of modules that `fits` and with the places `inset`
    /// modules from its corners at those of one of `quads`.
    fn read_code(
        &mut self,
        image: Gray<'_>,
        fits: impl Fn(f32) -> bool,
        inset: f32,
        quads: &[[Point; 4]],
    ) -> Option<Detection> {
        let sides = QR_VERSIONS
            .map(qr_side)
            .filter(|&side| fits(usize_f32(side)));
        let grids = sides.flat_map(|side| {
            let last = usize_f32(side) - inset;
            let places = rectangle([inset, inset, last, last]);
            let on = move |&quad: &[Point; 4]| Some(([side; 2], homography(places, quad)?));
            quads.iter().filter_map(on)
        });
        self.read_on_grids(image, Kind::Qr, grids)
    }
}

/// A symbol with its likeness and grid.
type Found<'a> = (f32, &'a Layout, Grid);

/// Whether the shared modules of a placed symbol look like the image.
fn is_alike((likeness, layout, _): &Found<'_>) -> bool {
    *likeness >= layout.kind.likeness()
}

/// Reads one of the symbols `found` and leaves the likeliest, once placed, first.
fn read_likely(image: Gray<'_>, found: &mut Vec<Found<'_>>, work: &mut usize) -> Option<Detection> {
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(TRIED);
    for (likeness, layout, grid) in &mut *found {
        *likeness = aligned(image, layout, grid);
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut alike = found.iter().take(READ).filter(|found| is_alike(found));
    alike.find_map(|&(_, layout, grid)| read_on(image, layout, grid, work))
}

/// Moves the `grid` to where the image looks most like the shared modules and tells how much
/// it does there.
fn aligned(image: Gray<'_>, layout: &Layout, grid: &mut Grid) -> f32 {
    for _ in 0..STEPS {
        let line = line(image, grid, &layout.picture);
        let level = |&(at, dark): &Center| (at, line.light - line.contrast * dark);
        let picture: Vec<Center> = layout.picture.iter().map(level).collect();
        match placed(image, grid, layout.size, &picture) {
            Some(placed) => *grid = placed,
            None => return 0.,
        }
    }
    line(image, grid, &layout.picture).likeness
}

/// Reads the symbol of `layout` near `grid` from the modules that explain its gray levels.
/// Every fit of the modules places the grid of the next.
fn read_on(
    image: Gray<'_>,
    layout: &Layout,
    mut grid: Grid,
    work: &mut usize,
) -> Option<Detection> {
    let mut before = None;
    let [columns, rows] = layout.size.map(usize_f32);
    let modules = layout.size[0] * layout.size[1];
    for _ in 0..FITS.min(*work / 2 / modules) {
        *work -= modules;
        let level =
            |x: isize, y: isize| image.projected(&grid, isize_f32(x) + 0.5, isize_f32(y) + 0.5);
        let known = |x: usize, y: usize| layout.known[y * layout.size[0] + x];
        let fit = fit(layout.size, level, known, before.as_ref(), false)?;
        if fit.left > UNEXPLAINED {
            return None;
        }
        let modules: Vec<bool> = fit.modules.iter().map(|&dark| dark > 0.5).collect();
        if let Some(read) = layout.decode(&modules) {
            let polygon = rectangle([0., 0., columns, rows]).map(|[x, y]| map(&grid, x, y));
            return Some(Detection {
                error: fit.left,
                ..Detection::from_payload(layout.kind.format(), read, polygon, 1)
            });
        }
        let undecided = fit.modules.iter().filter(|&dark| UNDECIDED.contains(dark));
        if usize_f32(undecided.count()) > MOST_UNDECIDED * usize_f32(modules.len()) {
            return None;
        }
        grid = placed(image, &grid, layout.size, &fit.picture)?;
        before = Some(fit);
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::multiformat::aztec_detect::reference_grid_tests::{SIDE as GRID_SIDE, module};
    use crate::multiformat::aztec_detect::upscale::tests::{
        ROWS as AZTEC_ROWS, TEXT as AZTEC_TEXT,
    };
    use crate::multiformat::dm_gray::tests::ROWS as SQUARE;
    use crate::multiformat::formats::{AZTEC, DATA_MATRIX, HAN_XIN, QR_CODE, RMQR_CODE};
    use crate::multiformat::numeric::{f32_u8, f32_usize};
    use crate::multiformat::qr_detect::policy_tests::TAPIRSCAN;
    use crate::multiformat::small_symbols::find;

    const FORMATS: u64 = AZTEC | DATA_MATRIX | QR_CODE;
    const SIDE: usize = 120;
    const CENTRE: Point = [62.3, 57.8];

    /// "TAPIR-RECT-7", a symbol of 36 x 12 modules in two regions.
    const RECTANGLE: [&str; 12] = [
        "101010101010101010101010101010101010",
        "101100001010011011111110100101001011",
        "101001001111110100101110010011011110",
        "100000101100000011111100000010011111",
        "101101011001000000110001101000101110",
        "100100111101010001111010110101100001",
        "101000011111111010101111101010100010",
        "100000111010001001100111111101111001",
        "101001101010111000111000011000001010",
        "100101000101001111101101110010000001",
        "101000101000001010111011111111110010",
        "111111111111111111111111111111111111",
    ];

    /// "TAPIRSCAN" as an rMQR symbol of 43 x 11 modules.
    const LONG: [&str; 11] = [
        "1111111010101010101011101010101010101010111",
        "1000001010001001100010110110010011110111101",
        "1011101000110010101011101011110101010000111",
        "1011101001011011000010010100100010001111010",
        "1011101000011000100001111111101110010110011",
        "1000001010101101101000010000110100000010000",
        "1111111011000110101111000111001101001111111",
        "0000000011011110101000110101111011000110001",
        "1111001111111001000011101001011001010110101",
        "1011000001000010000010100110001111110010001",
        "1110101010101010101011101010101010101011111",
    ];

    /// "TAPIRSCAN" as a Han Xin symbol of version 1.
    pub(crate) const HAN_XIN_ROWS: [&str; 23] = [
        "11111110101110101111111",
        "10000000001010000000001",
        "10111110100110001111101",
        "10100000110001000000101",
        "10101110011110101110101",
        "10101110111100101110101",
        "10101110010001001110101",
        "00000000110000100000000",
        "00010101100000001000000",
        "00110001100100010110111",
        "01100001001110011010100",
        "00100000011110111001101",
        "01010101001111101010100",
        "01100101011011000011110",
        "00000010011010110101000",
        "00000000111100100000000",
        "11111110010100001110101",
        "00000010111011101110101",
        "11111010101101001110101",
        "00001010001101100000101",
        "11101010010101101111101",
        "11101010000101000000001",
        "11101010101010101111111",
    ];

    /// The symbol `rows` with modules of `size` pixels, blurred by a Gaussian of `blur`
    /// modules and turned by `turn` radians around [`CENTRE`].
    fn photo(rows: &[&str], size: f32, blur: f32, turn: f32) -> Vec<u8> {
        tilted(rows, [size; 2], blur * size, turn)
    }

    /// The same with modules of this width and height, blurred by `sigma` pixels.
    fn tilted(rows: &[&str], size: [f32; 2], sigma: f32, turn: f32) -> Vec<u8> {
        let (sin, cos) = turn.sin_cos();
        let extent = [rows[0].len(), rows.len()].map(usize_f32);
        let module = |x: f32, y: f32| {
            let [x, y] = [x - CENTRE[0], y - CENTRE[1]];
            let column = (x * cos + y * sin) / size[0] + extent[0] / 2.;
            let row = (y * cos - x * sin) / size[1] + extent[1] / 2.;
            (0. ..extent[0]).contains(&column)
                && (0. ..extent[1]).contains(&row)
                && rows[f32_usize(row)].as_bytes()[f32_usize(column)] == b'1'
        };
        // Eight equal shares of the Gaussian.
        let shares = [-1.53, -0.89, -0.49, -0.16, 0.16, 0.49, 0.89, 1.53];
        let part = |i: usize| shares[i] * sigma + 0.5;
        (0..SIDE * SIDE)
            .map(|i| {
                let (x, y) = (usize_f32(i % SIDE), usize_f32(i / SIDE));
                let dark = (0..64).filter(|k| module(x + part(k % 8), y + part(k / 8)));
                f32_u8(215. - 170. * usize_f32(dark.count()) / 64.)
            })
            .collect()
    }

    fn square(pixels: &[u8]) -> Gray<'_> {
        Gray::new(pixels, SIDE, SIDE)
    }

    fn read_all(pixels: &[u8], formats: u64) -> Vec<Option<Detection>> {
        let blobs = find(pixels, SIDE, SIDE);
        let blobs = blobs.iter().filter(|blob| blob.textured);
        blobs
            .map(|blob| Reader::default().read(square(pixels), blob, formats))
            .collect()
    }

    /// The text, after a check that the polygon has the symbol's `size` around [`CENTRE`].
    fn only(pixels: &[u8], formats: u64, size: [f32; 2]) -> String {
        let mut reads = read_all(pixels, formats);
        assert_eq!(reads.len(), 1);
        let read = reads.remove(0).unwrap();
        for axis in [0, 1] {
            let middle: f32 = read.polygon.iter().map(|p| p[axis] / 4.).sum();
            assert!((middle - CENTRE[axis]).abs() < 0.5, "{middle}");
        }
        for [x, y] in read.polygon {
            let far = (x - CENTRE[0]).hypot(y - CENTRE[1]);
            assert!((far - size[0].hypot(size[1]) / 2.).abs() < 1., "{far}");
        }
        read.text
    }

    #[test]
    fn small_blurred_symbols_read_at_any_angle() {
        for turn in [0., 0.4, 1.9, 3.3, 5.] {
            let square = photo(&SQUARE, 1.6, 0.4, turn);
            assert_eq!(only(&square, FORMATS, [25.6; 2]), "TAPIRSCAN-DM-42");
            let rectangle = photo(&RECTANGLE, 1.7, 0.35, turn);
            assert_eq!(only(&rectangle, FORMATS, [61.2, 20.4]), "TAPIR-RECT-7");
            let aztec = photo(&AZTEC_ROWS, 1.6, 0.4, turn);
            assert_eq!(only(&aztec, FORMATS, [43.2; 2]), AZTEC_TEXT);
            let qr = photo(&TAPIRSCAN, 1.6, 0.4, turn);
            assert_eq!(only(&qr, FORMATS, [33.6; 2]), "TAPIRSCAN");
            let rmqr = photo(&LONG, 1.8, 0.35, turn);
            assert_eq!(only(&rmqr, RMQR_CODE, [77.4, 19.8]), "TAPIRSCAN");
            let han_xin = photo(&HAN_XIN_ROWS, 1.6, 0.4, turn);
            assert_eq!(only(&han_xin, HAN_XIN, [36.8; 2]), "TAPIRSCAN");
        }
    }

    #[test]
    fn a_data_matrix_symbol_on_a_tilted_package_reads() {
        for turn in [0., 0.7, 2.2, 3.9, 5.4] {
            for size in [[2.9, 1.7], [1.7, 2.9]] {
                let reads = read_all(&tilted(&SQUARE, size, 0.6, turn), FORMATS);
                let read = reads[0].as_ref().unwrap();
                assert_eq!(read.text, "TAPIRSCAN-DM-42");
                for axis in [0, 1] {
                    let middle: f32 = read.polygon.iter().map(|p| p[axis] / 4.).sum();
                    assert!((middle - CENTRE[axis]).abs() < 1.5, "{middle}");
                }
            }
        }
    }

    #[test]
    fn the_solid_lines_of_a_large_symbol_show_from_any_corner() {
        const MODULES: usize = 72;
        let rows: Vec<String> = (0..MODULES)
            .map(|y| {
                let dark = |x: usize| match (x, y) {
                    (0, _) | (_, 71) => true,
                    (_, 0) => x.is_multiple_of(2),
                    (71, _) => y % 2 == 1,
                    _ => (x * x + 3 * y) % 5 < 2,
                };
                (0..MODULES)
                    .map(|x| if dark(x) { '1' } else { '0' })
                    .collect()
            })
            .collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let pixels = photo(&rows, 1.2, 0.4, 0.);
        let far = 0.6 * usize_f32(MODULES);
        let corners = [[-far, -far], [far, -far], [far, far], [-far, far]]
            .map(|corner| [0, 1].map(|axis| CENTRE[axis] + corner[axis]));
        for turn in 0..4 {
            let quad = std::array::from_fn(|i| corners[(i + 4 - turn) % 4]);
            assert_eq!(solid_turn(square(&pixels), &quad), turn);
        }
    }

    #[test]
    fn a_tiny_symbol_reads_where_blur_hides_its_solid_lines() {
        for (size, turn) in [(1.1, 1.6), (1.1, 3.2), (1.3, 0.)] {
            let reads = read_all(&photo(&RECTANGLE, size, 0.4, turn), FORMATS);
            assert_eq!(reads[0].as_ref().unwrap().text, "TAPIR-RECT-7");
        }
    }

    #[test]
    fn a_mirrored_square_symbol_reads() {
        let mirrored = |rows: &[&str]| -> Vec<String> {
            rows.iter().map(|row| row.chars().rev().collect()).collect()
        };
        for (rows, text) in [
            (mirrored(&SQUARE), "TAPIRSCAN-DM-42"),
            (mirrored(&AZTEC_ROWS), AZTEC_TEXT),
            (mirrored(&TAPIRSCAN), "TAPIRSCAN"),
        ] {
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            let size = [rows[0].len(), rows.len()].map(|n| 1.7 * usize_f32(n));
            assert_eq!(only(&photo(&rows, 1.7, 0.35, 0.4), FORMATS, size), text);
        }
    }

    #[test]
    fn rmqr_and_han_xin_symbols_have_their_shared_modules() {
        let symbols = [(Kind::RmQr, &LONG[..]), (Kind::HanXin, &HAN_XIN_ROWS)];
        for (kind, rows) in symbols {
            let modules: Vec<bool> = rows.concat().bytes().map(|b| b == b'1').collect();
            let known = known(kind, [rows[0].len(), rows.len()]);
            assert_eq!(known.len(), modules.len());
            let count = known.iter().flatten().count();
            assert!((150..300).contains(&count), "{count}");
            for (known, dark) in known.into_iter().zip(modules) {
                assert!(known.is_none_or(|known| known == dark));
            }
        }
    }

    #[test]
    fn the_reference_grid_of_an_aztec_symbol_is_shared() {
        let known = known(Kind::FullAztec, [GRID_SIDE; 2]);
        for (at, known) in known.into_iter().enumerate() {
            let (x, y) = (at % GRID_SIDE, at / GRID_SIDE);
            let is_line = |v: usize| v.abs_diff(GRID_SIDE / 2).is_multiple_of(16);
            assert!(known.is_none_or(|dark| dark == module(x, y)), "{x} {y}");
            assert!(known.is_some() || !(is_line(x) || is_line(y)), "{x} {y}");
        }
    }

    #[test]
    fn only_unread_symbols_take_from_the_work_left() {
        let read = |rows: &[&str], work: usize| {
            let pixels = photo(rows, 1.6, 0.4, 0.4);
            let blob = &find(&pixels, SIDE, SIDE)[0];
            let mut reader = Reader {
                work,
                ..Reader::default()
            };
            let read = reader.read(square(&pixels), blob, DATA_MATRIX);
            (read.is_some(), reader.work, reader.near_miss)
        };
        assert_eq!(read(&SQUARE, WORK), (true, WORK, false));
        // Half of it is one module short of the symbol.
        let (is_read, _, near_miss) = read(&SQUARE, 2 * 16 * 16 - 1);
        assert!(!is_read && near_miss);
        // The borders around other rows of data.
        let mut mixed = SQUARE;
        mixed[1..15].rotate_left(6);
        let (is_read, left, near_miss) = read(&mixed, WORK);
        let most = POSES.len() * READ * FITS * 256;
        assert!(
            !is_read && near_miss && (WORK - most..WORK).contains(&left),
            "{left}"
        );
    }

    /// Finder patterns as [`photo`] places those of "TAPIRSCAN", each `off` pixels away.
    fn finders(module: f32, turn: f32, off: [Point; 3]) -> FinderTriple {
        let (sin, cos) = turn.sin_cos();
        let far = 7. * module;
        let mut centers = [[-far, -far], [far, -far], [-far, far]]
            .map(|[x, y]| [CENTRE[0] + x * cos - y * sin, CENTRE[1] + x * sin + y * cos]);
        for (center, off) in centers.iter_mut().zip(off) {
            *center = [center[0] + off[0], center[1] + off[1]];
        }
        FinderTriple { centers, module }
    }

    #[test]
    fn a_blurred_code_reads_between_its_finders() {
        for (module, turn) in [(1.4, 0.2), (2.5, 1.1), (4., 3.7)] {
            let pixels = photo(&TAPIRSCAN, module, 0.6, turn);
            // Places and modules as roughly as they are found.
            let mut triple = finders(module, turn, [[0.4, -0.3], [-0.5, 0.2], [0.3, 0.5]]);
            triple.module *= 1.15;
            let mut reader = Reader::default();
            let read = reader.read_between(square(&pixels), &triple).unwrap();
            assert_eq!(
                (read.text.as_str(), read.format),
                ("TAPIRSCAN", Format::QrCode)
            );
            assert_eq!(reader.qr_work, QR_WORK);
        }
    }

    #[test]
    fn a_blurred_code_reads_within_its_region_from_any_corner_on() {
        let pixels = photo(&TAPIRSCAN, 2., 0.6, 0.8);
        // The centers of the finder patterns lie 7 modules from the middle, the corners 10.5.
        let [middle, across, down] = finders(3., 0.8, [[0.; 2]; 3]).centers;
        let opposite = [0, 1].map(|i| across[i] + down[i] - middle[i]);
        let mut quad = [middle, across, opposite, down];
        for _ in 0..4 {
            let read = Reader::default().read_within(square(&pixels), &quad);
            assert_eq!(read.unwrap().text, "TAPIRSCAN");
            quad.rotate_left(1);
        }
    }

    #[test]
    fn unread_finders_take_from_the_work_left_for_them() {
        // The finder patterns of a code with rows of data in another order.
        let mut mixed = TAPIRSCAN;
        mixed[9..13].rotate_left(2);
        let pixels = photo(&mixed, 2.5, 0.4, 0.3);
        let mut reader = Reader::default();
        let triple = finders(2.5, 0.3, [[0.; 2]; 3]);
        assert!(reader.read_between(square(&pixels), &triple).is_none());
        assert!(reader.qr_work < QR_WORK && reader.work == WORK);
        reader.qr_work = 0;
        let pixels = photo(&TAPIRSCAN, 2.5, 0.4, 0.3);
        assert!(reader.read_between(square(&pixels), &triple).is_none());
    }

    #[test]
    fn only_the_formats_asked_for_are_read() {
        let pixels = photo(&SQUARE, 1.6, 0.4, 0.4);
        let reads = read_all(&pixels, AZTEC | QR_CODE);
        assert!(!reads.is_empty() && reads.iter().all(Option::is_none));
    }

    #[test]
    fn modules_without_borders_are_no_symbol() {
        // The modules of a symbol, out of their order.
        let rows: Vec<String> = (0..16)
            .map(|y| (0..16).map(move |x| &SQUARE[(7 * y + 3 * x) % 16][(5 * x + y) % 16..][..1]))
            .map(Iterator::collect)
            .collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        let pixels = photo(&rows, 1.6, 0.4, 0.4);
        let reads = read_all(&pixels, FORMATS);
        assert!(!reads.is_empty() && reads.iter().all(Option::is_none));
        let mut reader = Reader::default();
        let blob = &find(&pixels, SIDE, SIDE)[0];
        assert!(reader.read(square(&pixels), blob, FORMATS).is_none());
        assert!(!reader.near_miss);
    }
}
