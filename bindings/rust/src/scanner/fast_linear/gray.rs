//! Boxes read from the gray levels of rows averaged along the bars, for blur and
//! pixel-scale modules that thresholded runs miss.
use super::{point, quad};
use crate::Format;
use crate::multiformat::{RETAIL_ONLY, blur, fast_profile::Sampler, numeric::usize_f64};
use crate::multiformat::{
    formats::{
        CODABAR, CODE11, CODE39, CODE93, CODE128, DATALOGIC25, EAN8, EAN13, IATA25, INDUSTRIAL25,
        ITF, MATRIX25, MSI_PLESSEY, PHARMACODE, TELEPEN, UPCA, UPCE,
    },
    gray_ean::{self, Symbol, extremes},
    gray_linear,
    linear::pharmacode_direction,
    numeric::{f32_usize, f64_f32, f64_usize, usize_f32},
    pharmacode,
};
use crate::scanner::{
    Gray, Proposal, Quad,
    geometry::{distance, lerp, overlap_quads},
    read::Read,
};
use std::{
    iter,
    ops::{Range, RangeInclusive},
};

fn add(sum: &mut [f32], row: &[f32]) {
    sum.iter_mut().zip(row).for_each(|(s, v)| *s += v);
}

fn mean(rows: &[Vec<f32>]) -> Vec<f32> {
    let mut sum = vec![0.; rows.first().map_or(0, Vec::len)];
    for row in rows {
        add(&mut sum, row);
    }
    for v in &mut sum {
        *v /= usize_f32(rows.len());
    }
    sum
}

/// The level of the paper along `row`: its lightest places in the samples `seen` within the
/// image, carried over dark ones up to an eighth of the `length` of a box, and past `seen`.
fn paper(row: &[f32], seen: &Range<usize>, length: usize) -> Vec<f32> {
    /// Cells of the box whose lightest place counts, and how many it is carried on to.
    const CELLS: usize = 60;
    const REACH: usize = 4;
    let size = (length / CELLS).max(2);
    // A single light sample may be noise.
    let within = &row[seen.clone()];
    let smooth = within.windows(3).map(|w| (w[0] + 2. * w[1] + w[2]) / 4.);
    let smooth: Vec<f32> = smooth.collect();
    let lightest = |cell: &[f32]| cell.iter().copied().fold(0., f32::max);
    let cells: Vec<f32> = smooth.chunks(size).map(lightest).collect();
    let near = |cells: &[f32], of: fn(f32, f32) -> f32| -> Vec<f32> {
        let around = |i: usize| &cells[i.saturating_sub(REACH)..(i + REACH + 1).min(cells.len())];
        let places = (0..cells.len()).map(around);
        places
            .filter_map(|cells| cells.iter().copied().reduce(of))
            .collect()
    };
    let cells = near(&near(&cells, f32::max), f32::min);
    let place = |i: usize| {
        let i = i.clamp(seen.start, seen.end - 1) - seen.start;
        (usize_f32(i) + 0.5) / usize_f32(size) - 0.5
    };
    let mut paper = Vec::with_capacity(row.len());
    blur::sample(&cells, row.len(), place, &mut paper);
    paper
}

/// `rows` along the bars, with their `mean`, between the samples `inner` in even light, each
/// divided by the level of its paper. Beyond the outer bars the level stays as just within them.
/// The flag tells whether the paper beside them lies in the image, of which the samples `seen`
/// are, and is nearly as light in every row. `None` if the light is nearly even or no bars are in
/// the middle.
fn in_even_light(
    rows: &[Vec<f32>],
    mean: &[f32],
    inner: [usize; 2],
    seen: &Range<usize>,
) -> Option<(Vec<Vec<f32>>, bool)> {
    /// Least ratio of the lightest to the darkest paper.
    const UNEVEN: f32 = 1.4;
    /// The darkest paper that shows bars, and the level that all paper gets.
    const BLACK: f32 = 30.;
    const EVEN: f32 = 215.;
    /// Usual distances between two bars to look at beyond them, and the least share of the light
    /// between them there.
    const BEYOND: f64 = 2.;
    const LIGHT: f32 = 0.6;
    let length = inner[1] - inner[0];
    if seen.len() < length / 2 {
        return None;
    }
    let even = |row: &[f32], paper: &[f32]| -> Vec<f32> {
        let mut even = vec![EVEN; row.len()];
        for i in seen.clone() {
            even[i] = row[i] * EVEN / paper[i].max(BLACK);
        }
        even
    };
    let all = paper(mean, seen, length);
    let [dark, light] = extremes(&all[inner[0]..inner[1]]);
    if light < UNEVEN * dark.max(BLACK) {
        return None;
    }
    let ([first, third, last_but_two, last], distance) =
        bars_in_the_middle(&even(mean, &all), inner)?;
    let beyond = f64_usize(BEYOND * distance);
    let end = mean.len();
    let mut whole = true;
    let rows = rows.iter().map(|row| {
        let mut paper = paper(row, seen, length);
        for (between, beside, outside) in [
            (first..third, first.saturating_sub(beyond)..first, 0..first),
            (
                last_but_two..last,
                last..(last + beyond).min(end),
                last..end,
            ),
        ] {
            let light = extremes(&paper[between])[1];
            whole &= seen.start <= beside.start && beside.end <= seen.end;
            whole &= paper[beside].iter().all(|&paper| paper >= LIGHT * light);
            paper[outside].fill(light);
        }
        even(row, &paper)
    });
    Some((rows.collect(), whole))
}

/// The first and the third of the dark lines around the middle of `inner` in `row`, without a
/// wide gap between them, the last but two and the last, and their usual distance.
fn bars_in_the_middle(row: &[f32], inner: [usize; 2]) -> Option<([usize; 4], f64)> {
    let [low, high] = extremes(&row[inner[0]..inner[1]]);
    let bars = dark_lines(row, SWING * (high - low));
    let within = |bar: &&usize| (inner[0]..=inner[1]).contains(bar);
    let within: Vec<_> = bars.iter().filter(within).copied().collect();
    let distance = usual_distance(&within)?;
    let middle = usize::midpoint(inner[0], inner[1]);
    let bars = bars
        .chunk_by(|a, b| usize_f64(b - a) < GAP * distance)
        .find(|bars| (bars[0]..=bars[bars.len() - 1]).contains(&middle))?;
    let last = bars.len() - 1;
    (bars.len() >= FEW_BARS).then(|| ([bars[0], bars[2], bars[last - 2], bars[last]], distance))
}

/// The sum of `rows` across box `q` between the shares `ends` of its length, each sampled
/// `count` times.
fn sum_rows(
    im: Gray<'_>,
    q: Quad,
    ends: [f64; 2],
    rows: impl IntoIterator<Item = f64>,
    count: usize,
    sampler: &mut Sampler,
) -> Vec<f32> {
    let mut sum = vec![0.; count];
    sample_rows(im, q, ends, rows, count, sampler, |row| add(&mut sum, row));
    sum
}

/// Give `each` of `rows` across box `q` between the shares `ends` of its length, each sampled
/// `count` times.
fn sample_rows(
    im: Gray<'_>,
    q: Quad,
    ends: [f64; 2],
    rows: impl IntoIterator<Item = f64>,
    count: usize,
    sampler: &mut Sampler,
    mut each: impl FnMut(&[f32]),
) {
    for v in rows {
        let [from, to] = ends.map(|u| point(q, u, v));
        let density = (usize_f64(count) - 0.5) / distance(from, to);
        sampler.sample_limited(im, from, to, density, count);
        each(sampler.values());
    }
}

