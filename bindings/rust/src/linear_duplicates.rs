//! Bounded source-pixel evidence for consolidating bands of one linear symbol.
use crate::{
    Image, Quad,
    geometry::{distance, lerp},
};
use barcode_research_core::numeric::{f64_usize, usize_f64};
mod area;

/// The ends of a row across the bars.
type Row = [[f64; 2]; 2];

fn midpoint(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0].midpoint(b[0]), a[1].midpoint(b[1])]
}
fn line(q: Quad) -> Row {
    [midpoint(q[0], q[3]), midpoint(q[1], q[2])]
}
/// Length along the bars' row.
fn length(q: Quad) -> f64 {
    let [a, b] = line(q);
    distance(a, b)
}
struct Evidence<'a> {
    image: Image<'a>,
    remaining: usize,
}
impl Evidence<'_> {
    /// Luminance of the pixel at `p`, or `None` outside the image.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Checked against the image sides first."
    )]
    fn pixel(&self, p: [f64; 2]) -> Option<f64> {
        let [x, y] = p.map(|v| (v + 0.5).floor());
        if !(0. ..usize_f64(self.image.width)).contains(&x)
            || !(0. ..usize_f64(self.image.height)).contains(&y)
        {
            return None;
        }
        let at = y as usize * self.image.stride + x as usize * self.image.channels;
        Some(self.image.fixed_luminance(at))
    }

    /// The samples of the row darker than the middle of its levels, as bits, or `None` for a
    /// row without contrast or outside the image.
    fn bits(&mut self, row: Row) -> Option<u64> {
        self.remaining = self.remaining.checked_sub(PROFILE)?;
        let mut values = [0.; PROFILE];
        for (i, value) in values.iter_mut().enumerate() {
            *value = self.pixel(sample(row, i))?;
        }
        let (lo, hi) = levels(&values);
        let dark = |&i: &usize| values[i] < lo.midpoint(hi);
        (hi - lo >= LEAST_CONTRAST).then(|| {
            let samples = (0..PROFILE).filter(dark);
            samples.fold(0, |bits, i| bits | 1 << i)
        })
    }

    /// Whether [`Self::bits`] has a value, at the same cost to the budget.
    fn has_contrast(&mut self, row: Row) -> bool {
        let Some(remaining) = self.remaining.checked_sub(PROFILE) else {
            return false;
        };
        self.remaining = remaining;
        let (mut lo, mut hi) = (255_f64, 0_f64);
        [0, PROFILE - 1]
            .iter()
            .all(|&end| self.pixel(sample(row, end)).is_some())
            && (0..PROFILE)
                .filter_map(|i| self.pixel(sample(row, i)))
                .any(|value| {
                    (lo, hi) = (lo.min(value), hi.max(value));
                    hi - lo >= LEAST_CONTRAST
                })
    }

    /// Whether `a` and `b` are adjacent strips of one symbol, not equal symbols with a blank
    /// strip of at least two pixels between them.
    fn strips(&mut self, a: Quad, b: Quad) -> bool {
        const BLANK_ROWS: usize = 4;
        let mut blank = 0;
        crate::geometry::adjacent_strips(&a, &b)
            && !between(line(a), line(b), 2.).is_some_and(|mut rows| {
                rows.any(|row| {
                    blank = if self.has_contrast(row) { 0 } else { blank + 1 };
                    blank == BLANK_ROWS
                })
            })
    }

    /// Whether most samples stay dark or light on all rows from `a` to `b`.
    fn connected(&mut self, a: Row, b: Row) -> bool {
        /// Most samples of a row that may differ from row `a`: bars little wider than a pixel
        /// reach this limit, while paper, text or another symbol differ in about half.
        const DIFFERENT: u32 = 20;
        let Some(reference) = self.bits(a) else {
            return false;
        };
        let (mut dark, mut light) = (reference, !reference);
        let least = [dark, light].map(|bits| 4.max(bits.count_ones().div_ceil(4)));
        between(a, b, 1.).is_some_and(|mut rows| {
            rows.all(|row| {
                self.bits(row).is_some_and(|bits| {
                    dark &= bits;
                    light &= !bits;
                    (reference ^ bits).count_ones() <= DIFFERENT
                        && dark.count_ones() >= least[0]
                        && light.count_ones() >= least[1]
                })
            })
        })
    }

    /// Extend `a` to `b` if the same bars run through both, from whichever end each was read.
    fn join(&mut self, a: &mut Quad, b: Quad) -> bool {
        let towards = |from: Row, to: Row| {
            let [from, to] = [from, to].map(|[p, q]| [q[0] - p[0], q[1] - p[1]]);
            from[0] * to[0] + from[1] * to[1] > 0.
        };
        let turned = [b[2], b[3], b[0], b[1]];
        let b = if towards(line(*a), line(b)) {
            b
        } else {
            turned
        };
        let connected = self.connected(line(*a), line(b));
        if connected {
            let middle = |q: Quad| midpoint(line(q)[0], line(q)[1]);
            let down = [midpoint(a[0], a[1]), midpoint(a[2], a[3])];
            let below = towards(down, [middle(*a), middle(b)]);
            let [top, bottom] = if below { [*a, b] } else { [b, *a] };
            *a = [top[0], top[1], bottom[2], bottom[3]];
        }
        connected
    }

    /// Luminance at `p` between four pixels, or `None` outside the image.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Checked against the image sides first."
    )]
    fn smooth(&mut self, p: [f64; 2]) -> Option<f64> {
        self.remaining = self.remaining.checked_sub(4)?;
        let [right, bottom] =
            [self.image.width, self.image.height].map(|side| usize_f64(side) - 1.);
        if !(0. ..right).contains(&p[0]) || !(0. ..bottom).contains(&p[1]) {
            return None;
        }
        let (x, y) = (p[0].floor() as usize, p[1].floor() as usize);
        let gray = |x: usize, y: usize| {
            let at = y * self.image.stride + x * self.image.channels;
            self.image.fixed_luminance(at)
        };
        let (fx, fy) = (p[0] - p[0].floor(), p[1] - p[1].floor());
        Some(
            (gray(x, y) * (1. - fx) + gray(x + 1, y) * fx) * (1. - fy)
                + (gray(x, y + 1) * (1. - fx) + gray(x + 1, y + 1) * fx) * fy,
        )
    }
}

