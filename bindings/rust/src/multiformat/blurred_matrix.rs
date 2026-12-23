//! Data Matrix, Aztec and QR symbols whose small modules blur into each other, read from
//! the outline of the symbol.
//!
//! No threshold separates such modules, and the lines and rings that the readers search for
//! are lost with them. The outline of the symbol is still known to half a module. Of the
//! symbols of every size that fit into it, the printed one has its borders, timing or
//! finder modules where the image is dark; they tell the size and place the grid, and
//! [`fit`] finds the modules between them.
//!
//! On a reduced copy of an image, larger symbols whose borders are cut look the same.
//! QR Codes of any size are read in the same way between three finder patterns or within a
//! region that another reader found.
use crate::multiformat::aztec_detect::rotate;
use crate::multiformat::formats::{AZTEC, DATA_MATRIX, QR_CODE};
use crate::multiformat::gray_sample::Frame;
use crate::multiformat::module_fit::{Center, Line, fit, placed, rectangle, weights};
use crate::multiformat::numeric::{isize_f32, usize_f32};
use crate::multiformat::qr::Payload;
use crate::multiformat::qr_detect::{FinderTriple, homography, map};
use crate::multiformat::small_symbols::Blob;
use crate::multiformat::{Detection, aztec, datamatrix, qr};
use std::cell::OnceCell;

type Point = [f32; 2];
type Grid = [f32; 8];

/// Side of a module in pixels.
const MODULES: std::ops::Range<f32> = 1.0..4.0;
/// How many times longer than wide the modules may look in an outline.
const LONGEST: f32 = 1.3;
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
/// Least correlation of the shared modules with the image in an outline.
const ROUGH_LIKENESS: f32 = 0.2;
/// Fits of the modules of a symbol. Its error correction decides on those that the fits
/// leave between dark and light.
const FITS: usize = 10;
/// Modules that the fits of unread symbols in an image may take. Every layout takes half of
/// the rest at most.
const WORK: usize = 60_000;
/// The same for QR Codes read between finder patterns or within a region.
const QR_WORK: usize = 300_000;
/// Largest share of the contrast that the modules may leave unexplained.
const UNEXPLAINED: f32 = 0.15;
/// The distance of finder patterns over its measure in modules.
const MISJUDGED: std::ops::Range<f32> = 0.75..1.35;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// With the columns and rows of data in one of its regions.
    DataMatrix([usize; 2]),
    CompactAztec,
    FullAztec,
    Qr,
}

impl Kind {
    /// Its flag and name.
    fn format(self) -> (u64, &'static str) {
        match self {
            Kind::DataMatrix(_) => (DATA_MATRIX, "DataMatrix"),
            Kind::CompactAztec | Kind::FullAztec => (AZTEC, "Aztec"),
            Kind::Qr => (QR_CODE, "QRCode"),
        }
    }

    /// Least correlation of the shared modules with the image once they are placed. More print
    /// looks like the border of a Data Matrix symbol than like finder patterns.
    fn likeness(self) -> f32 {
        match self {
            Kind::DataMatrix(_) => 0.9,
            Kind::CompactAztec | Kind::FullAztec | Kind::Qr => 0.85,
        }
    }
}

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
    let qr = (1..=40).map(|version| (Kind::Qr, [17 + 4 * version; 2]));
    data_matrix.chain(compact).chain(full).chain(qr)
}

/// Whether all symbols of one kind and size have a dark (`Some(true)`) or a light module
/// at `x` and `y`.
fn shared(kind: Kind, [columns, rows]: [usize; 2], x: usize, y: usize) -> Option<bool> {
    match kind {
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
    }
}

impl Layout {
    fn new(kind: Kind, size: [usize; 2]) -> Self {
        let [columns, rows] = size;
        let stride = columns + 6;
        let mut plane = vec![0.; stride * (rows + 6)];
        // Counted from the light modules around the symbol.
        let mut centers = Vec::new();
        for at in 0..columns * rows {
            let [x, y] = [at % columns, at / columns];
            let dark = shared(kind, size, x, y);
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
            rows.map(|(share, row)| share * crate::multiformat::blur::dot(&weights, &row[..5]))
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
        }
    }

