//! Boxes read from the gray levels of rows averaged along the bars, for blur and
//! pixel-scale modules that thresholded runs miss.
use super::{point, quad};
use crate::{
    Error, Image, ImageView, Quad,
    geometry::{lerp, overlap_quads},
    read::{Read, ReaderPayload},
};
use barcode_multiformat::{
    formats::{
        CODABAR, CODE39, CODE93, CODE128, DATALOGIC25, EAN8, EAN13, IATA25, INDUSTRIAL25, ITF,
        MATRIX25, MSI_PLESSEY, PHARMACODE, UPCA, UPCE,
    },
    gray_ean::{self, Symbol},
    gray_linear,
    linear::pharmacode_direction,
    numeric::{f32_usize, f64_f32, f64_usize, usize_f32},
    pharmacode,
};
use barcode_research_core::{fast_profile::Sampler, numeric::usize_f64};

/// Add a sampled row to the sum of the rows before it.
fn add(sum: &mut Vec<f32>, row: &[f32]) {
    sum.resize(row.len(), 0.);
    sum.iter_mut().zip(row).for_each(|(s, v)| *s += v);
}

/// A gray read of the symbol between the shares `ends` of the length of box `q`.
fn gray_read(q: Quad, ends: [f64; 2], text: String, format: &str, support: u64) -> Read {
    Read {
        assembled_rows: false,
        text,
        format: format.into(),
        polygon: quad(q, ends[0], ends[1], 0., 1.),
        support,
        axis: Some(0),
        candidate_indices: None,
        payload_bytes: None,
        addon: None,
        codabar_start_stop: None,
        gs1: None,
        reader_initialization: None,
        linked: false,
        structured_append: None,
        payload: ReaderPayload::default(),
        rank: None,
        sources: Vec::new(),
    }
}

/// Whether light bars on dark ground may lie between the samples `inner` of the gray `row`:
/// on either side, from just within them outwards, there is a blank strip as dark as the
/// ground. To be `sure`, it is wide and almost as dark as the bars, and the first one.
pub(super) fn dark_ground(row: &[f32], inner: [f32; 2], sure: bool) -> bool {
    /// Share of the bars at either end that may already be their margin.
    const WITHIN: f32 = 0.1;
    /// Most contrast of a blank strip as a share of that of the bars.
    const BLANK: f32 = 0.3;
    // Width of a strip as a share of that of the bars, and how much of their contrast it may
    // be lighter than the darkest bar.
    let ([width, same], strips) = if sure {
        ([0.05, 0.1], 1)
    } else {
        ([0.015, 0.3], usize::MAX)
    };
    let sample = |x: f32| f32_usize(x.max(0.)).min(row.len());
    let [from, to] = inner.map(sample);
    let bars = &row[from.min(to)..to];
    let darkest = |v: &[f32]| v.iter().copied().fold(255., f32::min);
    let contrast = |v: &[f32]| v.iter().copied().fold(0., f32::max) - darkest(v);
    let ground = darkest(bars) + same * contrast(bars);
    let most = BLANK * contrast(bars);
    let length = inner[1] - inner[0];
    let width = f32_usize(length * width).max(2);
    let blank = |v: &&[f32]| contrast(v) < most;
    let dark = |v: &[f32]| v.iter().sum::<f32>() < ground * usize_f32(width);
    let left = row[..sample(inner[0] + WITHIN * length)].windows(width);
    let right = row[sample(inner[1] - WITHIN * length)..].windows(width);
    let step = width / 2;
    left.rev()
        .step_by(step)
        .filter(blank)
        .take(strips)
        .any(dark)
        && right.step_by(step).filter(blank).take(strips).any(dark)
}

/// What `read` finds in the gray `row` across a box between the samples `inner`, or in its
/// negative on [`dark_ground`].
fn either_polarity<T>(
    row: &[f32],
    inner: [f32; 2],
    read: impl Fn(&[f32]) -> Option<T>,
) -> Option<T> {
    read(row).or_else(|| {
        dark_ground(row, inner, true)
            .then(|| read(&row.iter().map(|v| 255. - v).collect::<Vec<_>>()))
            .flatten()
    })
}

