//! Bounded source-pixel evidence for consolidating bands of one linear symbol.
use crate::Format;
use crate::multiformat::formats::LINEAR_MASK;
use crate::multiformat::numeric::{f64_usize, usize_f64};
use crate::scanner::geometry::{distance, lerp};
use crate::scanner::read::{Read, is_retail};
use crate::scanner::{Gray, Quad, geometry};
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
fn centre([a, b]: Row) -> [f64; 2] {
    midpoint(a, b)
}
/// The sides of the outlines `a` and `b` that face each other across the bars, both from the same
/// end of the bars, or one side twice if the outlines overlap; `None` if they do not line up.
fn facing(a: Quad, b: Quad) -> Option<[Row; 2]> {
    /// Greatest shift along the bars' row, in lengths of the outlines, and sine of their angle.
    const SHIFT: f64 = 0.06;
    const TURN: f64 = 0.14;
    let across = |[p, q]: Row| [q[0] - p[0], q[1] - p[1]];
    let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
    let u = across(line(a));
    let b = if dot(u, across(line(b))) < 0. {
        [b[2], b[3], b[0], b[1]]
    } else {
        b
    };
    let centres = [a, b].map(|q| centre(line(q)));
    let side = |of: Quad, to: [f64; 2]| {
        let sides = [[of[0], of[1]], [of[3], of[2]]];
        let nearer = distance(centre(sides[0]), to) < distance(centre(sides[1]), to);
        sides[usize::from(!nearer)]
    };
    let [near, far] = [side(a, centres[1]), side(b, centres[0])];
    let v = across(far);
    let most = length(a).max(length(b)).powi(2);
    let apart = |end: usize| dot(across([near[end], far[end]]), u).abs() > SHIFT * most;
    if apart(0) || apart(1) || (u[0] * v[1] - u[1] * v[0]).abs() > TURN * most {
        return None;
    }
    let gap = across([centre(near), centre(far)]);
    let overlap = dot(gap, across(centres)) <= 0.;
    Some([near, if overlap { near } else { far }])
}