/// The mean of the darkest of `rows` at each place, which glare across the bars leaves, if
/// the `mean` of all shows bars under glare between the samples `inner`: `None` if the two
/// differ evenly, as by noise, or show other bars, as in texture, or not so many `bars`.
fn without_glare(
    rows: impl Iterator<Item = impl AsRef<[f32]>>,
    mean: &[f32],
    inner: Range<usize>,
    bars: &RangeInclusive<usize>,
) -> Option<Vec<f32>> {
    /// The darkest rows at a place.
    const DARKEST: usize = 4;
    /// Parts of the box compared, and the least mean difference in one of them, in shares of
    /// the contrast and of that in a usual part.
    const PARTS: usize = 8;
    const GLARE: f32 = 0.1;
    const UNEVEN: f32 = 2.;
    /// Least correlation of the two in the parts that differ least.
    const ALIKE: f32 = 0.99;
    let lined = |row: &[f32]| {
        let [low, high] = extremes(row);
        bars.contains(&dark_lines(row, SWING * (high - low)).len())
    };
    let all = mean.get(inner.clone()).filter(|all| lined(all))?;
    let mut darkest = vec![[255_f32; DARKEST]; mean.len()];
    for row in rows {
        for (darkest, &level) in darkest.iter_mut().zip(row.as_ref()) {
            let mut level = level;
            for dark in darkest {
                (*dark, level) = (dark.min(level), dark.max(level));
            }
        }
    }
    let dark = darkest
        .iter()
        .map(|levels| levels.iter().sum::<f32>() / usize_f32(DARKEST));
    let dark: Vec<f32> = dark.collect();
    let left = &dark[inner];
    let part = all.len().div_ceil(PARTS);
    let mut parts: Vec<_> = all
        .chunks(part)
        .zip(left.chunks(part))
        .map(|(all, left)| {
            let difference = all.iter().sum::<f32>() - left.iter().sum::<f32>();
            (difference / usize_f32(all.len()), all, left)
        })
        .collect();
    parts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let clear = parts.get(..PARTS / 2)?;
    let (usual, most) = (clear.last()?.0, parts.last()?.0);
    let [low, high] = extremes(all);
    let glare = most >= (GLARE * (high - low)).max(UNEVEN * usual)
        && agreement(
            &clear.iter().flat_map(|c| c.1).copied().collect::<Vec<_>>(),
            &clear.iter().flat_map(|c| c.2).copied().collect::<Vec<_>>(),
        ) >= ALIKE
        && lined(left);
    glare.then_some(dark)
}

/// The mean of rows with two samples a pixel without the blur of taking them between the
/// pixels, whose variance of a sixth of a pixel a twelfth of the second difference undoes.
fn sharpened(row: &[f32]) -> Vec<f32> {
    let at = |i: usize| row[i.min(row.len() - 1)];
    (0..row.len())
        .map(|i| row[i] + (2. * row[i] - at(i.saturating_sub(2)) - at(i + 2)) / 12.)
        .collect()
}

/// Two samples for each pixel of `share` lengths of box `q`.
fn samples(q: Quad, share: f64) -> usize {
    let middle = [lerp(q[0], q[3], 0.5), lerp(q[1], q[2], 0.5)];
    f64_usize(2. * share * distance(middle[0], middle[1])).clamp(32, 4096)
}

/// Those of `count` samples along the middle of box `q`, `pad` lengths longer at either end, that
/// lie in the image.
fn samples_in_image(im: Gray<'_>, q: Quad, pad: f64, count: usize) -> Option<Range<usize>> {
    let inside = |i: &usize| {
        let share = usize_f64(*i) / usize_f64(count - 1);
        let [x, y] = point(q, share * (1. + 2. * pad) - pad, 0.5);
        let [right, bottom] = [im.width, im.height].map(|side| usize_f64(side - 1));
        (0. ..=right).contains(&x) && (0. ..=bottom).contains(&y)
    };
    Some((0..count).find(inside)?..(0..count).rfind(inside)? + 1)
}