/// The retail symbols of the selected formats in box `q` (see [`gray_ean`]), which may hold
/// several side by side.
pub(crate) fn read_gray_retail(
    im: ImageView<'_>,
    q: Quad,
    selected: u64,
    sampler: &mut Sampler,
) -> Vec<Read> {
    match read_gray_symbol(im, q, selected, true, sampler) {
        Ok(read) => read.into_iter().collect(),
        Err(parts) => parts
            .into_iter()
            .filter_map(|[from, to]| {
                let part = quad(q, from, to, 0., 1.);
                read_gray_symbol(im, part, selected, false, sampler).ok()?
            })
            .collect(),
    }
}

/// The centers of the dark lines in `row`, each darker by `swing` than the light beside it.
fn dark_lines(row: &[f32], swing: f32) -> Vec<usize> {
    let mut lines = Vec::new();
    let (mut extreme, mut dark) = (0, true);
    for (i, &value) in row.iter().enumerate() {
        let beyond = if dark {
            row[extreme] - value
        } else {
            value - row[extreme]
        };
        if beyond > 0. {
            extreme = i;
        } else if -beyond > swing {
            if dark {
                lines.push(extreme);
            }
            (extreme, dark) = (i, !dark);
        }
    }
    lines
}

/// The shares of `row` that symbols side by side take: evenly spaced dark lines between gaps
/// wider than any in a symbol. `None` for fewer than two.
fn side_by_side(row: &[f32]) -> Option<Vec<[f64; 2]>> {
    /// Fewest bars of a symbol, with some blurred together: UPC-E has 17.
    const BARS: usize = 10;
    /// Share of the contrast that a bar needs, less than all of it under glare.
    const SWING: f32 = 0.15;
    /// Least distance of the bars beside a gap, in average distances: these are 3.5 modules, at
    /// most 6 in a symbol, and two quiet zones have 14.
    const GAP: f64 = 3.;
    let range = row
        .iter()
        .fold([f32::MAX, f32::MIN], |r, &v| [r[0].min(v), r[1].max(v)]);
    let bars = dark_lines(row, SWING * (range[1] - range[0]));
    let mut distances: Vec<usize> = bars.windows(2).map(|b| b[1] - b[0]).collect();
    distances.sort_unstable();
    let most = 2 * distances.get(distances.len() / 2)?;
    distances.retain(|&d| d <= most);
    let distance = usize_f64(distances.iter().sum()) / usize_f64(distances.len());
    let parts: Vec<_> = bars
        .chunk_by(|a, b| usize_f64(b - a) < GAP * distance)
        .filter(|symbol| symbol.len() >= BARS)
        .map(|symbol| {
            let ends = [symbol[0], symbol[symbol.len() - 1]].map(usize_f64);
            [ends[0] - distance / 6., ends[1] + distance / 6.].map(|x| x / usize_f64(row.len()))
        })
        .collect();
    (parts.len() > 1).then_some(parts)
}

/// The retail symbol of the selected formats in box `q`, or where [`side_by_side`] sees
/// several if they are to be `split`.
fn read_gray_symbol(
    im: ImageView<'_>,
    q: Quad,
    selected: u64,
    split: bool,
    sampler: &mut Sampler,
) -> Result<Option<Read>, Vec<[f64; 2]>> {
    const ROWS: usize = 13;
    const PAD: f64 = 0.25;
    /// Samples of a row; more are averaged.
    const SAMPLES: usize = 800;
    /// The whole symbol fits rows averaged over most of its height, which counts as the
    /// three rows that a primary read needs.
    const SUPPORT: u64 = 3;
    let mut sum = Vec::new();
    for row in 0..ROWS {
        let v = 0.2 + 0.6 * usize_f64(row) / usize_f64(ROWS - 1);
        sampler.sample_limited(im, point(q, -PAD, v), point(q, 1. + PAD, v), 2., 4096);
        add(&mut sum, sampler.values());
    }
    if split {
        let last = usize_f64(sum.len() - 1);
        let at = |u: f64| f64_usize((u + PAD) / (1. + 2. * PAD) * last);
        if let Some(parts) = side_by_side(&sum[at(0.)..at(1.)]) {
            return Err(parts);
        }
    }
    let group = sum.len().div_ceil(SAMPLES);
    let scale = 1. / usize_f32(ROWS * group);
    let row: Vec<f32> = sum
        .chunks_exact(group)
        .map(|samples| samples.iter().sum::<f32>() * scale)
        .collect();
    // Samples of the averaged row at a share of the box length, and back.
    let (last, group) = (usize_f64(sum.len() - 1), usize_f64(group));
    let at = |u: f64| f64_f32(((u + PAD) / (1. + 2. * PAD) * last + 0.5) / group - 0.5);
    let share = |x: f32| ((f64::from(x) + 0.5) * group - 0.5) / last * (1. + 2. * PAD) - PAD;
    let inner = [at(0.), at(1.)];
    Ok([
        (EAN13 | UPCA, Symbol::Ean13, "EAN13"),
        (EAN8, Symbol::Ean8, "EAN8"),
        (UPCE, Symbol::Upce, "UPCE"),
    ]
    .into_iter()
    .filter(|(formats, ..)| selected & formats != 0)
    .find_map(|(_, symbol, format)| {
        let found = either_polarity(&row, inner, |row| gray_ean::read(symbol, row, inner))?;
        let ends = found.ends.map(share);
        Some(gray_read(q, ends, found.text, format, SUPPORT))
    }))
}

