//! Row-address-driven `MicroPDF417` discovery. Rows vote by physical position;
//! error correction assembles missing cells without inventing observed addresses.
use crate::Format;
use crate::multiformat::numeric::{f32_usize, i32_f32, usize_f32 as f, usize_u32};
use crate::multiformat::pdf_localize::{LineFit, fit_line, lines::Lines};
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{
    Detection, binarization, composite, micro_pdf417_tables as t, pdf417, qr, reed_prime, regions,
    transition_offsets_into,
};
use std::array::from_fn;
use std::collections::BTreeMap;

const MAX_OBSERVATIONS: usize = 8192;
const MAX_HITS: usize = 16384;
const MAX_LADDERS: usize = 64;
/// Check codewords a CC-A decode must leave unused.
const COMPOSITE_SPARE: usize = 2;
/// Bar growth in modules that row addresses are tried with, none first.
const GAINS: [f32; 5] = [0., -0.3, 0.3, -0.6, 0.6];
/// How much the module may differ between the two ends of a row in perspective.
const PERSPECTIVE: f32 = 1.8;

/// A row address pattern on one scan line, with or without a readable row.
#[derive(Clone)]
struct Hit {
    address: usize,
    x: f32,
    end: f32,
    y: f32,
    module: f32,
}

/// A row whose addresses and codewords one scan line reads.
#[derive(Clone)]
struct Row {
    variant: usize,
    index: usize,
    x: f32,
    y: f32,
    module: f32,
    words: [usize; 4],
}
/// One symbol size and row that a left row address can belong to.
#[derive(Clone, Copy)]
struct Candidate {
    variant: usize,
    row: usize,
    cols: usize,
    cluster: usize,
    centre: usize,
    right: usize,
}
/// One symbol size.
struct Size {
    cols: usize,
    rows: usize,
    /// Error correction codewords.
    ecc: usize,
    /// Modules from its left edge to the end of its stop bar.
    cells: usize,
    /// A GS1 Composite CC-A, whose data is a base-928 bit stream.
    composite: bool,
}
/// CC-A sizes (ISO/IEC 24723 table 8) by width: rows, error correction
/// codewords, left, centre and right row address of the first row (zero for
/// none) and the cluster of the first row.
const CC_A: [(usize, &[[usize; 6]]); 3] = [
    (
        2,
        &[
            [5, 4, 39, 0, 19, 2],
            [6, 4, 1, 0, 33, 0],
            [7, 5, 32, 0, 12, 1],
            [8, 5, 8, 0, 40, 1],
            [9, 6, 14, 0, 46, 1],
            [10, 6, 43, 0, 23, 0],
            [12, 7, 20, 0, 52, 1],
        ],
    ),
    (
        3,
        &[
            [4, 4, 0, 43, 23, 1],
            [5, 5, 0, 33, 13, 0],
            [6, 6, 0, 37, 17, 1],
            [7, 7, 0, 47, 27, 2],
            [8, 7, 0, 1, 33, 2],
        ],
    ),
    (
        4,
        &[
            [3, 4, 40, 20, 52, 0],
            [4, 5, 43, 23, 3, 0],
            [5, 6, 46, 26, 6, 0],
            [6, 7, 34, 14, 46, 0],
            [7, 8, 29, 9, 41, 1],
        ],
    ),
];
struct Tables {
    /// Ten-module pattern to left or right row address plus one.
    side: [u8; 1024],
    side_widths: [[u8; 6]; 52],
    centre_widths: [[u8; 6]; 52],
    /// `MicroPDF417` sizes, then CC-A sizes.
    sizes: Vec<Size>,
    /// Sizes and rows by left row address, those of `MicroPDF417` first.
    left: Vec<Vec<Candidate>>,
    /// Three-column CC-A sizes, which have no left row address, by their
    /// right row address.
    right: Vec<Vec<Candidate>>,
}
impl Tables {
    /// The sizes and rows of a left row address, with CC-A sizes if `composite`.
    fn candidates(&self, address: usize, composite: bool) -> &[Candidate] {
        let all = &self.left[address];
        let own = all.partition_point(|candidate| !self.sizes[candidate.variant].composite);
        if composite { all } else { &all[..own] }
    }
}
fn widths(pattern: usize) -> [u8; 6] {
    let mut widths = [0; 6];
    let mut index = 0;
    let mut prior = true;
    for bit in (0..10).rev() {
        let dark = pattern & (1 << bit) != 0;
        if dark != prior {
            index += 1;
            prior = dark;
        }
        widths[index] += 1;
    }
    widths
}
fn tables() -> &'static Tables {
    static TABLES: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut side = [0; 1024];
        for (address, &pattern) in (1..).zip(&t::SIDE) {
            side[pattern] = address;
        }
        let mut sizes = Vec::new();
        // First row addresses (left, centre, right) and first cluster of every size.
        let mut starts = Vec::new();
        for variant in 0..34 {
            let [cols, rows, ecc] = [0, 34, 68].map(|from| t::VARIANTS[variant + from]);
            sizes.push(Size {
                cols,
                rows,
                ecc,
                cells: 21 + cols * 17 + usize::from(cols >= 3) * 10,
                composite: false,
            });
            let addresses = [0, 34, 68].map(|from| t::RAP_START[variant + from]);
            starts.push((addresses, t::RAP_START[variant + 102] / 3));
        }
        for (cols, all) in CC_A {
            for &[rows, ecc, left, centre, right, cluster] in all {
                // Without a left row address the row starts with its first codeword.
                let addresses = 1 + usize::from(cols >= 3) + usize::from(left > 0);
                sizes.push(Size {
                    cols,
                    rows,
                    ecc,
                    cells: 1 + cols * 17 + addresses * 10,
                    composite: true,
                });
                starts.push(([left, centre, right], cluster));
            }
        }
        // The sizes by the row address at `side`.
        let by = |side: usize| -> Vec<Vec<Candidate>> {
            let list = |address: usize| {
                let sizes = sizes.iter().zip(&starts).enumerate();
                let rows = sizes.filter_map(|(variant, (size, (first, cluster)))| {
                    let row = (address + 53 - first[side]) % 52;
                    (first[side] > 0 && row < size.rows).then(|| Candidate {
                        variant,
                        row,
                        cols: size.cols,
                        cluster: (cluster + row) % 3,
                        centre: (first[1] + 51 + row) % 52,
                        right: (first[2] + 51 + row) % 52,
                    })
                });
                rows.collect()
            };
            (0..52).map(list).collect()
        };
        let mut right = by(2);
        for list in &mut right {
            list.retain(|size| sizes[size.variant].composite && size.cols == 3);
        }
        Tables {
            side,
            side_widths: t::SIDE.map(widths),
            centre_widths: t::CENTRE.map(widths),
            left: by(0),
            right,
            sizes,
        }
    })
}
/// The 17-module pattern of eight runs that start with a bar, each rounded to
/// whole modules.
#[inline]
fn module_pattern(runs: &[usize]) -> Option<u32> {
    let pitch = f(runs.iter().sum()) / 17.;
    if pitch < 0.8 {
        return None;
    }
    let scale = 1. / pitch;
    // Truncation after the half-module offset rounds every accepted width.
    let widths = runs.iter().map(|&run| f32_usize(f(run) * scale + 0.5));
    pdf417::pattern(widths, 6, 17)
}
/// Whether six runs are the row address of `widths`, within its bar growth.
fn address_matches(runs: &[usize], widths: [u8; 6]) -> bool {
    let pitch = f(runs.iter().sum()) / 10.;
    if pitch < 0.8 {
        return false;
    }
    let scale = 1. / pitch;
    GAINS.iter().any(|&gain| {
        let mut sum = 0.;
        let mut fits = true;
        for i in 0..6 {
            let error =
                (f(runs[i]) * scale - f32::from(widths[i]) - if i % 2 == 0 { gain } else { -gain })
                    .abs();
            fits &= error < 0.9;
            sum += error;
        }
        fits && sum < 1.8
    })
}
fn codeword(runs: &[usize]) -> Option<(usize, usize)> {
    let exact = module_pattern(runs).and_then(pdf417::lookup);
    exact.or_else(|| pdf417::symbol(&from_fn::<f32, 8, _>(|i| f(runs[i]))))
}
/// Whether a codeword of `span` pixels has its pitch within 30% of the module
/// of a row address of `total` pixels. Integers settle every ratio that is
/// not next to a limit.
#[inline]
fn codeword_pitch_fits(span: usize, total: usize) -> bool {
    if span * 100 < total * 118 || span * 100 > total * 222 {
        return false;
    }
    if span * 100 > total * 120 && span * 100 < total * 220 {
        return true;
    }
    ((f(span) / 17.) / (f(total) / 10.) - 1.).abs() <= 0.3
}
/// The runs of a line that may start a row address by their size and that of the codewords
/// beside them: the tests of [`Line::side`] that most runs fail, on all of them at once.
#[derive(Default)]
struct Likely {
    edges: Vec<u32>,
    starts: Vec<bool>,
}
impl Likely {
    /// `edges` are the running sums of the runs of the line.
    #[allow(clippy::needless_bitwise_bool)] // several runs are tested in one vector
    fn find(&mut self, edges: &[usize]) {
        const BEFORE: usize = 8;
        const AFTER: usize = 14;
        let last = edges.last().copied().map_or(0, usize_u32);
        self.edges.clear();
        self.edges.resize(BEFORE, 0);
        self.edges.extend(edges.iter().map(|&edge| usize_u32(edge)));
        self.edges.resize(edges.len() + BEFORE + AFTER, last);
        self.starts.clear();
        self.starts.resize(edges.len(), false);
        let count = self.starts.len();
        let at = |offset: usize| &self.edges[offset..][..count];
        let (before, start, first) = (at(0), at(BEFORE), at(BEFORE + 1));
        let (end, after) = (at(BEFORE + 6), at(BEFORE + AFTER));
        for (i, likely) in self.starts.iter_mut().enumerate() {
            let total = end[i] - start[i];
            // Every side pattern starts with a bar of two to four of its ten modules.
            let bar = 100 * (first[i] - start[i]);
            let fits =
                |codeword: u32| (100 * codeword >= 118 * total) & (100 * codeword <= 222 * total);
            // Eight pixels are modules of 0.8.
            *likely = (total >= 8)
                & (bar >= 8 * total)
                & (bar <= 52 * total)
                & (fits(after[i] - end[i]) | fits(start[i] - before[i]));
        }
    }
}
/// The runs of one scan line.
#[derive(Default)]
struct Line {
    /// Where the runs start, and the end of the line.
    edges: Vec<usize>,
    runs: Vec<usize>,
    /// Whether the first run is dark.
    dark: bool,
    likely: Likely,
}
impl Line {
    /// Finds the runs between the `edges`.
    fn update(&mut self, dark: bool) {
        self.dark = dark;
        self.runs.clear();
        let ends = self.edges.windows(2);
        self.runs.extend(ends.map(|pair| pair[1] - pair[0]));
        self.likely.find(&self.edges);
    }