/// Samples of a row, one for each bit of [`Evidence::bits`].
const PROFILE: usize = 64;
/// Least difference between the levels of ink and paper.
const LEAST_CONTRAST: f64 = 24.;

/// Sample `i` of [`PROFILE`] along `row`.
fn sample(row: Row, i: usize) -> [f64; 2] {
    lerp(row[0], row[1], (usize_f64(i) + 0.5) / usize_f64(PROFILE))
}

/// The least and the greatest of `values`.
fn levels(values: &[f64]) -> (f64, f64) {
    let start = (f64::INFINITY, f64::NEG_INFINITY);
    let levels = values.iter();
    levels.fold(start, |(lo, hi), &v| (lo.min(v), hi.max(v)))
}

/// The rows from `a` to `b`, `density` for each pixel between them; `None` for one row or rows
/// far apart.
fn between(a: Row, b: Row, density: f64) -> Option<impl Iterator<Item = Row>> {
    let count = (distance(a[0], b[0]).max(distance(a[1], b[1])) * density).ceil();
    (1.0..=384. * density).contains(&count).then(|| {
        (0..=f64_usize(count)).map(move |i| [0, 1].map(|k| lerp(a[k], b[k], usize_f64(i) / count)))
    })
}

/// Algorithm inputs are typed; opaque payloads retain reader-specific evidence.
struct Read<T> {
    assembled_rows: bool,
    text: String,
    format: String,
    gs1: bool,
    reader_initialization: bool,
    support: u64,
    polygon: Quad,
    /// Outlines of the reads of the same symbol merged into this one, and of theirs.
    merged: Vec<Quad>,
    payload: T,
}

impl<T> Read<T> {
    /// Record that `other`, a read of the same symbol, was merged into this one.
    fn absorb(&mut self, other: &Self) {
        self.merged.push(other.polygon);
        self.merged.extend_from_slice(&other.merged);
    }

    /// Whether the read is a bar code, whose bars show where the symbol ends.
    fn supported(&self) -> bool {
        !self.text.is_empty()
            && (matches!(
                self.format.as_str(),
                "EAN13"
                    | "UPCA"
                    | "EAN8"
                    | "UPCE"
                    | "Code128"
                    | "Code39"
                    | "Code93"
                    | "ITF"
                    | "Codabar"
                    | "Telepen"
                    | "TelepenNumeric"
                    | "DataBar"
                    | "DataBarExpanded"
                    | "DataBarLimited"
                    | "MSIPlessey"
            ) || barcode_multiformat::linear::is_unchecked_opt_in(&self.format))
    }