    /// The corners in modules that an outline shows: a line with light modules seems to end
    /// within them.
    fn corners(&self) -> [Point; 4] {
        let [columns, rows] = self.size.map(usize_f32);
        let [left, top, right, bottom] = match self.kind {
            Kind::DataMatrix(_) => [0., INSIDE, INSIDE, 0.],
            Kind::CompactAztec | Kind::FullAztec => [INSIDE; 4],
            Kind::Qr => [0.; 4],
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
        }
    }
}

/// The line of the gray levels at `grid` over the darkness in `picture`.
fn line(frame: &Frame<'_>, grid: &Grid, picture: &[Center]) -> Line {
    let level = |&([x, y], dark): &Center| Some((dark, frame.at(grid, x, y)?));
    let levels: Vec<(f32, f32)> = picture.iter().filter_map(level).collect();
    Line::through(levels.iter().copied())
}

/// Reads the symbols of an image from their outlines.
pub struct Reader {
    /// What is left of [`WORK`] and of [`QR_WORK`].
    work: usize,
    qr_work: usize,
    /// All symbols. Their modules are laid out for the first outline that they fit.
    layouts: Vec<(Kind, [usize; 2], OnceCell<Layout>)>,
}

impl Default for Reader {
    fn default() -> Self {
        let layouts = symbols().map(|(kind, size)| (kind, size, OnceCell::new()));
        Self {
            work: WORK,
            qr_work: QR_WORK,
            layouts: layouts.collect(),
        }
    }
}

impl Reader {
    /// Reads a symbol of `formats` that fills the `blob` of `gray`, the image or a copy of it.
    #[must_use]
    pub fn read(
        &mut self,
        gray: &[u8],
        [width, height]: [usize; 2],
        blob: &Blob,
        formats: u64,
    ) -> Option<Detection> {
        let frame = &Frame {
            gray,
            width,
            height,
        };
        let outlines = blob.outlines(frame);
        let fits = |size: [usize; 2], quad: &[Point; 4]| {
            let side = |i: usize| (quad[i][0] - quad[0][0]).hypot(quad[i][1] - quad[0][1]);
            let [x, y] = [side(1) / usize_f32(size[0]), side(3) / usize_f32(size[1])];
            MODULES.contains(&x) && MODULES.contains(&y) && x.max(y) < LONGEST * x.min(y)
        };
        let quads = |turn: usize| {
            let turned = move |quad: &[Point; 4]| std::array::from_fn(|i| quad[(turn + i) % 4]);
            outlines.iter().map(turned)
        };
        let layouts = self
            .layouts
            .iter()
            .filter(|(kind, _, _)| formats & kind.format().0 != 0)
            .filter(|&&(_, size, _)| (0..2).any(|turn| quads(turn).any(|quad| fits(size, &quad))))
            .map(|(kind, size, layout)| layout.get_or_init(|| Layout::new(*kind, *size)));
        let mut found = Vec::new();
        for layout in layouts {
            let turns = match layout.kind {
                Kind::CompactAztec | Kind::FullAztec => 1,
                Kind::DataMatrix(_) | Kind::Qr => 4,
            };
            let shared = &layout.picture[..layout.shared];
            for turn in 0..turns {
                let rated = quads(turn)
                    .filter(|quad| fits(layout.size, quad))
                    .filter_map(|quad| homography(layout.corners(), quad))
                    .map(|grid| (line(frame, &grid, shared).likeness, layout, grid));
                let best = rated.max_by(|a, b| a.0.total_cmp(&b.0));
                found.extend(best.filter(|best| best.0 > ROUGH_LIKENESS));
            }
        }
        let mut left = self.work;
        let read = read_likely(frame, found, &mut left);
        if read.is_none() {
            self.work = left;
        }
        read
    }

    /// Reads the QR Code with these finder patterns in `gray`.
    #[must_use]
    pub fn read_between(
        &mut self,
        gray: &[u8],
        size: [usize; 2],
        triple: &FinderTriple,
    ) -> Option<Detection> {
        let [middle, across, down] = triple.centers;
        let opposite = [0, 1].map(|i| across[i] + down[i] - middle[i]);
        let distance = |to: Point| (to[0] - middle[0]).hypot(to[1] - middle[1]);
        let modules = distance(across).midpoint(distance(down)) / triple.module;
        let likely = |side: f32| MISJUDGED.contains(&((side - 7.) / modules));
        self.read_code(gray, size, likely, 3.5, &[[middle, across, opposite, down]])
    }