    /// The likely ones of the bars, which are the light runs if `inverse`.
    fn bars(&self, inverse: bool) -> impl Iterator<Item = usize> {
        // One for each edge. An address, its stop bar and a quiet zone take eight runs.
        let likely = self.likely.starts.as_slice();
        let end = likely.len().saturating_sub(8);
        let bars = (usize::from(self.dark == inverse)..end).step_by(2);
        bars.filter(|&at| likely[at])
    }

    /// The pixels of `count` runs from `from` on.
    fn span(&self, from: usize, count: usize) -> usize {
        self.edges[from + count] - self.edges[from]
    }

    /// Row address of the [`Likely`] six runs from `at` on with its module, next to a codeword
    /// of the same pitch. The flags tell whether a row may start here and whether one may end
    /// here. Bar growth is only compensated for a left address after a quiet zone and for a
    /// right address before its stop bar and quiet zone.
    fn side(&self, at: usize) -> Option<(usize, f32, bool, bool)> {
        let runs = self.runs.as_slice();
        let total = self.span(at, 6);
        let module = f(total) / 10.;
        let codeword = |from: usize| codeword_pitch_fits(self.span(from, 8), total);
        let quiet = |run: usize| f(run) >= module * 1.5;
        let starts = at + 20 < runs.len() && codeword(at + 6);
        let ends = at >= 8
            && codeword(at - 8)
            && runs.get(at + 7).is_some_and(|&run| quiet(run))
            && (f(runs[at + 6]) / module - 1.).abs() <= 0.7;
        if !starts && !ends {
            return None;
        }
        let before = at > 0 && quiet(runs[at - 1]);
        let gains = if starts && before || ends { 5 } else { 1 };
        let scale = 1. / module;
        let scaled: [f32; 6] = from_fn(|i| f(runs[at + i]) * scale);
        GAINS[..gains]
            .iter()
            .enumerate()
            .find_map(|(tried, &gain)| {
                // Truncation after the half-module offset rounds every accepted width.
                let widths = scaled.iter().enumerate().map(|(i, run)| {
                    let gain = if i % 2 == 0 { gain } else { -gain };
                    f32_usize(run - gain + 0.5)
                });
                let pattern = pdf417::pattern(widths, 4, 10)?;
                let address = tables().side[pattern as usize].checked_sub(1)?;
                let row = starts && (tried == 0 || before);
                Some((usize::from(address), module, row, ends))
            })
    }
}
/// What the scan lines of one direction and polarity show.
#[derive(Default)]
struct Found {
    rows: Vec<Row>,
    hits: Vec<Hit>,
    /// The last row address that started at every second pixel along the lines, and its line.
    above: Vec<(usize, f32)>,
    /// How many row addresses the lines show, without and with the last line.
    seen: [usize; 2],
    /// How many rows and hits there were before the last line.
    before: [usize; 2],
}
impl Found {
    /// Adds a row address and tells whether to look at its row. On a crowded line it takes one
    /// close above that shows it or that of a neighbouring row at the same place: the stripes of
    /// cardboard or metal show many row addresses, others on each line.
    fn add(&mut self, hit: Hit, is_crowded: bool) -> bool {
        /// Modules that rows are high at most.
        const HIGHEST: f32 = 6.;
        let place = f32_usize(hit.x) / 2;
        if self.above.len() < place + 3 {
            self.above.resize(place + 3, (0, f32::INFINITY));
        }
        let near = &mut self.above[place..place + 3];
        let is_likely = !is_crowded
            || near.iter().any(|&(address, y)| {
                let apart = address.abs_diff(hit.address);
                apart.min(52 - apart) <= 2 && (hit.y - y).abs() <= HIGHEST * hit.module
            });
        near[1] = (hit.address, hit.y);
        self.seen[1] += 1;
        if is_likely && self.hits.len() < MAX_HITS {
            self.hits.push(hit);
        }
        is_likely
    }