    fn same_symbol(&self, other: &Self) -> bool {
        self.text == other.text
            && self.format == other.format
            && self.gs1 == other.gs1
            && self.reader_initialization == other.reader_initialization
    }
}

/// Whether the bars of `a` go on beyond those that `b` was read from.
fn longer<T>(a: &Read<T>, b: &Read<T>) -> bool {
    length(a.polygon) > 1.2 * length(b.polygon)
}

// An ITF or DataBar Limited interpretation, weak or of only part of the bars, may occupy bars
// already established as a supported checksum-valid retail symbol, or an ITF one those of a
// Code 39 symbol (whose nine-element characters fill the ten runs of an ITF digit pair).
fn conflicts<T>(weak: &Read<T>, strong: &Read<T>) -> bool {
    let itf = weak.format == "ITF";
    if strong.support < 3 || !(itf || weak.format == "DataBarLimited") {
        return false;
    }
    match strong.format.as_str() {
        "EAN13" | "UPCA" | "EAN8" | "UPCE" => (itf && weak.support <= 2) || longer(strong, weak),
        "Code39" => itf && weak.support <= strong.support,
        _ => false,
    }
}

/// Merge the reads of one symbol whose outlines overlap, adjoin or cross the same bars into the
/// best supported. This costs far less than an area for each and needs no measured end of the
/// bars.
fn merge_outlines<T>(mut reads: Vec<Read<T>>, evidence: &mut Evidence<'_>) -> Vec<Read<T>> {
    reads.sort_by_key(|b| std::cmp::Reverse(b.support));
    let mut result: Vec<Read<T>> = Vec::new();
    for read in reads {
        let owner = result.iter_mut().find_map(|other| {
            let same = read.supported()
                && read.same_symbol(other)
                && (crate::geometry::overlap_quads(&other.polygon, &read.polygon).0 >= 0.65
                    || !read.assembled_rows
                        && !other.assembled_rows
                        && (evidence.strips(other.polygon, read.polygon)
                            || evidence.join(&mut other.polygon, read.polygon)));
            same.then_some(other)
        });
        match owner {
            Some(other) => other.absorb(&read),
            None => result.push(read),
        }
    }
    result
}

/// Merge the reads on the area of one symbol and drop those that a stronger read there
/// refutes. `reads` come in the order of their support; `geometry` replaces the outlines of
/// the kept reads with the areas.
fn merge_areas<T>(
    mut reads: Vec<Read<T>>,
    evidence: &mut Evidence<'_>,
    geometry: bool,
) -> Vec<Read<T>> {
    let mut owners: Vec<(usize, area::Area)> = Vec::new();
    let mut keep = vec![true; reads.len()];
    // (owner, read) pairs of the same symbol where the owner's area takes the read.
    let mut absorbed: Vec<(usize, usize)> = Vec::new();
    for i in 0..reads.len() {
        let read = &reads[i];
        if !read.supported() || read.assembled_rows {
            continue;
        }
        let owner = owners.iter().find(|(j, area)| {
            let owner = &reads[*j];
            let refuted = conflicts(read, owner)
                || owner.support >= 3 && !longer(read, owner) && !conflicts(owner, read);
            (owner.same_symbol(read) || refuted) && area.owns(read.polygon)
        });
        if let Some((j, _)) = owner {
            if reads[*j].same_symbol(read) {
                absorbed.push((*j, i));
            }
            keep[i] = false;
            continue;
        }
        let Some(grown) = area::grow(evidence, read.polygon) else {
            continue;
        };
        // An interruption such as glare can split one symbol into two grown areas.
        let joined = owners
            .iter_mut()
            .find(|(j, area)| reads[*j].same_symbol(read) && area.adjoins(&grown, evidence));
        if let Some((j, area)) = joined {
            area.absorb(&grown);
            absorbed.push((*j, i));
            if geometry {
                reads[*j].polygon = area.polygon;
            }
            keep[i] = false;
            continue;
        }
        // A read of part of the bars can have more rows than the read that refutes it.
        owners.retain(|(j, _)| {
            keep[*j] = !(conflicts(&reads[*j], read) && grown.owns(reads[*j].polygon));
            keep[*j]
        });
        // Intermediate merges keep decoded outlines: later admission samples along them.
        if geometry {
            reads[i].polygon = grown.polygon;
        }
        owners.push((i, grown));
    }
    for (owner, read) in absorbed {
        let (polygon, merged) = (reads[read].polygon, std::mem::take(&mut reads[read].merged));
        reads[owner].merged.push(polygon);
        reads[owner].merged.extend(merged);
    }
    reads
        .into_iter()
        .zip(keep)
        .filter_map(|(r, k)| k.then_some(r))
        .collect()
}