    /// Reads the QR Code that fills the `quad` of `gray`, from any of its corners on.
    #[must_use]
    pub fn read_within(
        &mut self,
        gray: &[u8],
        size: [usize; 2],
        quad: &[Point; 4],
    ) -> Option<Detection> {
        let length = |to: Point| (to[0] - quad[0][0]).hypot(to[1] - quad[0][1]);
        let widest = length(quad[1]).min(length(quad[3])) / MODULES.start;
        let turned = |turn: usize| std::array::from_fn(|i| quad[(turn + i) % 4]);
        let quads: [_; 4] = std::array::from_fn(turned);
        self.read_code(gray, size, |side| side <= widest, 0., &quads)
    }

    /// Reads the QR Code with a number of modules that `fits` and with the places `inset`
    /// modules from its corners at those of one of `quads`.
    fn read_code(
        &mut self,
        gray: &[u8],
        [width, height]: [usize; 2],
        fits: impl Fn(f32) -> bool,
        inset: f32,
        quads: &[[Point; 4]],
    ) -> Option<Detection> {
        let frame = &Frame {
            gray,
            width,
            height,
        };
        let layouts = self
            .layouts
            .iter()
            .filter(|(kind, size, _)| *kind == Kind::Qr && fits(usize_f32(size[0])));
        let found = layouts.flat_map(|(kind, size, layout)| {
            let layout = layout.get_or_init(|| Layout::new(*kind, *size));
            let last = usize_f32(size[0]) - inset;
            let shared = &layout.picture[..layout.shared];
            quads.iter().filter_map(move |&quad| {
                let grid = homography(rectangle([inset, inset, last, last]), quad)?;
                Some((line(frame, &grid, shared).likeness, layout, grid))
            })
        });
        let found = found.collect();
        let mut left = self.qr_work;
        let read = read_likely(frame, found, &mut left);
        if read.is_none() {
            self.qr_work = left;
        }
        read
    }
}