    /// Adds the rows and hits of the last line once more, at `y`.
    fn repeat(&mut self, y: f32) {
        let ends = [self.rows.len(), self.hits.len()];
        for i in self.before[0]..ends[0] {
            self.rows.push(Row {
                y,
                ..self.rows[i].clone()
            });
        }
        for i in self.before[1]..ends[1] {
            self.hits.push(Hit {
                y,
                ..self.hits[i].clone()
            });
        }
        self.hits.truncate(MAX_HITS);
        self.before = ends;
        let [before, seen] = self.seen;
        self.seen = [seen, 2 * seen - before];
    }
}
/// The codewords of a line from the run `from` on, each decoded once. Runs that are none have
/// the cluster [`NO_CLUSTER`].
struct Codewords<'a> {
    runs: &'a [usize],
    from: usize,
    decoded: [Option<(usize, usize)>; 40],
}
const NO_CLUSTER: usize = usize::MAX;
impl<'a> Codewords<'a> {
    fn new(runs: &'a [usize], from: usize) -> Self {
        Self {
            runs,
            from,
            decoded: [None; 40],
        }
    }
    /// The codewords that start at the runs `places`, if all are of `cluster`.
    fn read(&mut self, places: impl Iterator<Item = usize>, cluster: usize) -> Option<[usize; 4]> {
        let mut words = [0; 4];
        for (word, at) in words.iter_mut().zip(places) {
            let decode = || codeword(&self.runs[at..at + 8]).unwrap_or((0, NO_CLUSTER));
            let (value, of) = *self.decoded[at - self.from].get_or_insert_with(decode);
            if of != cluster {
                return None;
            }
            *word = value;
        }
        Some(words)
    }
}
/// Rows of three-column CC-A sizes that end in the right row `address` at the run `at`:
/// first codeword, centre row address, two codewords.
fn right_rows(
    line: &Line,
    at: usize,
    (address, module): (usize, f32),
    y: f32,
    rows: &mut Vec<Row>,
) {
    let tables = tables();
    let candidates = &tables.right[address];
    if at < 30 || candidates.is_empty() {
        return;
    }
    let fits = |from: usize, count: usize, modules: f32| {
        (f(line.span(from, count)) / modules / module - 1.).abs() <= 0.3
    };
    let (from, centre) = (at - 30, at - 22);
    let places = [from, at - 16, at - 8];
    if !fits(centre, 6, 10.) || !places.iter().all(|&place| fits(place, 8, 17.)) {
        return;
    }
    let mut words = Codewords::new(&line.runs, from);
    for candidate in candidates {
        let widths = tables.centre_widths[candidate.centre];
        if address_matches(&line.runs[centre..centre + 6], widths)
            && let Some(words) = words.read(places.into_iter(), candidate.cluster)
        {
            rows.push(Row {
                variant: candidate.variant,
                index: candidate.row,
                x: f(line.edges[from]),
                y,
                module,
                words,
            });
        }
    }
}
/// The first run of codeword `col` in a row of `cols` columns whose left row
/// address is at `at`, or that of the right row address for `col` = `cols`.
fn column_run(at: usize, cols: usize, col: usize) -> usize {
    at + 6 + 8 * col + usize::from(cols >= 3 && col + 2 >= cols) * 6
}
/// Whether the stop bar, the other row addresses and the codewords of a row of
/// `cols` columns belong to the left row address at the run `at`: all of its
/// `module`, or of a module that changes evenly towards the right row address,
/// as along a row seen in perspective.
fn row_shape(line: &Line, (at, module): (usize, f32), cols: usize) -> bool {
    let edges = line.edges.as_slice();
    let right = column_run(at, cols, cols);
    let origin = edges[at];
    let length = f(edges[right] - origin);
    // Whether the parts fit a module going from `module` to `end`. Products
    // stand for the ratios: dense images repeat this check the most.
    let fits = |end: f32| {
        let slope = (end - module) / (2. * length);
        let pitch = |from: usize, count: usize, modules: f32| {
            let [start, end] = [edges[from], edges[from + count]];
            let along = f(start + end - 2 * origin);
            let expected = (module + slope * along) * modules;
            (f(end - start) - expected).abs() <= 0.3 * expected
        };
        (f(line.runs[right + 6]) - end).abs() <= 0.7 * end
            && (cols < 3 || pitch(column_run(at, cols, cols - 2) - 6, 6, 10.))
            && (0..cols).all(|col| pitch(column_run(at, cols, col), 8, 17.))
    };
    let end = f(line.span(right, 6)) / 10.;
    (end - module).abs() <= 0.3 * module && fits(module)
        || (module / PERSPECTIVE..=module * PERSPECTIVE).contains(&end) && fits(end)
}
/// Adds the rows and row addresses of the scan line at `y` to `found`, with light bars if
/// `inverse`. `composite` adds the CC-A sizes of GS1 Composite symbols.
fn read_line(line: &Line, inverse: bool, y: f32, composite: bool, found: &mut Found) {
    let tables = tables();
    let Line { edges, runs, .. } = line;
    found.before = [found.rows.len(), found.hits.len()];
    let is_crowded = found.seen[1] - found.seen[0] > CROWDED;
    found.seen[0] = found.seen[1];
    for at in line.bars(inverse) {
        let Some((address, module, starts, ends)) = line.side(at) else {
            continue;
        };
        let x = f(edges[at]);
        let hit = Hit {
            address,
            x,
            end: f(edges[at + 6]),
            y,
            module,
        };
        if !found.add(hit, is_crowded) {
            continue;
        }
        if composite && ends {
            right_rows(line, at, (address, module), y, &mut found.rows);
        }
        if !starts {
            continue;
        }
        // Sizes with the same column count share every position: the cheap
        // pitch tests of a count run once, and they run before any codeword
        // is decoded.
        let mut shapes = [None; 5];
        let mut words = Codewords::new(runs, at);
        let matches = |at: usize, widths: [u8; 6]| address_matches(&runs[at..at + 6], widths);
        for candidate in tables.candidates(address, composite) {
            let cols = candidate.cols;
            let right = column_run(at, cols, cols);
            if right + 7 > runs.len()
                || !*shapes[cols].get_or_insert_with(|| row_shape(line, (at, module), cols))
                || !matches(right, tables.side_widths[candidate.right])
                || cols >= 3
                    && !matches(
                        column_run(at, cols, cols - 2) - 6,
                        tables.centre_widths[candidate.centre],
                    )
            {
                continue;
            }
            let places = (0..cols).map(|col| column_run(at, cols, col));
            if let Some(words) = words.read(places, candidate.cluster) {
                found.rows.push(Row {
                    variant: candidate.variant,
                    index: candidate.row,
                    x,
                    y,
                    module,
                    words,
                });
            }
            if found.rows.len() >= MAX_OBSERVATIONS {
                return;
            }
        }
    }
}
/// The symbols of the `rows`, which are in the order of their lines. `transform` gives the
/// place of a line's point in the image.
fn assemble(
    rows: &[Row],
    transform: impl Fn(f32, f32) -> [f32; 2],
    regions: &mut regions::Regions,
) -> Vec<Detection> {
    let mut result = Vec::new();
    let mut used = vec![false; rows.len()];
    let mut attempts = 0;
    for at in 0..rows.len() {
        if used[at] {
            continue;
        }
        if attempts >= 256 {
            break;
        }
        attempts += 1;
        let mut found = symbol(rows, at);
        if found.as_ref().is_none_or(|found| found.read.is_none()) {
            found = receding(rows, at).or(found);
        }
        let Some(found) = found else {
            continue;
        };
        for i in found.rows {
            used[i] = true;
        }
        let polygon = found.outline.map(|[x, y]| transform(x, y));
        regions.add(Format::MicroPdf417, polygon, 0.9, found.support);
        result.extend(found.read.map(|(format, payload)| {
            let read = Detection::from_payload(format, payload, polygon, found.support);
            Detection {
                assembled_rows: true,
                bytes: read.bytes.filter(|_| format != Format::Gs1Composite),
                ..read
            }
        }));
    }
    result
}
/// A symbol in a list of rows.
struct Symbol {
    /// The numbers of its rows in the list.
    rows: Vec<usize>,
    outline: [[f32; 2]; 4],
    /// How many different rows were seen.
    support: usize,
    read: Option<(Format, qr::Payload)>,
}
/// The symbol of the row `at` and those below it, if all have the same module.
fn symbol(rows: &[Row], at: usize) -> Option<Symbol> {
    let size = &tables().sizes[rows[at].variant];
    let group = same_symbol(rows, at);
    let same: Vec<&Row> = group.iter().map(|&i| &rows[i]).collect();
    let (outline, support) = outline(&same, size)?;
    Some(Symbol {
        read: decode(&same, size),
        rows: group,
        outline,
        support,
    })
}
/// The symbol of the row `at` and those below it, if it leans towards the camera or away from
/// it and reads. Its module then changes evenly from row to row.
fn receding(rows: &[Row], at: usize) -> Option<Symbol> {
    let first = &rows[at];
    let size = &tables().sizes[first.variant];
    let mut group = Vec::new();
    let mut last = first;
    for (i, row) in rows.iter().enumerate().skip(at) {
        if row.variant == first.variant
            && (row.module / last.module - 1.).abs() < 0.15
            && (row.x - last.x).abs() < f(size.cells) * last.module * 0.3
            && row.y - first.y < first.module * f(size.rows) * 6.
        {
            group.push(i);
            last = row;
        }
    }
    if (last.module / first.module - 1.).abs() < 0.1 {
        return None;
    }
    let module = fit_line(group.iter().map(|&i| [rows[i].module, rows[i].y]));
    let left = fit_line(group.iter().map(|&i| [rows[i].x, rows[i].y]));
    let [start, end] = [first.y, last.y].map(|y| module.at(y));
    if !(0.4..0.87).contains(&(start.min(end) / start.max(end))) {
        return None;
    }
    // Seen from the front, all rows have the module of the first one, and their distance from
    // it and from the left edge changes with the module too.
    let front = group.iter().map(|&i| {
        let row = &rows[i];
        let scale = start / module.at(row.y);
        Row {
            x: (row.x - left.at(row.y)) * scale,
            y: (row.y - first.y) * scale,
            module: start,
            ..row.clone()
        }
    });
    let found = symbol(&front.collect::<Vec<Row>>(), 0).filter(|found| found.read.is_some())?;
    let outline = found.outline.map(|[x, y]| {
        let scale = (1. - module.slope * y / start).max(0.2);
        let y = first.y + y / scale;
        [left.at(y) + x / scale, y]
    });
    Some(Symbol {
        rows: found.rows.iter().map(|&i| group[i]).collect(),
        outline,
        ..found
    })
}
/// The rows from `at` on that belong to the symbol of the row there by their size, module and
/// place. A row that comes again after a gap is one of a symbol below.
fn same_symbol(rows: &[Row], at: usize) -> Vec<usize> {
    let first = &rows[at];
    let size = &tables().sizes[first.variant];
    let mut last = vec![f32::INFINITY; size.rows];
    let mut group = Vec::new();
    for (i, row) in rows.iter().enumerate().skip(at) {
        if row.variant == first.variant
            && (row.module / first.module - 1.).abs() < 0.15
            && (row.x - first.x).abs() < f(size.cells) * first.module * 0.3
            && (row.y - first.y).abs() < first.module * f(size.rows) * 6.
            && row.y - last[row.index] <= first.module * 2.
        {
            last[row.index] = row.y;
            group.push(i);
        }
    }
    group
}
/// The corners of the symbol of these rows and how many different ones there are, if they lie
/// in even steps below each other.
fn outline(rows: &[&Row], size: &Size) -> Option<([[f32; 2]; 4], usize)> {
    let module = rows[0].module;
    let mut lines = vec![(0., 0.); size.rows];
    for row in rows {
        let (sum, count) = &mut lines[row.index];
        *sum += row.y;
        *count += 1.;
    }
    let lines = lines.iter().enumerate().filter(|(_, line)| line.1 > 0.);
    let points = lines.map(|(i, (sum, count))| [sum / count, f(i) + 0.5]);
    let seen = points.clone().count();
    let step = fit_line(points.clone());
    let left = fit_line(rows.iter().map(|row| [row.x, row.y]));
    if seen < 3
        || !(0.8..=6.).contains(&(step.slope / module))
        || points
            .clone()
            .any(|[y, i]| (y - step.at(i)).abs() > step.slope * 0.7)
        || rows
            .iter()
            .any(|row| (row.x - left.at(row.y)).abs() > module * 2.)
    {
        return None;
    }
    let [top, bottom] = [0., f(size.rows)].map(|row| step.at(row));
    let width = f(size.cells) * module;
    let corners = [(0., top), (width, top), (width, bottom), (0., bottom)];
    Some((corners.map(|(x, y)| [left.at(y) + x, y]), seen))
}
/// The format and payload of the symbol of these rows. The lines of a row vote for its
/// codewords.
fn decode(rows: &[&Row], size: &Size) -> Option<(Format, qr::Payload)> {
    let (cols, ecc) = (size.cols, size.ecc);
    let mut votes = vec![BTreeMap::<usize, usize>::new(); cols * size.rows];
    for row in rows {
        for (cell, &word) in votes[row.index * cols..].iter_mut().zip(&row.words[..cols]) {
            *cell.entry(word).or_default() += 1;
        }
    }
    let most = |votes: &BTreeMap<usize, usize>| Some(*votes.iter().max_by_key(|vote| vote.1)?.0);
    let words = votes.iter().map(|votes| most(votes).unwrap_or(0));
    let mut words: Vec<usize> = words.collect();
    let erasures = (0..words.len()).filter(|&i| votes[i].is_empty());
    let erasures: Vec<usize> = erasures.collect();
    if erasures.len() + 2 > ecc {
        return None;
    }
    let corrected = reed_prime::correct(&mut words, ecc, &erasures)?;
    let data = &words[..words.len() - ecc];
    // A `MicroPDF417` that starts with codeword 920 is a CC-B and carries its bit stream as
    // bytes; a CC-A carries it base 928.
    let (format, payload) = if size.composite {
        // It has as few as four check codewords; two errors would spend them all
        // and leave nothing to confirm the result.
        if 2 * corrected - erasures.len() + COMPOSITE_SPARE > ecc {
            return None;
        }
        let payload = qr::Payload {
            text: composite::payload(&composite::bits_from_base928(data)?)?,
            syntax: Syntax::Gs1,
            ..qr::Payload::default()
        };
        (Format::Gs1Composite, payload)
    } else {
        pdf417::micro_symbol(data)?
    };
    Some((
        format,
        qr::Payload {
            corrected,
            ..payload
        },
    ))
}
/// The same row address on neighbouring scan lines.
struct Stack {
    address: usize,
    low: f32,
    high: f32,
    last: f32,
    x: f32,
    end: f32,
    module: f32,
    count: f32,
}
impl Stack {
    fn start(&self) -> [f32; 2] {
        [self.x / self.count, f32::midpoint(self.low, self.high)]
    }
    fn stop(&self) -> [f32; 2] {
        [self.end / self.count, f32::midpoint(self.low, self.high)]
    }
    fn module(&self) -> f32 {
        self.module / self.count
    }
}
/// Line of row positions, one fit for each axis.
type RowLine = [LineFit; 2];
fn row_line(points: &[(f32, [f32; 2])]) -> RowLine {
    [0, 1].map(|axis| fit_line(points.iter().map(|(row, point)| [point[axis], *row])))
}
fn along(line: &RowLine, row: f32) -> [f32; 2] {
    line.each_ref().map(|axis| axis.at(row))
}
/// Modules from the left row address to the right one.
fn span(cols: usize) -> f32 {
    f(10 + 17 * cols + usize::from(cols >= 3) * 10)
}
/// Stacks of the hits, and the stacks of every address ordered by their first line.
fn stack_hits(hits: &mut [Hit], gap: f32) -> (Vec<Stack>, Vec<Vec<usize>>) {
    hits.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut stacks: Vec<Stack> = Vec::new();
    let mut by_address = vec![Vec::new(); 52];
    for hit in hits.iter() {
        let open = by_address[hit.address]
            .iter()
            .rev()
            .take(8)
            .copied()
            .find(|&i: &usize| {
                let stack = &stacks[i];
                hit.y - stack.high <= gap
                    && (hit.x - stack.last).abs() <= hit.module * 1.5
                    && (hit.module / stack.module() - 1.).abs() < 0.3
            });
        if let Some(i) = open {
            let stack = &mut stacks[i];
            stack.high = hit.y;
            stack.last = hit.x;
            stack.x += hit.x;
            stack.end += hit.end;
            stack.module += hit.module;
            stack.count += 1.;
        } else {
            by_address[hit.address].push(stacks.len());
            stacks.push(Stack {
                address: hit.address,
                low: hit.y,
                high: hit.y,
                last: hit.x,
                x: hit.x,
                end: hit.end,
                module: hit.module,
                count: 1.,
            });
        }
    }
    (stacks, by_address)
}
/// Runs of at least three stacks with consecutive addresses below each other.
fn ladders(stacks: &[Stack], by_address: &[Vec<usize>], gap: f32) -> Vec<Vec<usize>> {
    let mut next = vec![None; stacks.len()];
    let mut head = vec![true; stacks.len()];
    for (i, stack) in stacks.iter().enumerate() {
        let module = stack.module();
        let bucket = &by_address[(stack.address + 1) % 52];
        let from = bucket.partition_point(|&j| stacks[j].low <= stack.low);
        let below = bucket[from..]
            .iter()
            .copied()
            .take_while(|&j| stacks[j].low <= stack.high + gap + module)
            .find(|&j| {
                let other = &stacks[j];
                (other.start()[0] - stack.start()[0]).abs() <= module * 3.
                    && (other.module() / module - 1.).abs() < 0.35
            });
        if let Some(j) = below {
            next[i] = Some(j);
            head[j] = false;
        }
    }
    (0..stacks.len())
        .filter(|&i| head[i] && next[i].is_some())
        .map(|first| {
            std::iter::successors(Some(first), |&i| next[i])
                .take(52)
                .collect::<Vec<_>>()
        })
        .filter(|ladder| ladder.len() >= 3)
        .collect()
}
/// Lines through the left and the right end of the rows of a symbol of the
/// size of `candidate` whose left row addresses are the stacks of `ladder`.
fn row_ends(
    ladder: &[usize],
    stacks: &[Stack],
    by_address: &[Vec<usize>],
    candidate: &Candidate,
) -> Option<[RowLine; 2]> {
    let count = tables().sizes[candidate.variant].rows;
    let span = span(candidate.cols);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for ((k, &i), row) in ladder.iter().enumerate().zip(candidate.row..count) {
        let module = stacks[i].module();
        let from = stacks[i].start();
        left.push((f(row), from));
        // How far a stack lies from where the row ends if its module changes evenly up to there.
        let away = |other: &&Stack| {
            let to = other.start();
            let reach = span * f32::midpoint(module, other.module());
            let gap = to[0] - from[0];
            let ratio = other.module() / module;
            let fits = (to[1] - from[1]).abs() < span * module * 0.35
                && ((0.75..1.35).contains(&(gap / (span * module))) && (0.6..1.6).contains(&ratio)
                    || (0.86..1.16).contains(&(gap / reach))
                        && (1. / PERSPECTIVE..PERSPECTIVE).contains(&ratio));
            fits.then_some((gap - reach).abs())
        };
        let others = by_address[(candidate.right + k) % 52].iter();
        let others = others.map(|&j| &stacks[j]);
        let near = others.filter_map(|other| Some((away(&other)?, other)));
        if let Some((_, other)) = near.min_by(|a, b| a.0.total_cmp(&b.0)) {
            right.push((f(row), other.stop()));
        }
    }
    if left.len() < 3 || right.len() < 2 {
        return None;
    }
    let lines = [row_line(&left), row_line(&right)];
    // Both ends advance by about the same step from row to row.
    let [a, b] = lines
        .each_ref()
        .map(|line| line.each_ref().map(|axis| axis.slope));
    let lengths = [a, b].map(|step| step[0].hypot(step[1]));
    (lengths[0] >= 1.
        && (0.6..1.6).contains(&(lengths[1] / lengths[0]))
        && a[0] * b[0] + a[1] * b[1] >= 0.8 * lengths[0] * lengths[1])
        .then_some(lines)
}
/// A scan as the reads need it.
struct Frame<'a> {
    /// The largest distance of lines that see the same row.
    gap: f32,
    /// Whether to read the CC-A sizes of GS1 Composite symbols too.
    composite: bool,
    /// The place in the image of one in the scan, which is only turned and moved.
    map: &'a dyn Fn(f32, f32) -> [f32; 2],
    /// Whether a bar is at a place in the image.
    bar: &'a dyn Fn(f32, f32) -> bool,
}
/// Rows of a symbol of the size of `candidate` between `lines`, in a frame with unit modules
/// and rows three modules high. `expected` is the module of the row addresses.
fn rows_between(
    lines: &[RowLine; 2],
    candidate: &Candidate,
    expected: f32,
    frame: &Frame<'_>,
) -> Vec<Row> {
    let count = tables().sizes[candidate.variant].rows;
    let mut pixels = Vec::new();
    let mut line = Line::default();
    let mut rows = Vec::new();
    // The rows of the ladder come first: a place where four of them
    // give no row is not a symbol of this size.
    let order = (candidate.row..count).chain(0..candidate.row);
    for (tried, row) in order.enumerate() {
        if tried == 4 && rows.is_empty() {
            break;
        }
        for shift in [-0.25, 0., 0.25] {
            let position = f(row) + shift;
            let [from, to] = lines.each_ref().map(|line| {
                let [x, y] = along(line, position);
                (frame.map)(x, y)
            });
            let length = (to[0] - from[0]).hypot(to[1] - from[1]);
            let module = length / (span(candidate.cols) + 10.);
            // Fitted lines that run apart leave the module of the ladder.
            if module < 0.8 || !(0.5..2.).contains(&(module / expected)) {
                continue;
            }
            let direction = [0, 1].map(|axis| (to[axis] - from[axis]) / length);
            // Quiet zones on both sides and the stop bar belong to the line.
            pixels.clear();
            pixels.extend((0..=f32_usize(length + module * 9.)).map(|i| {
                let step = f(i) - module * 4.;
                (frame.bar)(from[0] + direction[0] * step, from[1] + direction[1] * step)
            }));
            transition_offsets_into(&pixels, &mut line.edges);
            line.update(pixels[0]);
            let mut found = Found::default();
            read_line(
                &line,
                false,
                (position + 0.5) * 3.,
                frame.composite,
                &mut found,
            );
            let same = |found: &Row| (found.variant, found.index) == (candidate.variant, row);
            rows.extend(found.rows.into_iter().filter(same).map(|found| Row {
                x: 0.,
                module: 1.,
                ..found
            }));
        }
    }
    rows
}
/// Symbols whose rows no scan line follows from end to end. Row addresses of
/// consecutive rows stack at the left edge; the right addresses of the same
/// rows give each row its own line, which is then read like a scan line.
/// `read` holds what was read before. The flag tells whether addresses of
/// consecutive rows stack outside of the reads.
fn rescue(
    hits: &mut [Hit],
    frame: &Frame<'_>,
    read: &[(usize, Detection)],
    regions: &mut regions::Regions,
) -> (Vec<Detection>, bool) {
    let mut result: Vec<Detection> = Vec::new();
    let map = frame.map;
    let (stacks, by_address) = stack_hits(hits, frame.gap);
    let mut failures = 0;
    let mut ladders = ladders(&stacks, &by_address, frame.gap);
    // Those of a texture are short.
    ladders.sort_by_key(|ladder| std::cmp::Reverse(ladder.len()));
    for ladder in ladders.iter().take(MAX_LADDERS) {
        let first = &stacks[ladder[0]];
        for candidate in tables().candidates(first.address, frame.composite) {
            let Some(lines) = row_ends(ladder, &stacks, &by_address, candidate) else {
                continue;
            };
            // The image place of a point given in rows and, from 0 to 1, along them.
            let place = |row: f32, part: f32| {
                let [from, to] = lines.each_ref().map(|line| along(line, row));
                map(
                    from[0] + (to[0] - from[0]) * part,
                    from[1] + (to[1] - from[1]) * part,
                )
            };
            // Row centres sit at whole rows, the symbol edges half a row outside.
            let last = f(tables().sizes[candidate.variant].rows) - 0.5;
            let corners = [(-0.5, 0.), (-0.5, 1.), (last, 1.), (last, 0.)];
            let outline = corners.map(|(row, part)| place(row, part));
            let known = |read: &Detection| regions::overlap(&outline, &read.polygon) > 0.5;
            if read.iter().any(|(_, read)| known(read)) || result.iter().any(known) {
                continue;
            }
            if failures == 8 {
                return (result, true);
            }
            let rows = rows_between(&lines, candidate, first.module(), frame);
            let width = span(candidate.cols) + 10.;
            let reads = assemble(&rows, |x, y| place(y / 3. - 0.5, x / width), regions);
            failures += usize::from(reads.is_empty());
            result.extend(reads);
        }
    }
    let unread = |ladder: &Vec<usize>| {
        let middle = &stacks[ladder[ladder.len() / 2]];
        let [from, to] = [middle.start(), middle.stop()].map(|[x, y]| map(x, y));
        let place = [0, 1].map(|axis| f32::midpoint(from[axis], to[axis]));
        let holds = |read: &Detection| regions::inside(&read.polygon, place);
        !read.iter().any(|(_, read)| holds(read)) && !result.iter().any(holds)
    };
    let open = ladders.iter().any(unread);
    (result, open)
}
/// Tangents of 2.5°, 7.5°, … 42.5°, the bin borders of the first octant.
const BIN_BORDERS: [f32; 9] = [
    0.043_660_943,
    0.131_652_5,
    0.221_694_66,
    0.315_298_8,
    0.414_213_57,
    0.520_567_05,
    0.637_070_26,
    0.767_327,
    0.916_331_2,
];
/// The 5° bin of the undirected direction of `(dx, dy)`: bin `k` is centred
/// on `5k` degrees. Exact for the integer gradients of a 3×3 Sobel filter.
#[inline]
fn direction_bin(dx: i32, dy: i32) -> usize {
    // Folded to the first octant, the bin is the number of borders below.
    let (x, y) = (dx.abs(), dy.abs());
    let (long, short) = (i32_f32(x.max(y)), i32_f32(x.min(y)));
    let below = BIN_BORDERS.map(|border| usize::from(short > long * border));
    let folded: usize = below.into_iter().sum();
    let quadrant = if y > x { 18 - folded } else { folded };
    if (dx < 0) == (dy < 0) || quadrant == 0 {
        quadrant
    } else {
        36 - quadrant
    }
}
/// Turns along the dominant non-cardinal bar normals, those of each normal together and the
/// likeliest first. Diffuse texture never adds angle sweeps.
fn angles(gray: &[u8], w: usize, h: usize) -> Vec<Vec<f32>> {
    let mut result = Vec::new();
    if w < 3 || h < 3 {
        return result;
    }
    let mut bins = [0u64; 36];
    let stride = ((w * h) / 200_000).isqrt().max(1);
    for y in (0..h - 2).step_by(stride) {
        let rows = [y, y + 1, y + 2].map(|y| &gray[y * w..][..w]);
        for x in (0..w - 2).step_by(stride) {
            let [above, here, below] = rows.map(|row| {
                let around = &row[x..x + 3];
                [0, 1, 2].map(|i| i32::from(around[i]))
            });
            let dx = above[2] + 2 * here[2] + below[2] - above[0] - 2 * here[0] - below[0];
            let dy = below[0] + 2 * below[1] + below[2] - above[0] - 2 * above[1] - above[2];
            let weight = (dx * dx + dy * dy).unsigned_abs();
            if weight >= 400 {
                bins[direction_bin(dx, dy)] += u64::from(weight);
            }
        }
    }
    let total: u64 = bins.iter().sum();
    for _ in 0..2 {
        let Some((index, &weight)) = bins.iter().enumerate().max_by_key(|bin| bin.1) else {
            break;
        };
        if weight == 0 || 25 * weight < 2 * total {
            break;
        }
        for offset in [35, 0, 1] {
            bins[(index + offset) % 36] = 0;
        }
        if index % 18 == 0 {
            continue;
        }
        // The cardinal scans reach the inner part of the bins beside them.
        let near = matches!(index % 18, 1 | 17);
        let deltas: &[f32] = if near {
            &[-1.5, 1.5]
        } else {
            &[0., -2., 2., -4., 4.]
        };
        result.push(deltas.iter().map(|delta| f(index) * 5. + delta).collect());
    }
    result
}
/// Both scan directions and both polarities of the lines of one threshold image.
#[derive(Default)]
struct Scanner {
    /// Forward, forward inverse, reversed and reversed inverse.
    found: [Found; 4],
    /// The current line, forward and reversed.
    lines: [Line; 2],
}
impl Scanner {
    /// Scans `count` lines. `line` gives the color changes of one, whether its first pixel is
    /// dark, and its number in the forward and in the reversed scan. Every other line tells
    /// whether the rest is needed.
    fn new(
        count: usize,
        composite: bool,
        mut line: impl FnMut(usize, &mut Vec<usize>) -> (bool, [f32; 2]),
    ) -> Self {
        let mut scanner = Self::default();
        let mut last = Vec::new();
        for from in [0, 1] {
            if from > 0 && scanner.hits() < BARE_HITS / 2 {
                break;
            }
            for i in (from..count).step_by(2) {
                let [forward, reversed] = &mut scanner.lines;
                std::mem::swap(&mut last, &mut forward.edges);
                let (dark, ys) = line(i, &mut forward.edges);
                // Neighbouring lines of a clean picture show the same.
                let same = dark == forward.dark && forward.edges == last;
                if !same {
                    forward.update(dark);
                    let length = forward.edges[forward.runs.len()];
                    reversed.edges.clear();
                    let edges = forward.edges.iter().rev();
                    reversed.edges.extend(edges.map(|edge| length - edge));
                    reversed.update(dark ^ forward.runs.len().is_multiple_of(2));
                }
                for (k, found) in scanner.found.iter_mut().enumerate() {
                    if found.rows.len() >= MAX_OBSERVATIONS {
                        continue;
                    }
                    if same {
                        found.repeat(ys[k / 2]);
                    } else {
                        let line = &scanner.lines[k / 2];
                        read_line(line, k % 2 == 1, ys[k / 2], composite, found);
                    }
                }
            }
        }
        scanner
    }