/// One read for each symbol; see [`merge_outlines`] and [`merge_areas`].
fn consolidate<T>(reads: Vec<Read<T>>, image: Image<'_>, geometry: bool) -> Vec<Read<T>> {
    // Each grown area samples about 25-200 thousand budget units (4 per sample).
    let mut evidence = Evidence {
        image,
        remaining: 65_536 * reads.len().max(32),
    };
    let reads = merge_outlines(reads, &mut evidence);
    merge_areas(reads, &mut evidence, geometry)
}

/// Consolidate intermediate reads; decoded outlines stay unchanged.
#[cfg(any(not(feature = "low"), test))]
pub(crate) fn merge(reads: Vec<crate::read::Read>, image: Image<'_>) -> Vec<crate::read::Read> {
    merge_reads(reads, image, false)
}

/// Consolidate the reads returned to the caller, with outlines grown to the symbol areas.
pub(crate) fn merge_output(
    reads: Vec<crate::read::Read>,
    image: Image<'_>,
) -> Vec<crate::read::Read> {
    merge_reads(reads, image, true)
}

fn merge_reads(
    reads: Vec<crate::read::Read>,
    image: Image<'_>,
    geometry: bool,
) -> Vec<crate::read::Read> {
    let reads = reads.into_iter().map(wrap).collect();
    consolidate(reads, image, geometry)
        .into_iter()
        .map(unwrap)
        .collect()
}

/// A typed read prepared for consolidation; the outlines merged into it earlier stay merged.
fn wrap(value: crate::read::Read) -> Read<crate::read::Read> {
    Read {
        assembled_rows: value.assembled_rows,
        text: value.text.clone(),
        format: value.format.clone(),
        gs1: value.gs1.unwrap_or(false),
        reader_initialization: value.reader_initialization.unwrap_or(false),
        support: value.support,
        polygon: value.polygon,
        merged: value.sources.clone(),
        payload: value,
    }
}

/// The typed read with its consolidated outline. The outline it entered with and those
/// merged into it become its sources.
fn unwrap(mut read: Read<crate::read::Read>) -> crate::read::Read {
    let original = read.payload.polygon;
    read.payload.sources = std::iter::once(original)
        .chain(read.merged)
        .filter(|q| *q != read.polygon)
        .collect();
    read.payload.polygon = read.polygon;
    read.payload
}

/// Whether `a` and `b`, reads of the same text, are strips of one symbol: see
/// [`crate::geometry::adjacent_strips`], without blank rows between them.
#[cfg(feature = "low")]
pub(crate) fn strips(a: Quad, b: Quad, image: Image<'_>) -> bool {
    let mut evidence = Evidence {
        image,
        remaining: 32768,
    };
    evidence.strips(a, b)
}

/// Whether the rows `a` and `b` of one box cross the same bars without a gap between them.
pub(crate) fn connect_fast(a: Row, b: Row, image: Image<'_>, remaining: &mut usize) -> bool {
    let mut evidence = Evidence {
        image,
        remaining: *remaining,
    };
    let connected = evidence.connected(a, b);
    *remaining = evidence.remaining;
    connected
}

#[cfg(not(feature = "low"))]
pub(crate) fn merge_primary(reads: &mut Vec<crate::Barcode>, image: Image<'_>) {
    if reads.is_empty() {
        return;
    }
    let typed = std::mem::take(reads)
        .into_iter()
        .map(|read| Read {
            assembled_rows: false,
            text: read
                .detection
                .digits
                .iter()
                .map(|d| char::from(b'0' + d))
                .collect(),
            format: "EAN13".to_owned(),
            gs1: false,
            reader_initialization: false,
            support: u64::try_from(read.detection.support).unwrap_or(u64::MAX),
            polygon: read.detection.polygon,
            merged: Vec::new(),
            payload: read,
        })
        .collect();
    *reads = consolidate(typed, image, true)
        .into_iter()
        .map(|mut read| {
            read.payload.detection.polygon = read.polygon;
            read.payload
        })
        .collect();
}

#[cfg(test)]
mod tests;