/// Reads one of the symbols `found`, with their likeness and grids.
fn read_likely(
    frame: &Frame<'_>,
    mut found: Vec<(f32, &Layout, Grid)>,
    work: &mut usize,
) -> Option<Detection> {
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(TRIED);
    for (likeness, layout, grid) in &mut found {
        *likeness = aligned(frame, layout, grid);
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let is_alike = |found: &&(f32, &Layout, Grid)| found.0 >= found.1.kind.likeness();
    let mut alike = found.iter().take(READ).filter(is_alike);
    alike.find_map(|&(_, layout, grid)| read_on(frame, layout, grid, work))
}

/// Moves the `grid` to where the image looks most like the shared modules and tells how much
/// it does there.
fn aligned(frame: &Frame<'_>, layout: &Layout, grid: &mut Grid) -> f32 {
    for _ in 0..STEPS {
        let line = line(frame, grid, &layout.picture);
        let level = |&(at, dark): &Center| (at, line.light - line.contrast * dark);
        let picture: Vec<Center> = layout.picture.iter().map(level).collect();
        match placed(frame, grid, layout.size, &picture) {
            Some(placed) => *grid = placed,
            None => return 0.,
        }
    }
    line(frame, grid, &layout.picture).likeness
}

/// Reads the symbol of `layout` near `grid` from the modules that explain its gray levels.
/// Every fit of the modules places the grid of the next.
fn read_on(
    frame: &Frame<'_>,
    layout: &Layout,
    mut grid: Grid,
    work: &mut usize,
) -> Option<Detection> {
    let mut before = None;
    let [columns, rows] = layout.size.map(usize_f32);
    let modules = layout.size[0] * layout.size[1];
    for _ in 0..FITS.min(*work / 2 / modules) {
        *work -= modules;
        let level = |x: isize, y: isize| frame.at(&grid, isize_f32(x) + 0.5, isize_f32(y) + 0.5);
        let known = |x: usize, y: usize| shared(layout.kind, layout.size, x, y);
        let fit = fit(layout.size, level, known, before.as_ref(), false)?;
        if fit.left > UNEXPLAINED {
            return None;
        }
        let modules: Vec<bool> = fit.modules.iter().map(|&dark| dark > 0.5).collect();
        if let Some(read) = layout.decode(&modules) {
            let polygon = rectangle([0., 0., columns, rows]).map(|[x, y]| map(&grid, x, y));
            return Some(Detection {
                error: fit.left,
                ..Detection::from_payload(layout.kind.format().1, read, polygon, 1)
            });
        }
        grid = placed(frame, &grid, layout.size, &fit.picture)?;
        before = Some(fit);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::aztec_detect::reference_grid_tests::{SIDE as GRID_SIDE, module};
    use crate::multiformat::aztec_detect::upscale::tests::{
        ROWS as AZTEC_ROWS, TEXT as AZTEC_TEXT,
    };
    use crate::multiformat::dm_gray::tests::ROWS as SQUARE;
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

    /// The symbol `rows` with modules of `size` pixels, blurred by a Gaussian of `blur`
    /// modules and turned by `turn` radians around [`CENTRE`].
    fn photo(rows: &[&str], size: f32, blur: f32, turn: f32) -> Vec<u8> {
        let (sin, cos) = turn.sin_cos();
        let extent = [rows[0].len(), rows.len()].map(usize_f32);
        let module = |x: f32, y: f32| {
            let [x, y] = [x - CENTRE[0], y - CENTRE[1]];
            let column = (x * cos + y * sin) / size + extent[0] / 2.;
            let row = (y * cos - x * sin) / size + extent[1] / 2.;
            (0. ..extent[0]).contains(&column)
                && (0. ..extent[1]).contains(&row)
                && rows[f32_usize(row)].as_bytes()[f32_usize(column)] == b'1'
        };
        // Eight equal shares of the Gaussian.
        let shares = [-1.53, -0.89, -0.49, -0.16, 0.16, 0.49, 0.89, 1.53];
        let part = |i: usize| shares[i] * blur * size + 0.5;
        (0..SIDE * SIDE)
            .map(|i| {
                let (x, y) = (usize_f32(i % SIDE), usize_f32(i / SIDE));
                let dark = (0..64).filter(|k| module(x + part(k % 8), y + part(k / 8)));
                f32_u8(215. - 170. * usize_f32(dark.count()) / 64.)
            })
            .collect()
    }

    fn read_all(pixels: &[u8], formats: u64) -> Vec<Option<Detection>> {
        let blobs = find(pixels, SIDE, SIDE);
        let blobs = blobs.iter().filter(|blob| blob.textured);
        blobs
            .map(|blob| Reader::default().read(pixels, [SIDE; 2], blob, formats))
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
    fn the_reference_grid_of_an_aztec_symbol_is_shared() {
        for (x, y) in (0..GRID_SIDE * GRID_SIDE).map(|at| (at % GRID_SIDE, at / GRID_SIDE)) {
            let known = shared(Kind::FullAztec, [GRID_SIDE; 2], x, y);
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
            let read = reader.read(&pixels, [SIDE; 2], blob, DATA_MATRIX);
            (read.is_some(), reader.work)
        };
        assert_eq!(read(&SQUARE, WORK), (true, WORK));
        // Half of it is one module short of the symbol.
        assert!(!read(&SQUARE, 2 * 16 * 16 - 1).0);
        // The borders around other rows of data.
        let mut mixed = SQUARE;
        mixed[1..15].rotate_left(6);
        let (is_read, left) = read(&mixed, WORK);
        assert!(
            !is_read && (WORK - 2 * FITS * 256..WORK).contains(&left),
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
            let read = reader.read_between(&pixels, [SIDE; 2], &triple).unwrap();
            assert_eq!([read.text, read.format], ["TAPIRSCAN", "QRCode"]);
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
            let read = Reader::default().read_within(&pixels, [SIDE; 2], &quad);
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
        assert!(reader.read_between(&pixels, [SIDE; 2], &triple).is_none());
        assert!(reader.qr_work < QR_WORK && reader.work == WORK);
        reader.qr_work = 0;
        let pixels = photo(&TAPIRSCAN, 2.5, 0.4, 0.3);
        assert!(reader.read_between(&pixels, [SIDE; 2], &triple).is_none());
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
        let reads = read_all(&photo(&rows, 1.6, 0.4, 0.4), FORMATS);
        assert!(!reads.is_empty() && reads.iter().all(Option::is_none));
    }
}