/// Whether light bars on dark ground may lie between the samples `inner` of the gray `row`:
/// on either side, from just within them outwards, there is a blank strip as dark as the
/// ground. To be `sure`, it is the first one, and wide or as dark as the bars.
pub(super) fn dark_ground(row: &[f32], inner: [f32; 2], sure: bool) -> bool {
    /// Most contrast of a blank strip as a share of that of the bars.
    const BLANK: f32 = 0.3;
    // Width of a strip as a share of that of the bars, how much of their contrast it may be
    // lighter than the darkest bar, and the share of the bars at either end that may already be
    // their margin: for the narrow first strip, too little for the guard and a wide bar.
    let (kinds, strips): (&[[f32; 3]], _) = if sure {
        (&[[0.05, 0.1, 0.1], [0.03, 0.2, 0.07]], 1)
    } else {
        (&[[0.015, 0.3, 0.1]], usize::MAX)
    };
    let sample = |x: f32| f32_usize(x.max(0.)).min(row.len());
    let [from, to] = inner.map(sample);
    let bars = &row[from.min(to)..to];
    let darkest = |v: &[f32]| v.iter().copied().fold(255., f32::min);
    let contrast = |v: &[f32]| v.iter().copied().fold(0., f32::max) - darkest(v);
    let (least, range) = (darkest(bars), contrast(bars));
    let blank = |v: &&[f32]| contrast(v) < BLANK * range;
    let length = inner[1] - inner[0];
    kinds.iter().any(|&[width, same, within]| {
        let width = f32_usize(length * width).max(2);
        let step = width / 2;
        let most = (least + same * range) * usize_f32(width);
        let dark = |v: &[f32]| v.iter().sum::<f32>() < most;
        let left = row[..sample(inner[0] + within * length)].windows(width);
        let right = row[sample(inner[1] - within * length)..].windows(width);
        left.rev()
            .step_by(step)
            .filter(blank)
            .take(strips)
            .any(dark)
            && right.step_by(step).filter(blank).take(strips).any(dark)
    })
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
/// several beside and above each other. EAN-13 is reported even if it is not selected, so that
/// its bars are not searched for other symbols.
pub(crate) fn read_gray_retail(
    im: Gray<'_>,
    q: Quad,
    selected: u64,
    sampler: &mut Sampler,
) -> Vec<Read> {
    let Some(q) = along_bars(im, q, sampler) else {
        return Vec::new();
    };
    let reads = match read_gray_symbol(im, q, selected, None, sampler) {
        Ok(Some(read)) => vec![read],
        Ok(None) => read_fitted(im, q, selected, sampler),
        Err(parts) => read_parts(im, q, &parts, selected, sampler),
    };
    reads
        .into_iter()
        .flat_map(|read| by_rows(im, read, selected, sampler))
        .collect()
}

/// The retail symbol of the selected formats that box `q` was already read as, from its gray
/// levels.
pub(super) fn reread(im: Gray<'_>, q: Quad, selected: u64, sampler: &mut Sampler) -> Option<Read> {
    let q = along_bars(im, q, sampler)?;
    let read = read_gray_symbol(im, q, selected, Some(0), sampler).ok()??;
    crate::scanner::formats::requested(read, selected)
}

/// The retail symbols in box `q` with its ends moved to close gaps, or to wide ones if these are
/// others (see [`fitted`]): the one in its middle and, if that reads, the others.
fn read_fitted(im: Gray<'_>, q: Quad, selected: u64, sampler: &mut Sampler) -> Vec<Read> {
    let mut tried = 0;
    for gap in [CLOSE_GAP, GAP] {
        let mut boxes = fitted(im, q, gap, sampler).into_iter();
        let Some(middle) = boxes.next().filter(|&(_, bars)| bars > tried) else {
            continue;
        };
        tried = middle.1;
        let mut read = |(q, bars)| {
            let reader = gray_ean::read_between;
            read_with(reader, im, q, selected, Some(bars), sampler).ok()?
        };
        if let Some(first) = read(middle) {
            return iter::once(first).chain(boxes.filter_map(read)).collect();
        }
    }
    Vec::new()
}

/// `read` with its outline cut to the rows that hold bars, or the reads of the symbols that
/// lie above each other in it.
fn by_rows(im: Gray<'_>, read: Read, selected: u64, sampler: &mut Sampler) -> Vec<Read> {
    let q = read.polygon;
    let rows = bar_rows(im, q, 1., sampler).into_iter();
    let parts: Vec<Quad> = rows.map(|[from, to]| quad(q, 0., 1., from, to)).collect();
    if let [polygon] = parts[..] {
        return vec![Read { polygon, ..read }];
    }
    let copies: Vec<Read> = parts
        .into_iter()
        .filter_map(|part| read_gray_symbol(im, part, selected, Some(0), sampler).ok()?)
        .collect();
    if copies.is_empty() {
        vec![read]
    } else {
        copies
    }
}

/// The reads of the `parts` of box `q` that [`side_by_side`] found. Blur and glare open such
/// gaps in a long symbol too, and one half of it may look like a short symbol.
fn read_parts(
    im: Gray<'_>,
    q: Quad,
    parts: &[Part],
    selected: u64,
    sampler: &mut Sampler,
) -> Vec<Read> {
    /// Least share of the parts that a symbol across them covers.
    const ACROSS: f64 = 0.8;
    let reads: Vec<Read> = parts
        .iter()
        .filter_map(|part| {
            let [from, to] = part.ends;
            let q = quad(q, from, to, 0., 1.);
            read_gray_symbol(im, q, selected, Some(part.bars), sampler).ok()?
        })
        .collect();
    let bars = parts.iter().map(|part| part.bars).sum();
    if reads.len() == parts.len() || bars > Symbol::Ean13.bars() + SPARE_BARS {
        return reads;
    }
    let [from, to] = [parts[0].ends[0], parts[parts.len() - 1].ends[1]];
    let across = ACROSS * length(quad(q, from, to, 0., 1.));
    match read_gray_symbol(im, q, EAN13 | UPCA, Some(bars), sampler) {
        Ok(Some(whole)) if length(whole.polygon) > across => {
            let wanted = selected & (EAN13 | UPCA) != 0;
            wanted.then_some(whole).into_iter().collect()
        }
        _ => reads,
    }
}

/// Most contrast of a blank row between symbols, as a share of the usual one.
const BLANK: f32 = 0.35;

/// The shares of the height of box `q` that rows with bars take, divided at blank rows; one row
/// in `step` pixels is looked at.
fn bar_rows(im: Gray<'_>, q: Quad, step: f64, sampler: &mut Sampler) -> Vec<[f64; 2]> {
    /// The part of the rows looked at: a slightly tilted box crosses a gap within it.
    const PART: [f64; 2] = [0.3, 0.7];
    /// Fewest rows of a gap and of a symbol.
    const GAP: usize = 2;
    const SYMBOL: usize = 8;
    let height = distance(q[0], q[3]);
    let rows = f64_usize(height / step).min(1000);
    let contrasts: Vec<f32> = (0..rows)
        .map(|row| {
            let v = (usize_f64(row) + 0.5) / usize_f64(rows);
            let [from, to] = PART.map(|u| point(q, u, v));
            sampler.sample_limited(im, from, to, 1., 256);
            let [low, high] = extremes(sampler.values());
            high - low
        })
        .collect();
    let mut sorted = contrasts.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let Some(usual) = sorted.get(rows * 4 / 5) else {
        return Vec::new();
    };
    let mut parts: Vec<[usize; 2]> = Vec::new();
    for (row, _) in contrasts
        .iter()
        .enumerate()
        .filter(|(_, c)| **c > BLANK * usual)
    {
        match parts.last_mut() {
            Some(part) if row - part[1] < GAP => part[1] = row + 1,
            _ => parts.push([row, row + 1]),
        }
    }
    parts.retain(|part| part[1] - part[0] >= SYMBOL);
    let share = |row: usize| usize_f64(row) / usize_f64(rows);
    parts.into_iter().map(|part| part.map(share)).collect()
}

/// Put the labels of a stack in place of each of the `boxes` that lies across them: with bars
/// too thin for the raster of the vote, low labels one above the other look like the bars of a
/// single symbol. The first labels of all stacks come before the second ones, and so on.
/// Returns the boxes that stay whole.
pub(crate) fn split_stacks(
    im: Gray<'_>,
    boxes: &mut Vec<Proposal>,
    sampler: &mut Sampler,
) -> Vec<Proposal> {
    let mut ranked: Vec<(usize, Proposal)> = Vec::new();
    let mut whole = Vec::new();
    for p in &*boxes {
        if let Some(labels) = stacked(im, p.polygon, sampler) {
            let labels = labels.into_iter().map(|polygon| Proposal { polygon, ..*p });
            ranked.extend(labels.enumerate());
        } else {
            ranked.push((0, *p));
            whole.push(*p);
        }
    }
    ranked.sort_by_key(|&(rank, _)| rank);
    *boxes = ranked.into_iter().map(|(_, label)| label).collect();
    whole
}

/// The labels one above the other that box `q` lies across, or `None` if it does not.
fn stacked(im: Gray<'_>, mut q: Quad, sampler: &mut Sampler) -> Option<Vec<Quad>> {
    /// Lines along the labels looked at first: the fewest that cross bars and blank rows, and
    /// the fewest dark lines on bars.
    const LINES: usize = 12;
    const CROSSING: usize = 3;
    const BLANKS: usize = 1;
    const DARK: usize = 12;
    /// Pixels between the rows that tell the labels apart.
    const STEP: f64 = 3.;
    /// Fewest labels of about the same height, also as a share of all, and by which share of
    /// their height they may differ.
    const LABELS: usize = 3;
    const MOST: f64 = 0.6;
    const UNLIKE: f64 = 0.2;
    // Across the bars that the vote saw.
    q.rotate_left(1);
    let lines: Vec<_> = (0..LINES)
        .map(|line| {
            let v = (usize_f64(line) + 0.5) / usize_f64(LINES);
            sampler.sample_limited(im, point(q, 0., v), point(q, 1., v), 2., 256);
            let row = sampler.values();
            let [low, high] = extremes(row);
            (high - low, dark_lines(row, SWING * (high - low)).len())
        })
        .collect();
    let most = lines.iter().map(|line| line.0).fold(0., f32::max);
    let (blank, printed): (Vec<_>, Vec<_>) =
        lines.into_iter().partition(|line| line.0 < BLANK * most);
    let crossing = printed.iter().filter(|line| line.1 >= DARK).count();
    if blank.len() < BLANKS || crossing < CROSSING {
        return None;
    }
    let labels = bar_rows(im, q, STEP, sampler);
    let mut heights: Vec<_> = labels.iter().map(|[from, to]| to - from).collect();
    heights.sort_unstable_by(f64::total_cmp);
    let usual = heights.get(heights.len() / 2)?;
    let alike = heights.iter().filter(|h| (*h / usual - 1.).abs() < UNLIKE);
    let alike = alike.count();
    let is_stack = alike >= LABELS && usize_f64(alike) >= MOST * usize_f64(labels.len());
    is_stack.then(|| {
        let label = |[from, to]: [f64; 2]| quad(q, 0., 1., from, to);
        labels.into_iter().map(label).collect()
    })
}

/// Length of box `q` along its scan axis.
fn length(q: Quad) -> f64 {
    distance(q[0], q[1])
}

/// Box `q` with its ends turned along the bars: a slant of a degree between them already
/// blurs the average of its rows. Windows of a row from its upper part are found again in the
/// row as far below the middle, each shifted a little more or less than the one before it, as
/// perspective has it. `None` if the rows differ, as beside or across a symbol.
fn along_bars(im: Gray<'_>, q: Quad, sampler: &mut Sampler) -> Option<Quad> {
    /// How far the rows compared lie from the middle at most, in heights of the box, and in
    /// lengths, for a slant of some ten degrees in a tall one; each is averaged with one a
    /// little above and one below.
    const APART: [f64; 2] = [0.25, 0.17];
    /// Samples of a row, and the most that a window shifts between them.
    const COUNT: usize = 512;
    const REACH: usize = 30;
    const WINDOWS: usize = 4;
    /// Least mean correlation of the windows.
    const ALIKE: f32 = 0.6;
    const WIDTH: usize = (COUNT - 2 * REACH) / WINDOWS;
    let apart = APART[0].min(APART[1] * length(q) / distance(q[0], q[3]).max(1.));
    let [upper, lower] = [0.5 - apart, 0.5 + apart].map(|v| {
        let rows = [v - 0.05, v, v + 0.05];
        sum_rows(im, q, [0., 1.], rows, COUNT, sampler)
    });
    let alike: [Vec<f32>; WINDOWS] = std::array::from_fn(|window| {
        let from = REACH + window * WIDTH;
        let shifted = lower[from - REACH..from + REACH + WIDTH].windows(WIDTH);
        shifted
            .map(|lower| agreement(&upper[from..from + WIDTH], lower))
            .collect()
    });
    // The shifts of the first and the last window, and between them those of the others.
    let shifts = 0..=2 * REACH;
    let best = shifts
        .clone()
        .flat_map(|first| shifts.clone().map(move |last| [first, last]))
        .map(|ends| {
            let sum: f32 = alike
                .iter()
                .enumerate()
                .map(|(i, alike)| {
                    let last = WINDOWS - 1;
                    alike[(ends[0] * (last - i) + ends[1] * i + last / 2) / last]
                })
                .sum();
            (sum, ends)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let (_, ends) = best.filter(|(sum, _)| *sum >= ALIKE * usize_f32(WINDOWS))?;
    // Half of the shift over the whole height, in shares of the length, carried on from the
    // middles of the outer windows to the ends of the box.
    let half = APART[0] / apart / usize_f64(COUNT);
    let [first, last] = ends.map(|at| (usize_f64(at) - usize_f64(REACH)) * half);
    let middle = usize_f64(REACH + WIDTH / 2) / usize_f64(COUNT);
    let beyond = middle * (last - first) / (1. - 2. * middle);
    let [left, right] = [first - beyond, last + beyond];
    Some([
        point(q, -left, 0.),
        point(q, 1. - right, 0.),
        point(q, 1. + right, 1.),
        point(q, left, 1.),
    ])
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

/// What the averaged row of a box shows of its bars.
struct Shown {
    /// The dark lines, and the usual distance between two of them in shares of the row.
    lines: usize,
    distance: f32,
    /// The lines that are dark.
    dark: usize,
    /// The steepest edge, in shares of the contrast for each length of the row.
    steepest: f32,
    /// Mean correlation of the rows with their average, low in texture.
    alike: f32,
}
impl Shown {
    /// The `average` of `rows`, all cut to the box.
    fn on(average: &[f32], rows: impl ExactSizeIterator<Item = Vec<f32>>) -> Self {
        /// Shares of the contrast that every line and a dark one has.
        const FAINT: f32 = 0.05;
        const DARK: f32 = 0.3;
        let [low, high] = extremes(average);
        let lines = dark_lines(average, FAINT * (high - low));
        let mut apart: Vec<_> = lines.windows(2).map(|pair| pair[1] - pair[0]).collect();
        apart.sort_unstable();
        let usual = apart.get(apart.len() / 2).copied().unwrap_or(average.len());
        let count = usize_f32(rows.len());
        let edges = average.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        Self {
            lines: lines.len(),
            distance: usize_f32(usual) / usize_f32(average.len()),
            dark: dark_lines(average, DARK * (high - low)).len(),
            steepest: edges.fold(0., f32::max) / (high - low) * usize_f32(average.len()),
            alike: rows.map(|row| agreement(&row, average)).sum::<f32>() / count,
        }
    }
    /// Whether the row can be that of `symbol`, some of whose bars blur may hide.
    fn can_be(&self, symbol: Symbol) -> bool {
        /// Usual modules between two lines of a symbol that shows all its bars: at most 4.
        const APART: f32 = 4.4;
        /// Lengths of the steepest edge between two lines from which on no blur hides a bar
        /// there.
        const SHARP: f32 = 4.;
        /// Correlation of the rows from which on these are bars, some of them too faint to
        /// count as lines.
        const EQUAL: f32 = 0.98;
        /// Correlation of the rows and share of the bars that only texture stays below.
        const ALIKE: f32 = 0.85;
        const BARS: f32 = 0.75;
        let sparse = self.distance * usize_f32(symbol.modules()) > APART;
        // Beside faint lines only, the steepest edge is none of a bar.
        let sharp = 4 * self.dark >= self.lines && self.distance * self.steepest > SHARP;
        let few = usize_f32(self.lines) < BARS * usize_f32(symbol.bars());
        !(sparse && sharp && self.alike < EQUAL || few && self.alike < ALIKE)
    }
}

/// Dark lines between two gaps: the shares of the row that they take, and how many are seen
/// apart, which are at most the bars of the symbol.
struct Part {
    ends: [f64; 2],
    bars: usize,
}
/// Dark lines that a part may have beyond the bars of its symbol.
const SPARE_BARS: usize = 2;

/// Share of the contrast that a bar needs, less than all of it under glare.
const SWING: f32 = 0.15;
/// Fewest bars of a retail symbol, with some blurred together: UPC-E has 17.
const BARS: usize = 10;
/// The same between two gaps or beside a symbol as wide: at a pixel per module, the bars of a
/// character look like one.
const FEW_BARS: usize = 8;
/// Least distance of the bars beside a gap, in average distances: these are 3.5 modules, at
/// most 6 in a symbol, and two quiet zones have 14.
const GAP: f64 = 3.;
/// The same for a quiet zone of 7 modules, little wider than the widest space in a symbol.
const CLOSE_GAP: f64 = 2.2;

/// The average distance of `bars`, without the gaps beside symbols.
fn usual_distance(bars: &[usize]) -> Option<f64> {
    let mut gaps: Vec<usize> = bars.windows(2).map(|b| b[1] - b[0]).collect();
    gaps.sort_unstable();
    let most = 2 * gaps.get(gaps.len() / 2)?;
    let usual = &gaps[..gaps.partition_point(|&d| d <= most)];
    Some(usize_f64(usual.iter().sum()) / usize_f64(usual.len()))
}

/// The parts of `row` that symbols side by side take: evenly spaced dark lines between gaps
/// wider than any in a symbol, or than most if that makes more parts, all equally wide. `None`
/// for fewer than two.
fn side_by_side(row: &[f32]) -> Option<Vec<Part>> {
    /// The least gap between equally wide parts, where the average may include blurred bars
    /// that are not seen apart, and the least width of such a part as a share of the widest.
    const EVEN_GAP: f64 = 2.;
    const EVEN: f64 = 0.8;
    let [low, high] = extremes(row);
    let bars = dark_lines(row, SWING * (high - low));
    let distance = usual_distance(&bars)?;
    let split = |gap: f64| -> Vec<Part> {
        bars.chunk_by(|a, b| usize_f64(b - a) < gap)
            .filter(|symbol| symbol.len() >= BARS)
            .map(|symbol| {
                let ends = [symbol[0], symbol[symbol.len() - 1]].map(usize_f64);
                Part {
                    ends: [ends[0] - distance / 6., ends[1] + distance / 6.]
                        .map(|x| x / usize_f64(row.len())),
                    bars: symbol.len(),
                }
            })
            .collect()
    };
    let even = |parts: &Vec<Part>| {
        let widths = parts.iter().map(|part| part.ends[1] - part.ends[0]);
        let widest = widths.clone().fold(0., f64::max);
        widths.into_iter().all(|width| width >= EVEN * widest)
    };
    let parts = split(GAP * distance);
    let mut gaps: Vec<usize> = bars.windows(2).map(|b| b[1] - b[0]).collect();
    gaps.sort_unstable();
    gaps.dedup();
    let wide = gaps.partition_point(|&gap| usize_f64(gap) < EVEN_GAP * distance);
    let more = gaps[wide..].iter().map(|&gap| split(usize_f64(gap)));
    let parts = more
        .filter(even)
        .max_by_key(Vec::len)
        .filter(|more| more.len() > parts.len())
        .unwrap_or(parts);
    (parts.len() > 1).then_some(parts)
}

/// The groups of bars between gaps that rows from share `ends[0]` to `ends[1]` of the length of
/// box `q` cross, judged by the contrast and the distance of the bars between the shares `own`.
fn groups(
    im: Gray<'_>,
    q: Quad,
    ends: [f64; 2],
    own: [f64; 2],
    gap: f64,
    sampler: &mut Sampler,
) -> Vec<Part> {
    const ROWS: [f64; 5] = [0.3, 0.4, 0.5, 0.6, 0.7];
    let total = ends[1] - ends[0];
    let count = samples(q, total);
    let last = usize_f64(count - 1);
    let row = sum_rows(im, q, ends, ROWS, count, sampler);
    let [from, to] = own.map(|u| f64_usize((u - ends[0]) / total * last));
    let [low, high] = extremes(&row[from..=to]);
    let bars = dark_lines(&row, SWING * (high - low));
    let within = bars.partition_point(|&bar| bar < from)..bars.partition_point(|&bar| bar <= to);
    let Some(distance) = usual_distance(&bars[within]) else {
        return Vec::new();
    };
    let share = |at: f64| at / last * total + ends[0];
    bars.chunk_by(|a, b| usize_f64(b - a) < gap * distance)
        .map(|group| {
            let [first, last] = [group[0], group[group.len() - 1]].map(usize_f64);
            Part {
                ends: [first - distance / 6., last + distance / 6.].map(share),
                bars: group.len(),
            }
        })
        .collect()
}

/// Box `q` with its ends moved to the gaps to either side of its middle, and the number of bars
/// between these: a symbol about a pixel per module, or close to others, is often located only
/// in part, and one with an add-on, another symbol or the edge of its label beside it together
/// with that. Behind it are the other groups of bars in the box. Empty if the middle has too few
/// bars or the ends barely move.
fn fitted(im: Gray<'_>, q: Quad, gap: f64, sampler: &mut Sampler) -> Vec<(Quad, usize)> {
    /// Box lengths looked at beyond either end.
    const REACH: f64 = 1.5;
    /// Least shift of an end, in lengths of the box, and that of one that only moves inwards to
    /// the same bars.
    const SHIFT: f64 = 0.05;
    const MARGIN: f64 = 0.1;
    let mut groups = groups(im, q, [-REACH, 1. + REACH], [0., 1.], gap, sampler);
    groups.retain(|group| group.ends[1] > 0. && group.ends[0] < 1.);
    let inwards = if groups.len() == 1 { MARGIN } else { SHIFT };
    let stays = |shift: f64| (-SHIFT..inwards).contains(&shift);
    let Some(middle) = groups.iter().position(|group| {
        let [from, to] = group.ends;
        from < 0.5 && to >= 0.5 && group.bars >= FEW_BARS && !(stays(from) && stays(1. - to))
    }) else {
        return Vec::new();
    };
    groups.swap(0, middle);
    groups.retain(|group| group.bars >= FEW_BARS);
    let fitted = |group: &Part| (quad(q, group.ends[0], group.ends[1], 0., 1.), group.bars);
    groups.iter().map(fitted).collect()
}

/// The retail symbols of the selected formats next to the one in box `q`, before its start or
/// `after` its end, if their place is `free`.
pub(crate) fn read_beside(
    im: Gray<'_>,
    q: Quad,
    after: bool,
    free: impl FnOnce(&Quad) -> bool,
    selected: u64,
    sampler: &mut Sampler,
) -> Vec<Read> {
    /// Box lengths looked at, and how far a box may reach over its symbol's end.
    const REACH: f64 = 2.;
    const OVER: f64 = 0.05;
    /// Widths of a symbol with few bars, in those of its neighbor: others are a part of one.
    const ALIKE: Range<f64> = 0.8..1.25;
    let symbol = |group: &Part| {
        let alike = ALIKE.contains(&(group.ends[1] - group.ends[0]));
        group.bars >= if alike { FEW_BARS } else { BARS }
    };
    let next = if after {
        groups(im, q, [0.5, 1. + REACH], [0.5, 1.], GAP, sampler)
            .into_iter()
            .find(|group| symbol(group) && group.ends[0] > 1. - OVER)
    } else {
        groups(im, q, [-REACH, 0.5], [0., 0.5], GAP, sampler)
            .into_iter()
            .rfind(|group| symbol(group) && group.ends[1] < OVER)
    };
    let Some(Part { ends, bars }) = next else {
        return Vec::new();
    };
    let q = quad(q, ends[0], ends[1], 0., 1.);
    if !free(&q) {
        return Vec::new();
    }
    let Some(q) = along_bars(im, q, sampler) else {
        return Vec::new();
    };
    match read_gray_symbol(im, q, selected, Some(bars), sampler) {
        Ok(Some(read)) => by_rows(im, read, selected, sampler),
        _ => Vec::new(),
    }
}

/// The add-on beside the symbol of `format` with outline `q` that reads `text`.
pub(crate) fn read_add_on(
    im: Gray<'_>,
    q: Quad,
    format: Format,
    text: &str,
    sampler: &mut Sampler,
) -> Option<String> {
    /// Lines whose mean is the row, between these shares of the symbol's height: the bars of an
    /// add-on often begin lower, below its digits.
    const LINES: usize = 13;
    const FROM: f64 = 0.4;
    const TO: f64 = 0.7;
    gray_ean::addon::read(format, text, |pad| {
        let share = 1. + 2. * pad;
        let count = samples(q, share);
        // Those that lie in the image on the first and the last line.
        let [first, last] = [FROM, TO].map(|v| {
            let [start, end] = [0., 1.].map(|u| point(q, u, v));
            samples_in_image(im, [start, end, end, start], pad, count)
        });
        let (first, last) = (first?, last?);
        let seen = first.start.max(last.start)..first.end.min(last.end);
        let line = |i| FROM + (TO - FROM) * usize_f64(i) / usize_f64(LINES - 1);
        let ends = [-pad, 1. + pad];
        let sum = sum_rows(im, q, ends, (0..LINES).map(line), count, sampler);
        let row = sum.get(seen.clone()).filter(|row| row.len() > 1)?;
        let end =
            |u: f64| f64_f32((u + pad) / share * usize_f64(count - 1) - usize_f64(seen.start));
        let mean = row.iter().map(|v| v / usize_f32(LINES)).collect();
        Some((mean, [end(0.), end(1.)]))
    })
}

/// The retail symbol of the selected formats in box `q`, which has at least about as many
/// bars as are given, or the parts that [`side_by_side`] sees if the `bars` are not known.
fn read_gray_symbol(
    im: Gray<'_>,
    q: Quad,
    selected: u64,
    bars: Option<usize>,
    sampler: &mut Sampler,
) -> Result<Option<Read>, Vec<Part>> {
    read_with(gray_ean::read, im, q, selected, bars, sampler)
}

/// [`read_gray_symbol`] with the given `reader` of the averaged row.
fn read_with(
    reader: fn(Symbol, &[f32], [f32; 2]) -> Option<gray_ean::Found>,
    im: Gray<'_>,
    q: Quad,
    selected: u64,
    bars: Option<usize>,
    sampler: &mut Sampler,
) -> Result<Option<Read>, Vec<Part>> {
    const ROWS: usize = 13;
    const PAD: f64 = 0.25;
    /// Samples of a row; more are averaged.
    const SAMPLES: usize = 800;
    /// The whole symbol fits rows averaged over most of its height, which counts as the
    /// three rows that a primary read needs.
    const SUPPORT: u64 = 3;
    /// Least width of a module of a short symbol in pixels: texture imitates smaller ones.
    const PITCH: f64 = 0.6;
    /// How much the upper and the lower rows of a doubtful read differ at least.
    const NOISE: f32 = 0.004;
    let rows = (0..ROWS).map(|row| 0.2 + 0.6 * usize_f64(row) / usize_f64(ROWS - 1));
    let count = samples(q, 1. + 2. * PAD);
    let group = count.div_ceil(SAMPLES);
    let grouped = |row: &[f32], scale: f32| -> Vec<f32> {
        row.chunks_exact(group)
            .map(|samples| samples.iter().sum::<f32>() * scale / usize_f32(group))
            .collect()
    };
    let mut sum = vec![0.; count];
    let mut apart = Vec::with_capacity(ROWS * count);
    sample_rows(im, q, [-PAD, 1. + PAD], rows, count, sampler, |row| {
        add(&mut sum, row);
        apart.extend_from_slice(row);
    });
    if bars.is_none() {
        let last = usize_f64(sum.len() - 1);
        let at = |u: f64| f64_usize((u + PAD) / (1. + 2. * PAD) * last);
        if let Some(parts) = side_by_side(&sum[at(0.)..at(1.)]) {
            return Err(parts);
        }
    }
    let row = grouped(&sum, 1. / usize_f32(ROWS));
    // Samples of the averaged row at a share of the box length, and back.
    let (last, group) = (usize_f64(sum.len() - 1), usize_f64(group));
    let at = |u: f64| f64_f32(((u + PAD) / (1. + 2. * PAD) * last + 0.5) / group - 0.5);
    let share = |x: f32| ((f64::from(x) + 0.5) * group - 0.5) / last * (1. + 2. * PAD) - PAD;
    let inner = [at(0.), at(1.)];
    let within = f32_usize(inner[0].max(0.))..f32_usize(inner[1]);
    let rows = || apart.chunks(count).map(|row| grouped(row, 1.));
    let shown = Shown::on(
        &row[within.clone()],
        rows().map(|row| row[within.clone()].to_vec()),
    );
    // Noise that has chosen a digit is not the same in the upper and in the lower rows; bars
    // that are not drawn right are, so that rows without noise confirm nothing.
    let confirmed = |text: &str| {
        let half = |rows: Range<usize>| {
            let mut sum = vec![0.; count];
            let scale = 1. / usize_f32(rows.len());
            for row in apart[rows.start * count..rows.end * count].chunks(count) {
                add(&mut sum, row);
            }
            grouped(&sum, scale)
        };
        let halves = [half(0..ROWS / 2), half(ROWS.div_ceil(2)..ROWS)];
        let [upper, lower] = halves.each_ref().map(|row| &row[within.clone()]);
        agreement(upper, lower) <= 1. - NOISE
            && halves.iter().all(|row| {
                either_polarity(row, inner, |row| gray_ean::read(Symbol::Ean13, row, inner))
                    .is_some_and(|found| found.text == text)
            })
    };
    let read = |row: &[f32], selected: u64| {
        [
            (EAN13 | UPCA, Symbol::Ean13, Format::Ean13),
            (EAN8, Symbol::Ean8, Format::Ean8),
            (UPCE, Symbol::Upce, Format::Upce),
        ]
        .into_iter()
        .filter(|&(formats, symbol, _)| {
            // A part of a long symbol can read as a short one: always look for the long one.
            (symbol == Symbol::Ean13 || selected & formats != 0)
                && bars.is_none_or(|bars| bars <= symbol.bars() + SPARE_BARS)
                && shown.can_be(symbol)
        })
        .find_map(|(_, symbol, format)| {
            let found = either_polarity(row, inner, |row| reader(symbol, row, inner))
                .filter(|found| found.clear || confirmed(&found.text))?;
            let ends = found.ends.map(share);
            let pitch = (ends[1] - ends[0]).abs() * length(q) / usize_f64(symbol.modules());
            if symbol != Symbol::Ean13 && pitch < PITCH {
                return None;
            }
            let polygon = quad(q, ends[0], ends[1], 0., 1.);
            Some(Read::new(format, found.text, polygon, SUPPORT))
        })
    };
    // Bars under glare can look like those of another number. Texture that is dark only in some
    // rows imitates the short symbols.
    let long = Some(selected & (EAN13 | UPCA)).filter(|long| *long != 0);
    let found = long.and_then(|long| {
        read(
            &without_glare(rows(), &row, within.clone(), &(12..=33))?,
            long,
        )
    });
    Ok(found.or_else(|| read(&row, selected)))
}

/// The symbologies of the formats in `mask` that [`recover_gray_linear`] reads.
pub(crate) fn gray_symbologies(mask: u64) -> Vec<gray_linear::Symbology> {
    use gray_linear::Symbology;
    [
        (CODE128, Symbology::Code128),
        (CODE93, Symbology::Code93),
        (TELEPEN, Symbology::Telepen),
        (CODE39, Symbology::Code39),
        (ITF, Symbology::Itf),
        (CODABAR, Symbology::Codabar),
        (MSI_PLESSEY, Symbology::Msi),
        (INDUSTRIAL25, Symbology::Industrial25),
        (IATA25, Symbology::Iata25),
        (MATRIX25, Symbology::Matrix25),
        (DATALOGIC25, Symbology::Datalogic25),
        (CODE11, Symbology::Code11),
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
/// and what a read leaves of its box, until [`PATIENCE`] boxes in a row read nothing. Places
/// that were often `missed` are left out.
pub(crate) fn recover_gray_linear<'a>(
    image: Gray<'_>,
    proposals: impl IntoIterator<Item = &'a crate::scanner::Proposal>,
    symbologies: &[gray_linear::Symbology],
    known: &[Read],
    missed: &mut Vec<Quad>,
    sampler: &mut Sampler,
) -> Vec<Read> {
    let mut reads: Vec<Read> = Vec::new();
    if RETAIL_ONLY {
        return reads;
    }
    let taken = |reads: &[Read], q: &Quad, share: f64| {
        let mut all = known.iter().chain(reads);
        all.any(|read| overlap_quads(q, &read.polygon).1 > share)
    };
    let mut patience = PATIENCE;
    for proposal in proposals {
        let q = proposal.polygon;
        if taken(&reads, &q, 0.5) || often(missed, &q) {
            continue;
        }
        // The shares of the box still to read: beside a symbol there may be more.
        let mut open = vec![[0., 1.]];
        let before = reads.len();
        while let Some([from, to]) = open.pop() {
            let part = quad(q, from, to, 0., 1.);
            if let Some((read, ends)) = read_gray_box(image, part, symbologies, sampler) {
                let [left, right] = ends.map(|end| from + (to - from) * end.clamp(0., 1.));
                let width = right - left;
                if width > LEAST_READ {
                    let rest = [[from, left], [right, to]].into_iter();
                    open.extend(rest.filter(|r| r[1] - r[0] >= width.min(LEAST_REST)));
                }
                reads.push(read);
            } else if reads.len() == before {
                missed.push(q);
                let left = |q: &Quad| taken(&reads, q, 0.05) || often(missed, q);
                let read = read_lengthened(image, q, symbologies, left, sampler);
                reads.extend(read);
            }
        }
        patience = if reads.len() > before {
            PATIENCE
        } else {
            patience - 1
        };
        if patience == 0 {
            break;
        }
    }
    reads
}

/// Whether at least two of the `missed` boxes and `q` cover half of each other.
fn often(missed: &[Quad], q: &Quad) -> bool {
    let same = |old: &&Quad| overlap_quads(q, old).1 > 0.5 && overlap_quads(old, q).1 > 0.5;
    missed.iter().filter(same).count() >= 2
}

/// Share of a box that is searched for another symbol even beside a wider one.
const LEAST_REST: f64 = 0.2;
/// Least share of a box that a read takes for its rest to be searched, which limits the reads.
const LEAST_READ: f64 = 0.05;

/// The gray read of `symbologies` in box `q` made longer by [`lengthened`], unless a longer
/// one is `left` out.
fn read_lengthened(
    im: Gray<'_>,
    mut q: Quad,
    symbologies: &[gray_linear::Symbology],
    left: impl Fn(&Quad) -> bool,
    sampler: &mut Sampler,
) -> Option<Read> {
    for _ in 0..LENGTHENINGS {
        let (longer, open) = lengthened(im, q, sampler)?;
        if left(&longer) {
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
    im: Gray<'_>,
    q: Quad,
    symbologies: &[gray_linear::Symbology],
    sampler: &mut Sampler,
) -> Option<(Read, [f64; 2])> {
    const ROWS: usize = 9;
    const PAD: f64 = 0.15;
    /// Least dark lines of the darkest rows, more than most textures have.
    const LEAST_LINES: usize = 18;
    let q = along_bars(im, q, sampler)?;
    let count = samples(q, 1. + 2. * PAD);
    let rows: Vec<Vec<f32>> = (0..ROWS)
        .map(|row| {
            let v = 0.25 + 0.5 * usize_f64(row) / usize_f64(ROWS - 1);
            sum_rows(im, q, [-PAD, 1. + PAD], [v], count, sampler)
        })
        .collect();
    let last = usize_f64(count - 1);
    let middle = lerp(q[0], q[3], 0.5);
    let end = lerp(q[1], q[2], 0.5);
    let length = (end[0] - middle[0]).hypot(end[1] - middle[1]) * (1. + 2. * PAD);
    let at = |u: f64| f64_f32((u + PAD) / (1. + 2. * PAD) * last);
    let inner = [at(0.), at(1.)];
    let to = f32_usize(inner[1]).min(count);
    let from = f32_usize(inner[0].max(0.)).min(to);
    let px_per_sample = f64_f32(length / last);
    let read_row = |row: &[f32], symbologies: &[gray_linear::Symbology]| {
        either_polarity(row, inner, |row| {
            let widths = module_widths(&row[from..to]);
            let symbologies = symbologies.iter().copied();
            gray_linear::read(symbologies, row, inner, px_per_sample, widths)
        })
    };
    let read = |rows: &[Vec<f32>], mean: &[f32], symbologies: &[gray_linear::Symbology]| {
        // Bars run across the box: its upper and lower rows agree, as they do not in other
        // textures.
        let [upper, lower] = [&rows[..ROWS / 2], &rows[ROWS / 2 + 1..]].map(self::mean);
        let (upper, lower) = (&upper[from..to], &lower[from..to]);
        let fine = || is_fine(&mean[from..to], length / last) && agree_throughout(upper, lower);
        let agreement = agreement(upper, lower);
        if agreement >= CLEAR_AGREEMENT {
            // Sharpening noise would hide more than it shows.
            read_row(&sharpened(mean), symbologies)
        } else if agreement >= MIN_AGREEMENT || agreement >= MIN_FINE_AGREEMENT && fine() {
            read_row(mean, symbologies)
        } else {
            None
        }
    };
    let checked = symbologies.iter().copied().filter(|s| s.has_check());
    let checked: Vec<_> = checked.collect();
    let all = mean(&rows);
    let plain = || read(&rows, &all, symbologies);
    let glare = || {
        // Glare may lie on some of the rows only. What the others show needs a check.
        let rows = (!checked.is_empty()).then(|| rows.iter())?;
        let bars = LEAST_LINES..=usize::MAX;
        read_row(&without_glare(rows, &all, from..to, &bars)?, &checked)
    };
    let even = || {
        // Where no light paper shows beside the bars, more of them may follow: that takes a check.
        let seen = samples_in_image(im, q, PAD, count)?;
        let (rows, whole) = in_even_light(&rows, &all, [from, to], &seen)?;
        let symbologies = if whole { symbologies } else { &checked };
        (!symbologies.is_empty()).then(|| read(&rows, &mean(&rows), symbologies))?
    };
    let attempts: [&dyn Fn() -> Option<gray_linear::Found>; 3] = [&plain, &glare, &even];
    let found = gray_linear::surest(attempts.iter().filter_map(|attempt| attempt()))?;
    let u = |x: f32| f64::from(x) / last * (1. + 2. * PAD) - PAD;
    let (mut left, mut right) = (u(found.ends[0]), u(found.ends[1]));
    let mut read = found.read;
    if read.format == Format::Pharmacode {
        // Its value depends on the reading direction, which the image defines.
        let sign = if left < right { 1. } else { -1. };
        if !pharmacode_direction(sign * (end[0] - middle[0]), sign * (end[1] - middle[1])) {
            let mut bars = pharmacode::bars(read.text.parse().ok()?);
            bars.reverse();
            read.text = pharmacode::value(&bars)?.to_string();
            (left, right) = (right, left);
        }
    }
    let read = Read::from_linear(read, quad(q, left, right, 0., 1.), 1);
    Some((read, [left.min(right), left.max(right)]))
}

/// The least and the greatest number of samples that a module of a symbol with the dark lines of
/// `row` can be wide.
fn module_widths(row: &[f32]) -> [f32; 2] {
    /// The modules from one line to the next: as many where blur hides most of the bars, and as
    /// few where all are narrow or nearly so.
    const APART: [f32; 2] = [16., 2.];
    let [low, high] = extremes(row);
    let lines = dark_lines(row, SWING * (high - low));
    usual_distance(&lines).map_or([0., f32::INFINITY], |distance| {
        APART.map(|modules| f64_f32(distance) / modules)
    })
}

/// Lengthenings of a box whose edges continue as far as the last one looked.
const LENGTHENINGS: usize = 2;

/// Box `q` lengthened along its scan axis over the edges that continue beyond its ends
/// in its middle row, up to a light or flat gap of ten pixels: a symbol about a pixel
/// per module is often located only in part. Also whether the edges continue to the
/// end of the reach. `None` if it barely grows.
fn lengthened(im: Gray<'_>, q: Quad, sampler: &mut Sampler) -> Option<(Quad, bool)> {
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
/// Correlation of the upper and lower rows of a box that gray reads need.
const MIN_AGREEMENT: f32 = 0.9;
/// The same for bars of one or two pixels, whose edges lie on other pixels in other rows.
const MIN_FINE_AGREEMENT: f32 = 0.7;
/// The same for each quarter of such a box: two different codes, one above the other, agree
/// less at one place than at the others.
const MIN_QUARTER_AGREEMENT: f32 = 0.6;
/// Correlation of them in a picture with little noise.
const CLEAR_AGREEMENT: f32 = 0.99;

/// Whether the levels in `row`, samples this many `pixels` apart, correlate by less than a half
/// from one pixel to the next, as in bars of one or two pixels.
fn is_fine(row: &[f32], pixels: f64) -> bool {
    let mean = row.iter().sum::<f32>() / usize_f32(row.len().max(1));
    let energy: f32 = row.iter().map(|level| (level - mean).powi(2)).sum();
    let apart = f64_usize((1. / pixels).round()).max(1);
    let steps = row.iter().zip(row.iter().skip(apart));
    steps.map(|(a, b)| (b - a).powi(2)).sum::<f32>() > energy
}

/// Whether each quarter of the rows `upper` and `lower`, of the same length, agrees.
fn agree_throughout(upper: &[f32], lower: &[f32]) -> bool {
    let size = upper.len().div_ceil(4).max(1);
    let mut quarters = upper.chunks(size).zip(lower.chunks(size));
    quarters.all(|(upper, lower)| agreement(upper, lower) >= MIN_QUARTER_AGREEMENT)
}

/// Pearson correlation of `upper` and `lower`.
pub(crate) fn agreement(upper: &[f32], lower: &[f32]) -> f32 {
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
    use super::{
        MIN_FINE_AGREEMENT, Shown, Symbol, agree_throughout, agreement, dark_ground, fitted,
        module_widths, sharpened, side_by_side,
    };
    use crate::{Gray, multiformat::numeric::f32_u8};

    #[test]
    fn rows_with_a_different_digit_do_not_agree_throughout() {
        let upper: Vec<f32> = (0_u16..160).map(|i| f32::from(i * i / 5 % 2)).collect();
        let mut lower = upper.clone();
        assert!(agree_throughout(&upper, &lower));
        for level in &mut lower[80..96] {
            *level = 1. - *level;
        }
        assert!(agreement(&upper, &lower) > MIN_FINE_AGREEMENT);
        assert!(!agree_throughout(&upper, &lower));
    }

    /// Symbols of 17 dark lines on light ground, in modules of four samples.
    fn draw(symbols: usize, light: impl Fn(f32) -> f32) -> Vec<f32> {
        lines(&[1, 1, 2, 3, 1, 1, 4, 1, 1, 2, 1].repeat(3), symbols, light)
    }

    /// Lines of the given widths, dark first, between margins of seven modules.
    fn lines(widths: &[usize], symbols: usize, light: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut dark = Vec::new();
        for _ in 0..symbols {
            dark.extend([false; 4 * 7]);
            for (line, width) in widths.iter().enumerate() {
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
    fn the_lines_of_a_row_show_how_wide_a_module_can_be() {
        let narrow = [1, 1].repeat(20);
        let wide = [3, 2, 3, 2, 1, 2].repeat(8);
        let mixed = [1, 1, 1, 1, 1, 3, 1, 1, 3, 1, 4, 1].repeat(5);
        for widths in [narrow, wide, mixed] {
            let row = lines(&widths, 1, |_| 40.);
            // As drawn, and with the narrow spaces blurred away.
            for blur in [1, 9] {
                let row: Vec<f32> = row
                    .windows(blur)
                    .map(|part| part.iter().sum::<f32>() / super::usize_f32(blur))
                    .collect();
                let [least, most] = module_widths(&row);
                assert!(least < 4. && 4. <= most, "{least} {most} {widths:?}");
                assert!(most <= 9. * least);
            }
        }
        // Without lines any width is possible.
        assert_eq!(module_widths(&[200.; 90]), [0., f32::INFINITY]);
    }

    #[test]
    fn a_row_taken_between_pixels_regains_its_contrast() {
        // Bars three pixels wide with two samples a pixel. Taken at every place between two
        // pixels alike, the mean of the rows is blurred by [1, 10, 1] / 12.
        let pixels = [200., 200., 200., 50., 50., 50.].repeat(6);
        let blurred: Vec<f32> = (0..pixels.len())
            .map(|i| {
                let at = |i: usize| pixels[i.min(pixels.len() - 1)];
                (at(i.saturating_sub(1)) + 10. * pixels[i] + at(i + 1)) / 12.
            })
            .flat_map(|pixel: f32| [pixel; 2])
            .collect();
        let off = |row: &[f32]| -> f32 {
            let pixels = pixels.iter().flat_map(|pixel| [pixel; 2]);
            row.iter().zip(pixels).map(|(a, b)| (a - b).abs()).sum()
        };
        assert!(off(&sharpened(&blurred)) < 0.5 * off(&blurred));
        assert_eq!(sharpened(&[80.; 9]), [80.; 9]);
    }

    #[test]
    fn light_bars_on_a_dark_label_lie_on_dark_ground() {
        // Bars of 90 modules, also with a wide one close to either end, between narrow and wide
        // margins, and light ground around the label.
        let mut bars = [1, 2, 1, 1, 2, 3, 2, 1].repeat(7);
        bars.pop();
        let mut wide = bars.clone();
        for (at, width) in [(2, 1), (3, 1), (4, 4), (50, 4), (51, 1), (52, 1)] {
            wide[at] = width;
        }
        for (bars, margin) in [(&bars, 4), (&bars, 12), (&wide, 4), (&wide, 12)] {
            let label = [&[6, margin], &bars[..], &[margin, 6]].concat();
            let row: Vec<f32> = lines(&label, 1, |_| 40.).iter().map(|v| 260. - v).collect();
            let from = super::usize_f32(4 * (13 + margin));
            let length = super::usize_f32(4 * bars.iter().sum::<usize>());
            assert!(dark_ground(&row, [from, from + length], true), "{margin}");
            // Dark bars on light ground.
            let row = lines(bars, 1, |_| 40.);
            assert!(!dark_ground(&row, [28., 28. + length], true));
        }
    }

    #[test]
    fn a_row_of_symbols_is_divided_at_its_gaps() {
        assert!(side_by_side(&draw(1, |_| 40.)).is_none());
        // The bars of the middle symbol are washed out by glare.
        let glare = |x: f32| 40. + 130. * (1. - (3. * (2. * x - 1.)).abs()).max(0.);
        for shade in [(|_| 40.) as fn(f32) -> f32, glare] {
            let parts = side_by_side(&draw(3, shade)).unwrap();
            assert_eq!(parts.len(), 3);
            for (i, part) in (0_u32..).zip(parts) {
                assert_eq!(part.bars, 17);
                let [from, to] = part.ends;
                let [left, right] = [7., 7. + 54.].map(|m| (f64::from(i) + m / 68.) / 3.);
                assert!((from - left).abs() < 0.01 && (to - right).abs() < 0.01);
            }
        }
    }
    #[test]
    fn symbols_whose_blurred_bars_merge_are_divided_where_the_parts_are_even() {
        // Twelve bars six modules apart, and 16 modules between those of two symbols.
        let mut merged = [2, 4].repeat(12);
        merged.pop();
        let parts = side_by_side(&lines(&merged, 3, |_| 40.)).unwrap();
        assert_eq!(
            parts.iter().map(|part| part.bars).collect::<Vec<_>>(),
            [12; 3]
        );
        // The same gap between uneven parts, as within one symbol.
        merged[21] = 14;
        merged.extend([4, 2].repeat(18));
        assert!(side_by_side(&lines(&merged, 1, |_| 40.)).is_none());
    }
    #[test]
    fn only_blur_explains_missing_bars() {
        let blurred = |row: &[f32], width: usize| -> Vec<f32> {
            let mean = |part: &[f32]| part.iter().sum::<f32>() / super::usize_f32(width);
            row.windows(width).map(mean).collect()
        };
        let can_be = |row: &[f32], other: &[f32]| {
            let average = |(a, b): (&f32, &f32)| (a + b) / 2.;
            let average: Vec<f32> = row.iter().zip(other).map(average).collect();
            let shown = Shown::on(&average, [row.to_vec(), other.to_vec()].into_iter());
            [Symbol::Ean13, Symbol::Ean8, Symbol::Upce].map(|symbol| shown.can_be(symbol))
        };
        // Twelve bars six modules apart: too far for the long symbols, unless blur hides others
        // or the rows are as alike as only those of bars.
        let mut far = [2, 4].repeat(12);
        far.pop();
        let clear = lines(&far, 1, |_| 40.);
        assert_eq!(can_be(&clear, &clear), [true; 3]);
        assert_eq!(can_be(&clear[3..], &clear), [false, false, true]);
        let faint = blurred(&clear, 11);
        assert_eq!(can_be(&faint, &faint), [true; 3]);
        // The sharp edge belongs to the dark area beside bars that glare washed out.
        let washed = [lines(&far, 1, |_| 190.), vec![20.; 40]].concat();
        assert_eq!(can_be(&washed, &washed), [true; 3]);
        // Rows of which each has its bars elsewhere, as in texture.
        assert_eq!(can_be(&faint[8..], &faint), [false; 3]);
    }
    #[test]
    fn a_box_on_part_of_a_symbol_or_on_more_is_fitted_to_the_gaps_beside_it() {
        let row: Vec<u8> = draw(3, |_| 40.).into_iter().map(f32_u8).collect();
        let (width, height) = (row.len(), 40);
        let pixels = row.repeat(height);
        let im = Gray::new(&pixels, width, height);
        let part = |from: f64, to: f64| {
            [[from, 5.], [to, 5.], [to, 35.], [from, 35.]].map(|[module, y]| [4. * module, y])
        };
        let mut sampler = super::Sampler::default();
        // The middle one of three symbols of 54 modules, with 14 between them.
        let whole = part(75., 129.);
        for ends in [(93., 117.), (75., 150.), (60., 129.)] {
            let boxes = fitted(im, part(ends.0, ends.1), super::GAP, &mut sampler);
            assert!(boxes.iter().all(|&(_, bars)| bars == 17));
            for (a, b) in boxes[0].0.iter().zip(whole) {
                assert!(super::distance(*a, b) < 4., "{ends:?}: {boxes:?}");
            }
        }
        // All three, the middle one first.
        let boxes = fitted(im, part(10., 195.), super::GAP, &mut sampler);
        let lefts = boxes.iter().map(|(q, _)| (q[0][0] / 4.).round());
        assert_eq!(lefts.collect::<Vec<_>>(), [75., 7., 143.]);
        // The margin beside a symbol says nothing new.
        for q in [whole, part(72., 132.)] {
            assert_eq!(fitted(im, q, super::GAP, &mut sampler).len(), 0);
        }
    }
}