struct Evidence<'a> {
    image: Gray<'a>,
    remaining: usize,
}
impl Evidence<'_> {
    /// Luminance of the pixel at `p`, or `None` outside the image.
    fn pixel(&self, p: [f64; 2]) -> Option<f64> {
        let [x, y] = p.map(|v| (v + 0.5).floor());
        if !(0. ..usize_f64(self.image.width)).contains(&x)
            || !(0. ..usize_f64(self.image.height)).contains(&y)
        {
            return None;
        }
        Some(self.image.at(f64_usize(x), f64_usize(y)))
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

    /// Whether the outlines `a` and `b` of equal reads are close parts of one label: no strip of
    /// bare paper lies between them. A crease, a stain or tape hides bars, too, but does not part
    /// two labels, unless it leaves two parts of about equal height: then it is the ground
    /// between two labels.
    fn parts_of_one(&mut self, a: Quad, b: Quad) -> bool {
        /// Greatest distance across the bars, in lengths of the label.
        const APART: f64 = 0.1;
        /// Least share of the variance across the bars on a row that shows any print.
        const PRINT: f64 = 0.03;
        /// Least height of the lower part, in heights of the other, if they are two labels.
        const ALIKE: f64 = 0.6;
        let Some([near, far]) = facing(a, b) else {
            return false;
        };
        let row = line(a);
        let apart = distance(centre(near), centre(far));
        if apart < 1. || apart > APART * distance(row[0], row[1]) {
            return apart < 1.;
        }
        let Some((level, print)) = self.spread(row) else {
            return false;
        };
        let beside = [-0.03, -0.015, 1.015, 1.03]
            .map(|t| self.pixel(lerp(row[0], row[1], t)).unwrap_or(255.));
        let paper = levels(&beside).1 - level;
        let height = |q: Quad| distance(midpoint(q[0], q[1]), midpoint(q[2], q[3]));
        let (low, high) = levels(&[a, b].map(height));
        let alike = low > ALIKE * high;
        let mut bare = 0.;
        between(near, far, 2.).is_some_and(|mut rows| {
            rows.all(|row| {
                let spread = self.spread(row);
                let is_bare = spread.is_some_and(|(mean, variance)| {
                    variance < PRINT * print && (alike || (mean - level) * paper > 0.)
                });
                bare = if is_bare { bare + 0.5 } else { 0. };
                bare < BLANK
            })
        })
    }

    /// The mean and the variance of the samples of the row, or `None` outside the image.
    fn spread(&mut self, row: Row) -> Option<(f64, f64)> {
        self.remaining = self.remaining.checked_sub(PROFILE)?;
        let [mut sum, mut squares] = [0.; 2];
        for i in 0..PROFILE {
            let value = self.pixel(sample(row, i))?;
            sum += value;
            squares += value * value;
        }
        let mean = sum / usize_f64(PROFILE);
        Some((mean, squares / usize_f64(PROFILE) - mean * mean))
    }

    /// Whether most samples stay dark or light on all rows from `a` to `b`.
    fn connected(&mut self, a: Row, b: Row) -> bool {
        /// Most samples of a row that may differ from row `a`: bars little wider than a pixel
        /// reach this limit, while paper, text or another symbol differ in about half.
        const DIFFERENT: u32 = 20;
        // Rows too far apart cost nothing: a sheet can hold hundreds of equal labels.
        let Some(mut rows) = between(a, b, 1.) else {
            return false;
        };
        let Some(reference) = self.bits(a) else {
            return false;
        };
        let (mut dark, mut light) = (reference, !reference);
        let least = [dark, light].map(|bits| 4.max(bits.count_ones().div_ceil(4)));
        rows.all(|row| {
            self.bits(row).is_some_and(|bits| {
                dark &= bits;
                light &= !bits;
                (reference ^ bits).count_ones() <= DIFFERENT
                    && dark.count_ones() >= least[0]
                    && light.count_ones() >= least[1]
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
    fn smooth(&mut self, p: [f64; 2]) -> Option<f64> {
        self.remaining = self.remaining.checked_sub(4)?;
        let [right, bottom] =
            [self.image.width, self.image.height].map(|side| usize_f64(side) - 1.);
        if !(0. ..right).contains(&p[0]) || !(0. ..bottom).contains(&p[1]) {
            return None;
        }
        Some(self.image.level_within(p[0], p[1]))
    }
}

/// Samples of a row, one for each bit of [`Evidence::bits`].
const PROFILE: usize = 64;
/// Pixels of bare paper that part two labels.
const BLANK: f64 = 2.;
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

impl Read {
    /// Whether the read is a bar code, whose bars show where the symbol ends.
    fn supported(&self) -> bool {
        !self.text.is_empty() && self.format as u64 & LINEAR_MASK != 0
    }

    fn same_symbol(&self, other: &Self) -> bool {
        self.text == other.text
            && self.format == other.format
            && self.gs1.unwrap_or(false) == other.gs1.unwrap_or(false)
            && self.reader_initialization.unwrap_or(false)
                == other.reader_initialization.unwrap_or(false)
    }
}

/// Whether the bars of `a` go on beyond those that `b` was read from.
fn longer(a: &Read, b: &Read) -> bool {
    length(a.polygon) > 1.2 * length(b.polygon)
}

// An ITF or DataBar Limited interpretation, weak or of only part of the bars, may occupy bars
// already established as a supported checksum-valid retail symbol, or an ITF one those of a
// Code 39 symbol (whose nine-element characters fill the ten runs of an ITF digit pair).
fn conflicts(weak: &Read, strong: &Read) -> bool {
    let itf = weak.format == Format::Itf;
    if strong.support < 3 || !(itf || weak.format == Format::DataBarLimited) {
        return false;
    }
    match strong.format {
        Format::Code39 => itf && weak.support <= strong.support,
        format => is_retail(format) && (itf && weak.support <= 2 || longer(strong, weak)),
    }
}

/// Merge the reads of one symbol whose outlines overlap, adjoin or cross the same bars into the
/// best supported. This costs far less than an area for each and needs no measured end of the
/// bars.
fn merge_outlines(mut reads: Vec<Read>, evidence: &mut Evidence<'_>) -> Vec<Read> {
    reads.sort_by_key(|b| std::cmp::Reverse(b.support));
    let mut result: Vec<Read> = Vec::new();
    for read in reads {
        let owner = result.iter_mut().find_map(|other| {
            // Rows misread on a few lines can fit in with the others of a stacked symbol.
            let stacked = read.assembled_rows && other.assembled_rows && other.supported();
            let same = read.supported()
                && (read.same_symbol(other) || stacked)
                && (geometry::overlap_quads(&other.polygon, &read.polygon).0 >= 0.65
                    || !read.assembled_rows
                        && !other.assembled_rows
                        && (evidence.parts_of_one(other.polygon, read.polygon)
                            || evidence.join(&mut other.polygon, read.polygon)));
            same.then_some(other)
        });
        match owner {
            Some(other) => other.sources.extend(read.sources),
            None => result.push(read),
        }
    }
    result
}

/// Merge the reads on the area of one symbol and drop those that a stronger read there
/// refutes. `reads` come in the order of their support; `geometry` replaces the outlines of
/// the kept reads with the areas.
fn merge_areas(mut reads: Vec<Read>, evidence: &mut Evidence<'_>, geometry: bool) -> Vec<Read> {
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
        let joined = owners.iter_mut().find(|(j, area)| {
            reads[*j].same_symbol(read)
                && (evidence.parts_of_one(area.polygon, grown.polygon)
                    || facing(area.polygon, grown.polygon)
                        .is_some_and(|[near, far]| evidence.connected(near, far)))
        });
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
    // An area may have grown over the rows that a stacked reader read the same symbol from.
    for i in (0..reads.len()).filter(|&i| reads[i].assembled_rows) {
        let mut owners = owners.iter();
        let same = |(j, area): &&(usize, area::Area)| {
            reads[*j].same_symbol(&reads[i]) && area.owns(reads[i].polygon)
        };
        if let Some(&(j, _)) = owners.find(same) {
            absorbed.push((j, i));
            keep[i] = false;
        }
    }
    for (owner, read) in absorbed {
        let sources = std::mem::take(&mut reads[read].sources);
        reads[owner].sources.extend(sources);
    }
    reads
        .into_iter()
        .zip(keep)
        .filter_map(|(r, k)| k.then_some(r))
        .collect()
}

/// One read for each symbol; see [`merge_outlines`] and [`merge_areas`]. The decoded outlines
/// that make up a read become its sources.
fn consolidate(mut reads: Vec<Read>, image: Gray<'_>, geometry: bool) -> Vec<Read> {
    for read in &mut reads {
        read.sources.insert(0, read.polygon);
    }
    // Each grown area samples about 25-200 thousand budget units (4 per sample).
    let mut evidence = Evidence {
        image,
        remaining: 65_536 * reads.len().max(32),
    };
    let mut reads = merge_areas(
        merge_outlines(reads, &mut evidence),
        &mut evidence,
        geometry,
    );
    for read in &mut reads {
        read.sources.retain(|q| *q != read.polygon);
    }
    reads
}

/// Consolidate intermediate reads; decoded outlines stay unchanged.
pub(crate) fn merge(reads: Vec<Read>, image: Gray<'_>) -> Vec<Read> {
    consolidate(reads, image, false)
}

/// Consolidate the reads returned to the caller, with outlines grown to the symbol areas.
pub(crate) fn merge_output(reads: Vec<Read>, image: Gray<'_>) -> Vec<Read> {
    consolidate(reads, image, true)
}

/// Whether `a` and `b`, outlines of the same text, are parts of one label.
pub(crate) fn parts_of_one(a: Quad, b: Quad, image: Gray<'_>) -> bool {
    let mut evidence = Evidence {
        image,
        remaining: 32768,
    };
    evidence.parts_of_one(a, b)
}

/// Whether the rows `a` and `b` of one box cross the same bars without a gap between them.
pub(crate) fn connect_fast(a: Row, b: Row, image: Gray<'_>, remaining: &mut usize) -> bool {
    let mut evidence = Evidence {
        image,
        remaining: *remaining,
    };
    let connected = evidence.connected(a, b);
    *remaining = evidence.remaining;
    connected
}

#[cfg(test)]
mod tests;