/// The symbologies of the formats in `mask` that [`recover_gray_linear`] reads.
pub(crate) fn gray_symbologies(mask: u64) -> Vec<gray_linear::Symbology> {
    use gray_linear::Symbology;
    [
        (CODE128, Symbology::Code128),
        (CODE93, Symbology::Code93),
        (CODE39, Symbology::Code39),
        (ITF, Symbology::Itf),
        (CODABAR, Symbology::Codabar),
        (MSI_PLESSEY, Symbology::Msi),
        (INDUSTRIAL25, Symbology::Industrial25),
        (IATA25, Symbology::Iata25),
        (MATRIX25, Symbology::Matrix25),
        (DATALOGIC25, Symbology::Datalogic25),
        (PHARMACODE, Symbology::Pharmacode),
    ]
    .into_iter()
    .filter(|&(bit, _)| mask & bit != 0)
    .map(|(_, symbology)| symbology)
    .collect()
}

/// Boxes in a row without a read after which the rest are not tried.
const PATIENCE: usize = 6;

/// Read `symbologies` from the gray levels of rows averaged over the middle half of the
/// bars of each box (see [`gray_linear`]) that `known` reads and earlier boxes leave open,
/// and what a read leaves of its box, until [`PATIENCE`] boxes in a row read nothing.
pub(crate) fn recover_gray_linear<'a>(
    image: Image<'_>,
    proposals: impl IntoIterator<Item = &'a crate::Proposal>,
    symbologies: &[gray_linear::Symbology],
    known: &[Read],
    sampler: &mut Sampler,
) -> Result<Vec<Read>, Error> {
    let im = ImageView::new(
        image.data,
        image.width,
        image.height,
        image.channels,
        image.stride,
    )?;
    let mut reads: Vec<Read> = Vec::new();
    let taken = |reads: &[Read], q: &Quad, share: f64| {
        let mut all = known.iter().chain(reads);
        all.any(|read| overlap_quads(q, &read.polygon).1 > share)
    };
    let mut misses = 0;
    for proposal in proposals {
        let q = proposal.polygon;
        if taken(&reads, &q, 0.5) {
            continue;
        }
        // The shares of the box still to read: beside a symbol there may be more.
        let mut open = vec![[0., 1.]];
        let before = reads.len();
        while let Some([from, to]) = open.pop() {
            let part = quad(q, from, to, 0., 1.);
            if let Some((read, ends)) = read_gray_box(im, part, symbologies, sampler) {
                let [left, right] = ends.map(|end| from + (to - from) * end.clamp(0., 1.));
                let width = right - left;
                if width > LEAST_READ {
                    let rest = [[from, left], [right, to]].into_iter();
                    open.extend(rest.filter(|r| r[1] - r[0] >= width.min(LEAST_REST)));
                }
                reads.push(read);
            } else if reads.len() == before {
                let taken = |q: &Quad| taken(&reads, q, 0.05);
                let read = read_lengthened(im, q, symbologies, taken, sampler);
                reads.extend(read);
            }
        }
        misses = if reads.len() > before { 0 } else { misses + 1 };
        if misses == PATIENCE {
            break;
        }
    }
    Ok(reads)
}

/// Share of a box that is searched for another symbol even beside a wider one.
const LEAST_REST: f64 = 0.2;
/// Least share of a box that a read takes for its rest to be searched, which limits the reads.
const LEAST_READ: f64 = 0.05;