    /// How many row addresses its lines show.
    fn hits(&self) -> usize {
        self.found.iter().map(|found| found.seen[1]).sum()
    }
}
/// The sampled columns of a column scan: for each word of eight pixels the
/// bytes of its sampled columns, and for each column its list or `usize::MAX`.
struct Sampled {
    words: Vec<u64>,
    list: Vec<usize>,
}
impl Sampled {
    fn new(w: usize, step: usize) -> Self {
        let mut words = vec![0u64; w.div_ceil(8)];
        let mut list = vec![usize::MAX; w];
        for (index, x) in (0..w).step_by(step).enumerate() {
            words[x / 8] |= 1 << (8 * (x % 8));
            list[x] = index;
        }
        Self { words, list }
    }
}
/// Adds `y` to every sampled column whose pixel differs between two rows.
fn column_transitions(
    above: &[bool],
    row: &[bool],
    sampled: &Sampled,
    y: usize,
    transitions: &mut [Vec<usize>],
) {
    let mut push = |chunk: usize, mut pending: u64| {
        while pending != 0 {
            let x = chunk * 8 + pending.trailing_zeros() as usize / 8;
            transitions[sampled.list[x]].push(y);
            pending &= pending - 1;
        }
    };
    let (above_words, above_rest) = above.as_chunks::<8>();
    let (row_words, row_rest) = row.as_chunks::<8>();
    for (chunk, ((above, row), &mask)) in above_words
        .iter()
        .zip(row_words)
        .zip(&sampled.words)
        .enumerate()
    {
        let changed =
            u64::from_le_bytes(above.map(u8::from)) ^ u64::from_le_bytes(row.map(u8::from));
        if changed & mask != 0 {
            push(chunk, changed & mask);
        }
    }
    let mut changed = 0u64;
    for (k, (above, row)) in above_rest.iter().zip(row_rest).enumerate() {
        changed |= u64::from(above != row) << (8 * k);
    }
    if let Some(&mask) = sampled.words.get(row_words.len()) {
        push(row_words.len(), changed & mask);
    }
}
/// The color changes along every `step`th column, read in one row-major pass over the image.
fn column_changes(image: &[bool], w: usize, h: usize, step: usize) -> Vec<Vec<usize>> {
    let mut transitions = vec![vec![0]; w.div_ceil(step)];
    let sampled = Sampled::new(w, step);
    for y in 1..h {
        let (above, row) = image[(y - 1) * w..(y + 1) * w].split_at(w);
        column_transitions(above, row, &sampled, y, &mut transitions);
    }
    for column in &mut transitions {
        column.push(h);
    }
    transitions
}
/// Reads in scan order without the repeats of one symbol.
fn unique(mut found: Vec<(usize, Detection)>) -> Vec<Detection> {
    found.sort_by_key(|&(key, _)| key);
    let mut results: Vec<Detection> = Vec::new();
    for (_, read) in found {
        if !results
            .iter()
            .any(|r| r.text == read.text && regions::overlap(&r.polygon, &read.polygon) > 0.6)
        {
            results.push(read);
        }
    }
    results
}
/// Fewer row addresses than this in an oblique scan of the global threshold
/// mean that it lost the bars; the scan then repeats on the local threshold.
const BARE_HITS: usize = 16;
/// More row addresses than this per line of an oblique scan are those of a texture, which
/// looks alike a few degrees beside it.
const CROWDED: usize = 16;
/// Scan cardinal directions and strong oblique bar directions with bounded
/// observations. `composite` also reads CC-A components of GS1 Composite
/// symbols; CC-B components are read either way and reported as
/// `GS1Composite`.
pub fn detect(
    images: &mut binarization::Images<'_>,
    regions: &mut regions::Regions,
    composite: bool,
) -> Vec<Detection> {
    let (gray, size) = (images.gray(), images.size());
    let [w, h] = size;
    let mut found: Vec<(usize, Detection)> = Vec::new();
    // Reads what the lines of a scan of `image` show. `forward` maps the scan of `extent`
    // (line length, line count) to the image; the reversed scan reads the same lines from the
    // other end. Tells whether row addresses stay unread.
    let mut finish = |scanner: Scanner,
                      image: &[bool],
                      step: usize,
                      order: usize,
                      extent: [usize; 2],
                      forward: &dyn Fn(f32, f32) -> [f32; 2]| {
        let mut open = false;
        let reversed = |x: f32, y: f32| forward(f(extent[0] - 1) - x, f(extent[1] - 1) - y);
        for (k, mut lines) in scanner.found.into_iter().enumerate() {
            let rows = &mut lines.rows;
            rows.sort_by(|a, b| a.y.total_cmp(&b.y));
            let key = order + 128 * (k % 2) + 2 * (k / 2);
            let map: &dyn Fn(f32, f32) -> [f32; 2] = if k < 2 { forward } else { &reversed };
            let reads = assemble(rows, map, regions);
            found.extend(reads.into_iter().map(|read| (key, read)));
            let frame = Frame {
                gap: f(step * 2) + 0.5,
                composite,
                map,
                // Bars are light in the inverse lists; outside the image is never a bar.
                bar: &|x, y| {
                    let [x, y] = [x, y].map(f32::round);
                    let inside = x >= 0. && y >= 0. && x < f(w) && y < f(h);
                    inside && image[f32_usize(y) * w + f32_usize(x)] == (k % 2 == 0)
                },
            };
            let (reads, unread) = rescue(&mut lines.hits, &frame, &found, regions);
            found.extend(reads.into_iter().map(|read| (key, read)));
            open |= unread;
        }
        open
    };
    let directions = angles(gray, w, h);
    // The directions in which the global threshold shows almost no row address.
    let mut bare = vec![false; directions.len()];
    for base in 0..2 {
        if images.is_duplicate(base) {
            continue;
        }
        let (image, offsets) = images.get_with_runs(base);
        let mut order = base * 64;
        let step = (h / 1024).max(2);
        let scanner = Scanner::new(h.div_ceil(step), composite, |i, edges| {
            let y = i * step;
            let row = &image[y * w..][..w];
            offsets.copy_or_extract(y, row, edges);
            (row[0], [f(y), f(h - 1 - y)])
        });
        finish(scanner, image, step, order, size, &|x, y| [x, y]);

        let step = (w / 1024).max(2);
        let columns = column_changes(image, w, h, step);
        let scanner = Scanner::new(columns.len(), composite, |i, edges| {
            let x = i * step;
            edges.clone_from(&columns[i]);
            (image[x], [f(w - 1 - x), f(x)])
        });
        let turned = |x: f32, y: f32| [f(w - 1) - y, x];
        finish(scanner, image, step, order + 1, [h, w], &turned);

        order += 4;
        for (turns, bare) in directions.iter().zip(&mut bare) {
            if base == 1 && !*bare {
                continue;
            }
            for (tried, &turn) in turns.iter().enumerate() {
                let lines = Lines::new(image, size, turn);
                let step = (lines.height / 1024).max(2);
                let count = lines.height.div_ceil(step);
                let mut inside = Vec::new();
                let mut line = vec![false; lines.width];
                let scanner = Scanner::new(count, composite, |i, edges| {
                    let y = i * step;
                    let from = lines.sample(y, &mut inside);
                    // Outside the image is light.
                    line.fill(false);
                    line[from..from + inside.len()].copy_from_slice(&inside);
                    transition_offsets_into(&line, edges);
                    (line[0], [f(y), f(lines.height - 1 - y)])
                });
                let hits = scanner.hits();
                if tried == 0 {
                    *bare = hits < BARE_HITS;
                }
                let extent = [lines.width, lines.height];
                let place = |x: f32, y: f32| lines.to_image(x, y);
                let open = finish(scanner, image, step, order, extent, &place);
                order += 2;
                // The addresses of a symbol also show a few degrees beside its rows.
                if hits > CROWDED * count || !open {
                    break;
                }
            }
        }
    }
    unique(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::f64_usize;
    #[test]
    fn codeword_pitch_limits_match_the_float_ratio() {
        for total in 8..600 {
            for span in 0..1500 {
                let ratio = (f(span) / 17.) / (f(total) / 10.);
                assert_eq!(
                    codeword_pitch_fits(span, total),
                    (ratio - 1.).abs() <= 0.3,
                    "{span} {total}"
                );
            }
        }
    }
    #[test]
    fn direction_bins_match_the_exact_angle() {
        // Every gradient of a 3×3 Sobel filter on eight-bit pixels.
        for dy in -1020i16..=1020 {
            for dx in -1020i16..=1020 {
                let angle = f64::from(dy).atan2(f64::from(dx)).to_degrees();
                let bin = f64_usize((angle.rem_euclid(180.) / 5.).round()) % 36;
                assert_eq!(direction_bin(dx.into(), dy.into()), bin, "{dx} {dy}");
            }
        }
    }
    #[test]
    fn every_row_address_is_likely() {
        // Lines of random runs, a third of them row addresses beside a codeword.
        let mut state = 7usize;
        let mut random = move |below: usize| {
            state = (state * 1_103_515_245 + 12345) % (1 << 31);
            (state >> 16) % below
        };
        let mut addresses = 0;
        let mut line = Line::default();
        for _ in 0..2000 {
            let mut runs: Vec<usize> = Vec::new();
            while runs.len() < 60 {
                if random(3) == 0 {
                    let module = 1 + random(4);
                    runs.extend(
                        widths(t::SIDE[random(52)]).map(|width| usize::from(width) * module),
                    );
                    runs.extend([2, 3, 2, 2, 2, 2, 2, 2].map(|width| width * module));
                } else {
                    runs.extend([1 + random(12), 1 + random(12)]);
                }
            }
            line.edges = vec![0];
            line.edges.extend(runs.iter().scan(0, |end, run| {
                *end += run;
                Some(*end)
            }));
            line.update(true);
            for at in 0..runs.len() - 7 {
                let is_address = line.side(at).is_some();
                assert!(
                    !is_address || line.span(at, 6) < 8 || line.likely.starts[at],
                    "{at} {runs:?}"
                );
                addresses += usize::from(is_address);
            }
        }
        assert!(addresses > 1000, "{addresses}");
    }
    #[test]
    fn side_patterns_start_with_a_bar_of_two_to_four_modules() {
        for pattern in t::SIDE {
            let widths = widths(pattern);
            assert!((2..=4).contains(&widths[0]));
            assert!(widths.iter().all(|&width| (1..=4).contains(&width)));
        }
    }
    /// The codewords of an eleven-row symbol that reads `A`.
    const A: [u32; 11] = [
        68708, 128_478, 102_290, 68708, 128_088, 100_732, 81384, 126_152, 81722, 116_080, 97830,
    ];
    /// Whether a pixel is dark in a picture of these rows of modules, which drop by `drop`
    /// hundredths of a pixel per pixel.
    fn slanted(rows: &[String], drop: usize) -> impl Fn(usize, usize) -> bool {
        move |x, y| {
            let Some(along) = x.checked_sub(20) else {
                return false;
            };
            let Some(down) = (y * 100).checked_sub(2000 + along * drop) else {
                return false;
            };
            let row = rows.get(down / 600).map(String::as_bytes);
            row.and_then(|row| row.get(along / 3)) == Some(&b'1')
        }
    }
    /// What the rows of a picture show.
    fn scan([w, h]: [usize; 2], composite: bool, dark: impl Fn(usize, usize) -> bool) -> Found {
        let scanner = Scanner::new(h, composite, |y, edges| {
            let line: Vec<bool> = (0..w).map(|x| dark(x, y)).collect();
            transition_offsets_into(&line, edges);
            (line[0], [f(y), f(h - 1 - y)])
        });
        let [found, ..] = scanner.found;
        found
    }
    /// What the rows that whole scan lines show form.
    fn assembled(found: &Found) -> Vec<Detection> {
        let mut regions = regions::Regions::default();
        assemble(&found.rows, |x, y| [x, y], &mut regions)
    }
    /// The modules of a symbol of one column that reads "A".
    fn symbol_a() -> Vec<String> {
        let row = |row| {
            let [left, right] = [0, 68].map(|side| t::SIDE[(t::RAP_START[side] + 51 + row) % 52]);
            format!("{left:010b}{:017b}{right:010b}1", A[row])
        };
        (0..11).map(row).collect()
    }
    fn rescued(
        found: &Found,
        composite: bool,
        dark: impl Fn(usize, usize) -> bool,
    ) -> (Vec<Detection>, bool) {
        let frame = Frame {
            gap: 2.5,
            composite,
            bar: &|x, y| x >= 0. && y >= 0. && dark(f32_usize(x), f32_usize(y)),
            map: &|x, y| [x, y],
        };
        let mut regions = regions::Regions::default();
        rescue(&mut found.hits.clone(), &frame, &[], &mut regions)
    }
    #[test]
    fn slanted_rows_are_read_along_their_row_addresses() {
        let rows = symbol_a();
        // Rows drop by a row and a half over the width of the symbol.
        let dark = slanted(&rows, 8);
        let found = scan([170, 120], false, &dark);
        assert!(assembled(&found).is_empty());
        let (reads, unread) = rescued(&found, false, dark);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "A");
        assert!(!unread);
        // Without its codewords the row addresses remain.
        let (reads, unread) = rescued(&found, false, |_, _| false);
        assert!(reads.is_empty() && unread);
    }
    #[test]
    fn stripes_beside_a_symbol_are_not_taken_for_its_rows() {
        let rows = symbol_a();
        let symbol = slanted(&rows, 0);
        // Forty row addresses on every line, each far from the one above it.
        let found = scan([1000, 120], false, |x, y| {
            let Some(along) = x.checked_sub(180) else {
                return symbol(x, y);
            };
            let pattern = t::SIDE[(along / 20 * 11 + y * 20) % 52];
            pattern >> (9 - along % 20 / 2) & 1 == 1
        });
        let reads = assembled(&found);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "A");
        let stripes = found.hits.iter().filter(|hit| hit.x > 170.).count();
        assert!(found.seen[1] > 4000 && stripes < 200, "{stripes}");
    }
    /// A three-row CC-A whose rows no scan line follows reads along its row
    /// addresses like a `MicroPDF417`.
    #[test]
    fn slanted_cc_a_rows_are_read_along_their_row_addresses() {
        // `zint --barcode=EANX_CC --mode=1 --primary=880007331745
        // -d '[17]290525[10]T0MR5F7'`, the component's rows.
        let rows = [
            "110110111011101110010010000110001110110010001001110100101111011111011001101111011100010011011000101",
            "110110110011011111100101110111010011000010001001100100110111011111010001001011111100111011001000101",
            "110110100010111100100010000110111110010001001001100110110111100001011001001110100000110011101000101",
        ]
        .map(String::from);
        let dark = slanted(&rows, 3);
        let found = scan([340, 80], true, &dark);
        assert!(assembled(&found).is_empty());
        assert!(rescued(&found, false, &dark).0.is_empty());
        let (reads, _) = rescued(&found, true, dark);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].format, Format::Gs1Composite);
        assert_eq!(reads[0].text, "1729052510T0MR5F7");
    }
    #[test]
    fn rows_that_widen_down_the_image_form_one_symbol() {
        // The module grows from 3 to 5 pixels and the rows spread with it.
        let place = |level: f32| {
            let module = 4. / (1. - 0.03 * (level - 60.) / 4.);
            [60. + (module - 4.) / 0.03, module]
        };
        let mut observations = Vec::new();
        for (index, &pattern) in A.iter().enumerate() {
            let (word, _) = pdf417::lookup(pattern).unwrap();
            for offset in 0..6 {
                let [y, module] = place(27.5 + f(index * 6 + offset));
                observations.push(Row {
                    variant: 0,
                    index,
                    x: 100. - module * 19.,
                    y,
                    module,
                    words: [word, 0, 0, 0],
                });
            }
        }
        assert!(symbol(&observations, 0).is_none_or(|found| found.read.is_none()));
        let mut regions = regions::Regions::default();
        let reads = assemble(&observations, |x, y| [x, y], &mut regions);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "A");
        let [top, bottom] = [27., 93.].map(place);
        let expected = [(top, -19.), (top, 19.), (bottom, 19.), (bottom, -19.)];
        for (corner, ([y, module], x)) in reads[0].polygon.iter().zip(expected) {
            let off = [corner[0] - 100. - module * x, corner[1] - y];
            assert!(off[0].abs() < 1. && off[1].abs() < 1., "{corner:?} {off:?}");
        }
    }
    #[test]
    fn stacked_equal_payloads_remain_two_physical_symbols() {
        let mut observations = Vec::new();
        for top in [20., 98.] {
            for (index, &pattern) in A.iter().enumerate() {
                let (word, _) = pdf417::lookup(pattern).unwrap();
                for offset in 0..6 {
                    observations.push(Row {
                        variant: 0,
                        index,
                        x: 18.,
                        y: top + f(index) * 6. + f(offset),
                        module: 3.,
                        words: [word, 0, 0, 0],
                    });
                }
            }
        }
        let mut regions = regions::Regions::default();
        let reads = assemble(&observations, |x, y| [x, y], &mut regions);
        assert_eq!(reads.len(), 2);
        for (read, top) in reads.iter().zip([20., 98.]) {
            assert_eq!(read.text, "A");
            assert!((read.polygon[0][1] - top).abs() < 1.);
        }
    }
}