/// The gray read of `symbologies` in box `q` made longer by [`lengthened`], unless a longer
/// one is `taken`.
fn read_lengthened(
    im: ImageView<'_>,
    mut q: Quad,
    symbologies: &[gray_linear::Symbology],
    taken: impl Fn(&Quad) -> bool,
    sampler: &mut Sampler,
) -> Option<Read> {
    for _ in 0..LENGTHENINGS {
        let (longer, open) = lengthened(im, q, sampler)?;
        if taken(&longer) {
            return None;
        }
        let read = read_gray_box(im, longer, symbologies, sampler);
        if read.is_some() || !open {
            return read.map(|r| r.0);
        }
        q = longer;
    }
    None
}

/// The gray read of `symbologies` in box `q` (see [`recover_gray_linear`]) and between which
/// shares of the box its symbol lies, whichever way it reads.
fn read_gray_box(
    im: ImageView<'_>,
    q: Quad,
    symbologies: &[gray_linear::Symbology],
    sampler: &mut Sampler,
) -> Option<(Read, [f64; 2])> {
    const ROWS: usize = 9;
    const PAD: f64 = 0.15;
    // Rows above the middle one, the middle one and those below, summed apart.
    let mut halves: [Vec<f32>; 3] = Default::default();
    for row in 0..ROWS {
        let v = 0.25 + 0.5 * usize_f64(row) / usize_f64(ROWS - 1);
        sampler.sample_limited(im, point(q, -PAD, v), point(q, 1. + PAD, v), 2., 4096);
        let half = &mut halves[match row.cmp(&(ROWS / 2)) {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Greater => 2,
        }];
        add(half, sampler.values());
    }
    let [upper, middle, lower] = &halves;
    let scale = 1. / usize_f32(ROWS);
    let sum: Vec<f32> = upper
        .iter()
        .zip(middle)
        .zip(lower)
        .map(|((a, b), c)| (a + b + c) * scale)
        .collect();
    let last = usize_f64(sum.len() - 1);
    let middle = lerp(q[0], q[3], 0.5);
    let end = lerp(q[1], q[2], 0.5);
    let length = (end[0] - middle[0]).hypot(end[1] - middle[1]) * (1. + 2. * PAD);
    let at = |u: f64| f64_f32((u + PAD) / (1. + 2. * PAD) * last);
    // Bars run across the box: without a check character, require the upper
    // and lower rows to agree, as they do not in other textures.
    let inner = [at(0.), at(1.)];
    let agrees = agreement(upper, lower, inner) >= MIN_AGREEMENT;
    let px_per_sample = f64_f32(length / last);
    let symbologies = symbologies
        .iter()
        .copied()
        .filter(|symbology| agrees || symbology.has_check());
    let found = either_polarity(&sum, inner, |row| {
        gray_linear::read(symbologies.clone(), row, inner, px_per_sample)
    })?;
    let u = |x: f32| f64::from(x) / last * (1. + 2. * PAD) - PAD;
    let (mut left, mut right) = (u(found.ends[0]), u(found.ends[1]));
    let mut read = found.read;
    if read.format == "Pharmacode" {
        // Its value depends on the reading direction, which the image defines.
        let sign = if left < right { 1. } else { -1. };
        if !pharmacode_direction(sign * (end[0] - middle[0]), sign * (end[1] - middle[1])) {
            let mut bars = pharmacode::bars(read.text.parse().ok()?);
            bars.reverse();
            read.text = pharmacode::value(&bars)?.to_string();
            (left, right) = (right, left);
        }
    }
    let read = Read {
        codabar_start_stop: read.codabar_start_stop,
        gs1: Some(read.gs1),
        reader_initialization: read.reader_initialization.then_some(true),
        linked: read.linked,
        payload: ReaderPayload {
            error: Some(f64::from(read.error)),
        },
        ..gray_read(q, [left, right], read.text, read.format, 1)
    };
    Some((read, [left.min(right), left.max(right)]))
}

/// Lengthenings of a box whose edges continue as far as the last one looked.
const LENGTHENINGS: usize = 2;

/// Box `q` lengthened along its scan axis over the edges that continue beyond its ends
/// in its middle row, up to a light or flat gap of ten pixels: a symbol about a pixel
/// per module is often located only in part. Also whether the edges continue to the
/// end of the reach. `None` if it barely grows.
fn lengthened(im: ImageView<'_>, q: Quad, sampler: &mut Sampler) -> Option<(Quad, bool)> {
    // Box lengths searched beyond each end, samples per pixel and the gap that ends a
    // symbol, in samples.
    const REACH: f64 = 1.5;
    const DENSITY: f64 = 2.;
    const GAP: usize = 20;
    sampler.sample_limited(
        im,
        point(q, -REACH, 0.5),
        point(q, 1. + REACH, 0.5),
        DENSITY,
        4096,
    );
    let values = sampler.values();
    let steps: Vec<f32> = values.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let last = usize_f64(steps.len());
    let at = |u: f64| f64_usize(((u + REACH) / (1. + 2. * REACH) * last).round());
    let (first, end) = (at(0.), at(1.).min(steps.len()));
    if end <= first + GAP {
        return None;
    }
    let inside = steps[first..end].iter().sum::<f32>() / usize_f32(end - first);
    let active = |&step: &f32| step >= inside * 0.3;
    // The last active step before a gap of `GAP` steps, walking out from the box.
    let reach = |walk: &mut dyn Iterator<Item = (usize, &f32)>, from: usize| {
        let mut edge = from;
        for (i, step) in walk {
            if active(step) {
                edge = i;
            } else if i.abs_diff(edge) > GAP {
                break;
            }
        }
        edge
    };
    let right = reach(&mut steps.iter().enumerate().skip(end), end);
    let left = reach(&mut steps.iter().enumerate().take(first).rev(), first);
    let u = |i: usize| usize_f64(i) / last * (1. + 2. * REACH) - REACH;
    let (lo, hi) = (u(left), u(right + 1));
    let open = left == 0 || right + 1 >= steps.len();
    (hi - lo > 1.1).then(|| {
        (
            [
                point(q, lo, 0.),
                point(q, hi, 0.),
                point(q, hi, 1.),
                point(q, lo, 1.),
            ],
            open,
        )
    })
}
/// Correlation of the upper and lower rows of a box that unchecked gray reads need.
const MIN_AGREEMENT: f32 = 0.9;

/// Pearson correlation of `upper` and `lower` over the samples from `inner[0]` to `inner[1]`.
fn agreement(upper: &[f32], lower: &[f32], inner: [f32; 2]) -> f32 {
    let to = f32_usize(inner[1]).min(upper.len().min(lower.len()));
    let from = f32_usize(inner[0].max(0.)).min(to);
    let (upper, lower) = (&upper[from..to], &lower[from..to]);
    let count = usize_f32(upper.len().max(1));
    let mean = |v: &[f32]| v.iter().sum::<f32>() / count;
    let (mean_upper, mean_lower) = (mean(upper), mean(lower));
    let (mut cross, mut upper_energy, mut lower_energy) = (0., 0., 0.);
    for (u, l) in upper.iter().zip(lower) {
        let (u, l) = (u - mean_upper, l - mean_lower);
        cross += u * l;
        upper_energy += u * u;
        lower_energy += l * l;
    }
    let energy = upper_energy * lower_energy;
    if energy > 0. {
        cross / energy.sqrt()
    } else {
        0.
    }
}

#[cfg(test)]
mod side_by_side_tests {
    use super::side_by_side;

    /// Lines of the given widths in modules of four samples, dark first, on light ground.
    fn draw(symbols: usize, light: impl Fn(f32) -> f32) -> Vec<f32> {
        const WIDTHS: [usize; 11] = [1, 1, 2, 3, 1, 1, 4, 1, 1, 2, 1];
        let mut dark = Vec::new();
        for _ in 0..symbols {
            dark.extend([false; 4 * 7]);
            for (line, width) in WIDTHS.repeat(3).into_iter().enumerate() {
                dark.extend(vec![line % 2 == 0; 4 * width]);
            }
            dark.extend([false; 4 * 7]);
        }
        let last = super::usize_f32(dark.len() - 1);
        let shade = |(i, dark)| {
            if dark {
                light(super::usize_f32(i) / last)
            } else {
                220.
            }
        };
        dark.into_iter().enumerate().map(shade).collect()
    }

    #[test]
    fn a_row_of_symbols_is_divided_at_its_gaps() {
        assert!(side_by_side(&draw(1, |_| 40.)).is_none());
        // The bars of the middle symbol are washed out by glare.
        let glare = |x: f32| 40. + 130. * (1. - (3. * (2. * x - 1.)).abs()).max(0.);
        for shade in [(|_| 40.) as fn(f32) -> f32, glare] {
            let parts = side_by_side(&draw(3, shade)).unwrap();
            assert_eq!(parts.len(), 3);
            for (i, [from, to]) in (0_u32..).zip(parts) {
                let [left, right] = [7., 7. + 54.].map(|m| (f64::from(i) + m / 68.) / 3.);
                assert!((from - left).abs() < 0.01 && (to - right).abs() < 0.01);
            }
        }
    }
}
