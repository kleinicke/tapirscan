//! Project-owned QR finder grouping, projective grid estimation and sampling.
//! Mode-dependent choices arrive as a [`Policy`]: this crate has no mode features.
mod alignment_cached;
mod curved;
mod finder_index;
mod grid;
mod micro;
mod micro_gray;
pub mod rectangular;
use crate::{Detection, qr};
mod partial;
mod ring;
mod single;
#[derive(Clone, Debug)]
struct Finder {
    x: f32,
    y: f32,
    module: f32,
    support: usize,
    quad: Option<[[f32; 2]; 4]>,
}
fn ratio(r: &[usize]) -> Option<f32> {
    let module = crate::numeric::usize_f32(r.iter().sum::<usize>()) / 7.;
    if module < 0.75 {
        return None;
    }
    for (i, &n) in r.iter().enumerate() {
        if (crate::numeric::usize_f32(n) - module * if i == 2 { 3. } else { 1. }).abs()
            > module * if i == 2 { 1.8 } else { 0.85 }
        {
            return None;
        }
    }
    Some(module)
}
/// How far a window that passed [`ratio`] is from 1:1:3:1:1, as the largest run
/// deviation in 1/1024 of its tolerance. Five equal runs score about 900.
fn ratio_error(r: &[usize], module: f32) -> usize {
    let worst = r.iter().enumerate().fold(0f32, |worst, (i, &n)| {
        let (expected, tolerance) = if i == 2 { (3., 1.8) } else { (1., 0.85) };
        worst.max((crate::numeric::usize_f32(n) - module * expected).abs() / (module * tolerance))
    });
    crate::numeric::f32_usize((worst * 1024.).round())
}
/// Row step of the finder scans.
fn row_step(w: usize, h: usize) -> usize {
    crate::finder_budget::row_step(w, h, 600)
}
fn cross(
    image: &[bool],
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    vertical: bool,
    expected: f32,
) -> Option<(f32, f32)> {
    let limit = if vertical { h } else { w };
    let at = if vertical { y } else { x };
    let pixel = |i: usize| {
        crate::count_finder_work(1);
        if vertical {
            image[i * w + x]
        } else {
            image[y * w + i]
        }
    };
    if !pixel(at) {
        return None;
    }
    let max = crate::numeric::f32_usize((expected * 12.).ceil());
    let mut runs = [0usize; 5];
    let mut start = at;
    let mut end = at;
    while start > 0 && pixel(start - 1) && at - start < max {
        start -= 1;
    }
    while end < limit && pixel(end) && end - at < max {
        end += 1;
    }
    runs[2] = end - start;
    let center = crate::numeric::usize_f32(start + end) * 0.5;
    let mut cursor = start;
    while cursor > 0 && !pixel(cursor - 1) && runs[1] < max {
        cursor -= 1;
        runs[1] += 1;
    }
    while cursor > 0 && pixel(cursor - 1) && runs[0] < max {
        cursor -= 1;
        runs[0] += 1;
    }
    cursor = end;
    while cursor < limit && !pixel(cursor) && runs[3] < max {
        cursor += 1;
        runs[3] += 1;
    }
    while cursor < limit && pixel(cursor) && runs[4] < max {
        cursor += 1;
        runs[4] += 1;
    }
    let module = ratio(&runs)?;
    if module / expected < 0.4 || module / expected > 2.5 {
        return None;
    }
    Some((center, module))
}
/// Finder candidates verified per threshold image, by support.
const MAX_FINDERS: usize = 512;
/// Scanned row pixels per finder cross check. Real images need at most one check
/// per 50 pixels; checkerboards and stripes pass the row ratio test at nearly every
/// run.
const PIXELS_PER_CHECK: usize = 16;
#[cfg(not(target_arch = "wasm32"))]
fn finders(image: &[bool], w: usize, h: usize) -> (Vec<Finder>, bool) {
    finders_with_rows(image, w, h, None)
}
fn finders_with_rows(
    image: &[bool],
    w: usize,
    h: usize,
    row_cache: Option<&crate::binarization::RowOffsets>,
) -> (Vec<Finder>, bool) {
    let mut found = finder_index::Index::new(w, h);
    let step = row_step(w, h);
    let mut offsets = Vec::new();
    let mut windows = Vec::new();
    let mut keys = Vec::new();
    let mut starts = Vec::new();
    let mut plans = crate::finder_budget::Rows::default();
    // Cross checks are budgeted per scanned pixel. Half of the budget is available
    // from the start and each row adds its share of the other half; unused checks
    // carry over, so a textured band cannot exhaust the rows below it.
    let rows = h.div_ceil(step);
    let mut available = w * rows;
    let mut cut = false;
    for y in (0..h).step_by(step) {
        available += w;
        let row = &image[y * w..(y + 1) * w];
        if let Some(cache) = row_cache {
            cache.copy_or_extract(y, row, &mut offsets);
        } else {
            crate::transition_offsets_into(row, &mut offsets);
        }
        // A short row skips windows inside periodic textures (equal runs pass the
        // ratio test) and checks the windows closest to 1:1:3:1:1.
        let allowed = available / (2 * PIXELS_PER_CHECK);
        let (first_dark, end) = (usize::from(!row[0]), offsets.len().saturating_sub(5));
        let plan = plans.starts(&mut starts, &offsets, first_dark, end, (0, 4), allowed, y);
        let short = plan.is_some();
        cut |= plan == Some(true);
        windows.clear();
        crate::finder_budget::for_each_start(plan, &starts, first_dark, end, |i| {
            let widths: [usize; 5] =
                std::array::from_fn(|run| offsets[i + run + 1] - offsets[i + run]);
            if let Some(m) = ratio(&widths) {
                windows.push((i, m));
            }
        });
        if windows.len() > allowed {
            cut = true;
            let phase = crate::finder_budget::phase(y);
            crate::finder_budget::thin(&mut windows, allowed, phase, &mut keys, |&(i, m)| {
                let widths: [usize; 5] =
                    std::array::from_fn(|run| offsets[i + run + 1] - offsets[i + run]);
                ratio_error(&widths, m)
            });
        }
        // A short row spends its whole allowance, also what skipped texture windows
        // leave over: banked, it would pay for checking the texture of later rows.
        available -= if short { allowed } else { windows.len() } * 2 * PIXELS_PER_CHECK;
        for &(i, m) in &windows {
            let x = offsets[i + 2] + (offsets[i + 3] - offsets[i + 2]) / 2;
            let Some((cy, my)) = cross(image, w, h, x, y, true, m) else {
                continue;
            };
            let Some((cx, mx)) = cross(
                image,
                w,
                h,
                x,
                crate::numeric::f32_usize(cy.floor().min(crate::numeric::usize_f32(h - 1))),
                false,
                my,
            ) else {
                continue;
            };
            let module = f32::midpoint(mx, my);
            found.insert(cx, cy, module);
        }
    }
    if step > 1 {
        support_small_finders(image, w, h, step, &mut found);
    }
    let mut found = found.into_centers();
    found.retain(|f| f.support >= 2);
    found.sort_by_key(|f| std::cmp::Reverse(f.support));
    // Check directions in support order and stop after one finder more than are
    // kept: periodic textures produce tens of thousands of candidates, and beyond
    // that count only `limited` depends on them.
    let mut verified = 0;
    found.retain(|f| {
        if verified > MAX_FINDERS {
            return false;
        }
        let kept = crate::binarization::has_two_directions(image, w, h, f.x, f.y, f.module * 4.);
        verified += usize::from(kept);
        kept
    });
    let limited = cut || found.len() > MAX_FINDERS;
    found.truncate(MAX_FINDERS);
    for f in &mut found {
        f.quad = central_quad(image, w, h, f);
    }
    found.retain(|f| isolated_finder_valid(image, w, h, f));
    (found, limited)
}
/// Single-row finders checked again on the skipped rows around them: at most four
/// times the finders kept, which bounds the extra cross checks per pass.
const MAX_SUPPORT_RECHECKS: usize = 4 * MAX_FINDERS;
/// Cross-check the rows skipped by the row step around finders seen on one row
/// only. A finder's center band is three modules tall, so with a row step above
/// one module a small finder is crossed by a single scanned row and would fail
/// the two-row support rule; rows next to it supply that support locally. Rotation
/// and blur shorten the rows that pass the cross check, so this already applies
/// below a module of one row step, not only where the band is shorter than two.
/// A real center band passes on most rows through it; bold text that passes on a
/// few rows of a taller band, which the wider limit would admit, is left out.
fn support_small_finders(
    image: &[bool],
    w: usize,
    h: usize,
    step: usize,
    found: &mut finder_index::Index,
) {
    let step_f = crate::numeric::usize_f32(step);
    let single: Vec<(f32, f32, f32)> = found
        .centers()
        .iter()
        .filter(|f| f.support == 1 && f.module < step_f)
        .take(MAX_SUPPORT_RECHECKS)
        .map(|f| (f.x, f.y, f.module))
        .collect();
    let mut hits = Vec::new();
    for (x, y, module) in single {
        let row = crate::numeric::f32_usize(y.max(0.));
        let x = crate::numeric::f32_usize(x.max(0.)).min(w - 1);
        hits.clear();
        // Only rows through the three-module center band (1.5 modules to each side of
        // its center) can pass the cross check.
        let band = crate::numeric::f32_usize((1.5 * module).ceil()).min(step - 1);
        for yy in row.saturating_sub(band)..=(row + band).min(h - 1) {
            if yy.is_multiple_of(step) {
                continue;
            }
            let Some((cx, mx)) = cross(image, w, h, x, yy, false, module) else {
                continue;
            };
            let column =
                crate::numeric::f32_usize(cx.floor().min(crate::numeric::usize_f32(w - 1)));
            let Some((cy, my)) = cross(image, w, h, column, yy, true, mx) else {
                continue;
            };
            hits.push((cx, cy, f32::midpoint(mx, my)));
        }
        // The center band of a real finder crosses several skipped rows; a lone
        // extra hit is as likely a speck of texture that also passes one row.
        let checked = (row.saturating_sub(band)..=(row + band).min(h - 1))
            .filter(|yy| !yy.is_multiple_of(step))
            .count();
        // Below two row steps every rechecked row lies in the band; above, the
        // band is shortened by rotation and blur, and most of its rows must pass.
        let in_band = 3. * module < 2. * step_f;
        if hits.len() >= 2 && (in_band || 2 * hits.len() >= checked) {
            for &(cx, cy, m) in &hits {
                found.insert(cx, cy, m);
            }
        }
    }
}
/// Module size below which a finder's central quad, a few pixels across, places the
/// isolated-pattern samples up to a pixel off; such finders get [`SMALL_FINDER_ERRORS`].
const SMALL_FINDER_MODULE: f32 = 3.5;
/// Isolated-pattern errors allowed for small finders, against 14 of the 49 samples
/// for the others: a finder of 2-pixel modules turned by 45 degrees must still pass.
const SMALL_FINDER_ERRORS: usize = 21;
fn isolated_finder_valid(image: &[bool], w: usize, h: usize, finder: &Finder) -> bool {
    let Some(quad) = finder.quad else {
        return true;
    };
    let allowed = if finder.module < SMALL_FINDER_MODULE {
        SMALL_FINDER_ERRORS
    } else {
        14
    };
    let Some(t) = homography([[-1.5, -1.5], [1.5, -1.5], [1.5, 1.5], [-1.5, 1.5]], quad) else {
        return true;
    };
    // The square pattern is invariant to quarter-turns, so its isolated
    // component supplies orientation without borrowing another finder. The pattern
    // is tried at the measured module and 15 % smaller and larger.
    [0.85, 1., 1.15].into_iter().any(|scale| {
        let mut errors = 0;
        let mut moat_errors = 0;
        let mut center_errors = 0;
        for y in -3i32..=3 {
            for x in -3i32..=3 {
                let [px, py] = map(
                    &t,
                    crate::numeric::f64_f32(f64::from(x)) * scale,
                    crate::numeric::f64_f32(f64::from(y)) * scale,
                );
                let expected = x.abs().max(y.abs()) != 2;
                if px < 0.
                    || py < 0.
                    || px >= crate::numeric::usize_f32(w)
                    || py >= crate::numeric::usize_f32(h)
                    || image[crate::numeric::f32_usize(py) * w + crate::numeric::f32_usize(px)]
                        != expected
                {
                    errors += 1;
                    moat_errors += usize::from(x.abs().max(y.abs()) == 2);
                    center_errors += usize::from(x.abs().max(y.abs()) <= 1);
                }
            }
        }
        // Stylized symbols can replace the outer frame with corner brackets.
        // Their solid center and separating white ring still provide evidence.
        errors <= allowed || (moat_errors <= 3 && center_errors <= 2)
    })
}
fn transpose_if_mirrored(matrix: &[bool], n: usize, mirror: bool) -> std::borrow::Cow<'_, [bool]> {
    if mirror {
        std::borrow::Cow::Owned((0..n * n).map(|i| matrix[(i % n) * n + i / n]).collect())
    } else {
        std::borrow::Cow::Borrowed(matrix)
    }
}

/// Resample module centers in gray and threshold each module against the mean of
/// its 7x7 module neighborhood, which follows shadows across the symbol; then
/// decode. With `erasures`, also retry with the lowest-margin modules as erasures.
fn gray_decode(
    gray: &[u8],
    [width, height]: [usize; 2],
    n: usize,
    transform: &[f32; 8],
    hard: &[bool],
    erasures: bool,
) -> Option<qr::Payload> {
    let mut values = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let point = map(
                transform,
                crate::numeric::usize_f32(x) + 0.5,
                crate::numeric::usize_f32(y) + 0.5,
            );
            let xx = crate::numeric::f32_isize(point[0].floor());
            let yy = crate::numeric::f32_isize(point[1].floor());
            if xx < 0 || yy < 0 || xx >= width.cast_signed() || yy >= height.cast_signed() {
                return None;
            }
            values.push(i32::from(
                gray[yy.cast_unsigned() * width + xx.cast_unsigned()],
            ));
        }
    }
    // Module-space integral image for the neighborhood means.
    let mut sum = vec![0_i32; (n + 1) * (n + 1)];
    for y in 0..n {
        for x in 0..n {
            sum[(y + 1) * (n + 1) + x + 1] =
                values[y * n + x] + sum[y * (n + 1) + x + 1] + sum[(y + 1) * (n + 1) + x]
                    - sum[y * (n + 1) + x];
        }
    }
    let radius = 3;
    let mut bits = vec![false; n * n];
    let mut margins = erasures.then(|| vec![0_i32; n * n]);
    for y in 0..n {
        for x in 0..n {
            let (x0, y0, x1, y1) = (
                x.saturating_sub(radius),
                y.saturating_sub(radius),
                (x + radius + 1).min(n),
                (y + radius + 1).min(n),
            );
            let area = i32::try_from((x1 - x0) * (y1 - y0)).ok()?;
            let total = sum[y1 * (n + 1) + x1] - sum[y0 * (n + 1) + x1] - sum[y1 * (n + 1) + x0]
                + sum[y0 * (n + 1) + x0];
            let value = values[y * n + x] * area;
            bits[y * n + x] = value < total;
            if let Some(margins) = &mut margins {
                margins[y * n + x] = (value - total).abs() / area;
            }
        }
    }
    // Match the polarity of the threshold image the grid was found in.
    if bits.iter().zip(hard).filter(|(a, b)| a == b).count() * 2 < n * n {
        for bit in &mut bits {
            *bit = !*bit;
        }
    }
    // Optionally retry with the weakest twelfth of the modules as erasures.
    let uncertain = margins.map(|margins| {
        let mut order: Vec<usize> = (0..n * n).collect();
        let weakest = n * n / 12;
        order.select_nth_unstable_by_key(weakest, |&i| (margins[i], i));
        let mut uncertain = vec![false; n * n];
        for &i in &order[..weakest] {
            uncertain[i] = true;
        }
        uncertain
    });
    for mirror in [false, true] {
        let matrix = transpose_if_mirrored(&bits, n, mirror);
        if let Some(read) = qr::decode_matrix(&matrix, n) {
            return Some(read);
        }
        if let Some(uncertain) = &uncertain
            && let Some(read) =
                qr::decode_matrix_soft(&matrix, n, &transpose_if_mirrored(uncertain, n, mirror))
        {
            return Some(read);
        }
    }
    None
}
/// Lower is more plausible: distance in modules, right-angle error and module spread.
fn triple_score(finders: &[Finder], triple: [usize; 3]) -> f32 {
    let f = triple.map(|i| &finders[i]);
    let mut d = [
        distance(f[0], f[1]),
        distance(f[0], f[2]),
        distance(f[1], f[2]),
    ];
    d.sort_by(f32::total_cmp);
    let module = f.iter().map(|p| p.module).sum::<f32>() / 3.;
    let spread = f.iter().map(|p| p.module).fold(f32::NEG_INFINITY, f32::max)
        / f.iter().map(|p| p.module).fold(f32::INFINITY, f32::min)
        - 1.;
    let angle_error =
        (d[2].powi(2) - d[0].powi(2) - d[1].powi(2)).abs() / (2. * d[0] * d[1]).max(1.);
    // A view that shears or stretches a symbol (a resampled camera frame, an
    // oblique view) takes its arms off the right angle in pixels but not in the
    // module axes of its finders; unequal arms in modules mark a triple across
    // two symbols.
    let shape = match local_shape_error(f) {
        Some((orthogonal, equal)) => angle_error.min(orthogonal) * 30. + equal * 5.,
        None => angle_error * 30.,
    };
    // Shape dominates: a large symbol's true triple spans 100+ modules and must
    // not rank behind compact accidental triples.
    f32::midpoint(d[0], d[1]) / module * 0.1 + shape + spread * 10.
}
/// How far the two arms of a triple, measured in the module axes of the corner
/// finder's central quad, are from orthogonal and from equal: a symbol is square
/// in modules however a view shears or stretches it.
fn local_shape_error(triple: [&Finder; 3]) -> Option<(f32, f32)> {
    let sides = [
        distance(triple[1], triple[2]),
        distance(triple[0], triple[2]),
        distance(triple[0], triple[1]),
    ];
    let corner = (0..3).max_by(|&i, &j| sides[i].total_cmp(&sides[j]))?;
    let origin = triple[corner];
    let quad = origin.quad?;
    // Per-module axes: the central quad spans three modules on each side.
    let [axis_x, axis_y] = quad_axes(quad).map(|a| a.map(|v| v / 6.));
    let det = axis_x[0] * axis_y[1] - axis_x[1] * axis_y[0];
    if det.is_nan() || det.abs() < 0.25 {
        return None;
    }
    let in_modules = |finder: &Finder| {
        let offset = [finder.x - origin.x, finder.y - origin.y];
        [
            (offset[0] * axis_y[1] - offset[1] * axis_y[0]) / det,
            (axis_x[0] * offset[1] - axis_x[1] * offset[0]) / det,
        ]
    };
    let first = in_modules(triple[(corner + 1) % 3]);
    let second = in_modules(triple[(corner + 2) % 3]);
    let (first_len, second_len) = (first[0].hypot(first[1]), second[0].hypot(second[1]));
    if first_len < 1. || second_len < 1. {
        return None;
    }
    let orthogonal = (first[0] * second[0] + first[1] * second[1]).abs() / (first_len * second_len);
    let equal = (first_len - second_len).abs() / first_len.max(second_len);
    (orthogonal.is_finite() && equal.is_finite()).then_some((orthogonal, equal))
}
/// Triples of the exhaustive fallback that follows the ranked ones. It starts with
/// the triples of the strongest finders; without a bound, a frame of 80 finders
/// tries some 80,000 accidental ones, which use up the attempts of the later
/// thresholds.
const FALLBACK_TRIPLES: usize = 1024;
// Nearby triples bound dense-scene work without the cubic combinations of all
// finders. Prefer compact, approximately orthogonal, similarly sized groups.
fn local_triples(finders: &[Finder]) -> impl Iterator<Item = [usize; 3]> + use<> {
    let mut triples = Vec::new();
    for (a, finder) in finders.iter().enumerate() {
        let mut neighbors: Vec<_> = finders
            .iter()
            .enumerate()
            .filter(|(b, other)| *b != a && (0.35..=2.85).contains(&(other.module / finder.module)))
            .map(|(b, other)| {
                (
                    ((other.x - finder.x).powi(2) + (other.y - finder.y).powi(2)),
                    b,
                )
            })
            .collect();
        if neighbors.len() > 12 {
            neighbors.select_nth_unstable_by(12, |a, b| a.0.total_cmp(&b.0));
            neighbors.truncate(12);
        }
        for i in 0..neighbors.len() {
            for j in i + 1..neighbors.len() {
                let mut triple = [a, neighbors[i].1, neighbors[j].1];
                triple.sort_unstable();
                triples.push(triple);
            }
        }
    }
    triples.sort_unstable();
    triples.dedup();
    let local_keys = triples.clone();
    // Large single symbols can have many accidental finder-like data patches
    // nearer than their true corners, so the strongest finders' global triples
    // join the local ones. All are tried in order of geometric plausibility,
    // which puts the triples of further symbols before accidental ones.
    let strong = finders.len().min(12);
    let mut ranked: Vec<_> = (0..strong)
        .flat_map(|a| (a + 1..strong).flat_map(move |b| (b + 1..strong).map(move |c| [a, b, c])))
        .chain(triples.into_iter().filter(|t| t[2] >= strong))
        .map(|triple| (triple_score(finders, triple), triple))
        .collect();
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let out: Vec<_> = ranked.into_iter().map(|(_, t)| t).collect();
    // Preserve the exhaustive fallback order, but do not allocate/generate its
    // remaining triples after the caller reaches its decode-attempt budget.
    let end = if finders.len() <= 80 {
        finders.len()
    } else {
        0
    };
    let fallback = (0..end)
        .flat_map(move |a| (a + 1..end).flat_map(move |b| (b + 1..end).map(move |c| [a, b, c])))
        .filter(move |t| t[2] >= strong && local_keys.binary_search(t).is_err())
        .take(FALLBACK_TRIPLES);
    out.into_iter().chain(fallback)
}
// Keep scanline and component centers as separate hypotheses: damaged inner
// squares and distorted scanline crossings fail on different images.
fn component_center(finder: &Finder) -> Option<[f32; 2]> {
    let quad = finder.quad?;
    let first_diagonal = [quad[2][0] - quad[0][0], quad[2][1] - quad[0][1]];
    let second_diagonal = [quad[3][0] - quad[1][0], quad[3][1] - quad[1][1]];
    let determinant =
        first_diagonal[0] * second_diagonal[1] - first_diagonal[1] * second_diagonal[0];
    if determinant.abs() < 1e-6 {
        return None;
    }
    let delta = [quad[1][0] - quad[0][0], quad[1][1] - quad[0][1]];
    let t = (delta[0] * second_diagonal[1] - delta[1] * second_diagonal[0]) / determinant;
    let center = [
        quad[0][0] + t * first_diagonal[0],
        quad[0][1] + t * first_diagonal[1],
    ];
    ((0. ..=1.).contains(&t)
        && (center[0] - finder.x).hypot(center[1] - finder.y) <= finder.module * 1.2)
        .then_some(center)
}
fn component_affine(tl: &Finder, tr: &Finder, bl: &Finder, n: f32) -> Option<[f32; 8]> {
    let tl = component_center(tl)?;
    let tr = component_center(tr)?;
    let bl = component_center(bl)?;
    let ex = [(tr[0] - tl[0]) / (n - 7.), (tr[1] - tl[1]) / (n - 7.)];
    let ey = [(bl[0] - tl[0]) / (n - 7.), (bl[1] - tl[1]) / (n - 7.)];
    Some([
        ex[0],
        ey[0],
        tl[0] - 3.5 * (ex[0] + ey[0]),
        ex[1],
        ey[1],
        tl[1] - 3.5 * (ex[1] + ey[1]),
        0.,
        0.,
    ])
}
/// Native diagnostic only; exposes the actual production finder proposals.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn diagnostic_finders(image: &[bool], w: usize, h: usize) -> serde_json::Value {
    serde_json::Value::Array(
        finders(image, w, h).0
            .iter()
            .map(|f| serde_json::json!({"x":f.x,"y":f.y,"module":f.module,"support":f.support,"quad":f.quad}))
            .collect(),
    )
}
fn central_quad(bits: &[bool], w: usize, h: usize, finder: &Finder) -> Option<[[f32; 2]; 4]> {
    let x = crate::numeric::f32_isize(finder.x.floor());
    let y = crate::numeric::f32_isize(finder.y.floor());
    if x < 0
        || y < 0
        || x >= (w).cast_signed()
        || y >= (h).cast_signed()
        || !bits[(y).cast_unsigned() * w + (x).cast_unsigned()]
    {
        return None;
    }
    let radius = crate::numeric::f32_isize((finder.module * 3.5).ceil()) + 2;
    let left = (x - radius).max(0);
    let top = (y - radius).max(0);
    let right = (x + radius + 1).min((w).cast_signed());
    let bottom = (y + radius + 1).min((h).cast_signed());
    crate::component_geometry::quad(
        bits,
        w,
        [(x).cast_unsigned(), (y).cast_unsigned()],
        [
            (left).cast_unsigned(),
            (top).cast_unsigned(),
            (right).cast_unsigned(),
            (bottom).cast_unsigned(),
        ],
        [4., finder.module * finder.module * 20.],
    )
}
fn least_squares_homography(pairs: &[([f32; 2], [f32; 2])]) -> Option<[f32; 8]> {
    let mut normal = [[0f64; 9]; 8];
    for &(src, dst) in pairs {
        let [x, y] = src.map(f64::from);
        let [u, v] = dst.map(f64::from);
        for row in [
            [x, y, 1., 0., 0., 0., -u * x, -u * y, u],
            [0., 0., 0., x, y, 1., -v * x, -v * y, v],
        ] {
            for i in 0..8 {
                for j in 0..9 {
                    normal[i][j] += row[i] * row[j];
                }
            }
        }
    }
    for col in 0..8 {
        let pivot =
            (col..8).max_by(|&i, &j| normal[i][col].abs().total_cmp(&normal[j][col].abs()))?;
        if normal[pivot][col].abs() < 1e-9 {
            return None;
        }
        normal.swap(pivot, col);
        let d = normal[col][col];
        for value in &mut normal[col][col..] {
            *value /= d;
        }
        let pivot_row = normal[col];
        for (i, row) in normal.iter_mut().enumerate() {
            if i == col {
                continue;
            }
            let d = row[col];
            for (value, &coefficient) in row[col..].iter_mut().zip(&pivot_row[col..]) {
                *value -= d * coefficient;
            }
        }
    }
    Some(std::array::from_fn(|i| {
        crate::numeric::f64_f32(normal[i][8])
    }))
}
/// A triple as top-left, top-right and bottom-left finders with `corner` as the
/// top-left one, if its sides are of similar length (within a factor 2.5) and near
/// right angles.
fn oriented(triple: [&Finder; 3], corner: usize) -> Option<[&Finder; 3]> {
    let tl = triple[corner];
    let mut tr = triple[(corner + 1) % 3];
    let mut bl = triple[(corner + 2) % 3];
    let cross = (tr.x - tl.x) * (bl.y - tl.y) - (tr.y - tl.y) * (bl.x - tl.x);
    if cross < 0. {
        std::mem::swap(&mut tr, &mut bl);
    }
    let dx = distance(tl, tr);
    let dy = distance(tl, bl);
    if dx / dy < 0.4 || dx / dy > 2.5 {
        return None;
    }
    let dot = ((tr.x - tl.x) * (bl.x - tl.x) + (tr.y - tl.y) * (bl.y - tl.y)) / (dx * dy);
    if dot.abs() > 0.55 {
        None
    } else {
        Some([tl, tr, bl])
    }
}
/// The two axes of a finder's central square, each the sum of two opposite edges
/// (three modules each), so a noisy vertex moves them half as much.
fn quad_axes(q: [[f32; 2]; 4]) -> [[f32; 2]; 2] {
    [
        [
            q[1][0] - q[0][0] + q[2][0] - q[3][0],
            q[1][1] - q[0][1] + q[2][1] - q[3][1],
        ],
        [
            q[3][0] - q[0][0] + q[2][0] - q[1][0],
            q[3][1] - q[0][1] + q[2][1] - q[1][1],
        ],
    ]
}
/// Least alignment, as a cosine, of both directions from a corner finder to the
/// other two with its own axes.
const AXES_ALIGNMENT: f32 = 0.9;
/// How much better another finder's alignment must be than that of the corner
/// opposite the longest side to replace it.
const AXES_MARGIN: f32 = 0.1;
/// The top-left finder of a triple: the one opposite the longest side, `longest`,
/// unless its own axes fail to point at both other finders while another finder's
/// do, by a margin. A collapsed central square, or none, keeps that corner. Under strong foreshortening a side can outgrow the diagonal; at
/// the true corner the two directions run along the symbol's two edges, at the other
/// two corners one runs along its diagonal.
fn top_left(triple: [&Finder; 3], longest: usize) -> usize {
    let unit = |v: [f32; 2]| {
        let length = v[0].hypot(v[1]);
        (length >= 1.).then(|| [v[0] / length, v[1] / length])
    };
    let alignment = |i: usize| -> Option<f32> {
        let finder = triple[i];
        let [first, second] = quad_axes(finder.quad?).map(unit);
        let (first, second) = (first?, second?);
        // A collapsed square has no axes.
        if (first[0] * second[1] - first[1] * second[0]).abs() < 0.5 {
            return None;
        }
        let [a, b] = [(i + 1) % 3, (i + 2) % 3]
            .map(|j| unit([triple[j].x - finder.x, triple[j].y - finder.y]));
        let (a, b) = (a?, b?);
        let cos = |v: [f32; 2], e: [f32; 2]| (v[0] * e[0] + v[1] * e[1]).abs();
        // Each direction along its own edge.
        Some(f32::max(
            cos(a, first).min(cos(b, second)),
            cos(a, second).min(cos(b, first)),
        ))
    };
    let Some(kept) = alignment(longest) else {
        return longest;
    };
    if kept >= AXES_ALIGNMENT {
        return longest;
    }
    (0..3)
        .filter(|&i| i != longest)
        .filter_map(|i| Some((i, alignment(i)?)))
        .filter(|&(_, a)| a >= AXES_ALIGNMENT && a >= kept + AXES_MARGIN)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(longest, |(i, _)| i)
}
fn finder_homography(tl: &Finder, tr: &Finder, bl: &Finder, n: f32) -> Option<[f32; 8]> {
    let ex = [(tr.x - tl.x) / (n - 7.), (tr.y - tl.y) / (n - 7.)];
    let ey = [(bl.x - tl.x) / (n - 7.), (bl.y - tl.y) / (n - 7.)];
    let corners = [[-1.5, -1.5], [1.5, -1.5], [1.5, 1.5], [-1.5, 1.5]];
    let mut pairs = Vec::new();
    for (f, center) in [(tl, [3.5, 3.5]), (tr, [n - 3.5, 3.5]), (bl, [3.5, n - 3.5])] {
        let q = f.quad?;
        let rotation = (0..4).min_by(|&a, &b| {
            let score = |rotation: usize| {
                corners
                    .iter()
                    .enumerate()
                    .map(|(i, &[x, y])| {
                        let p = q[(rotation + i) % 4];
                        (p[0] - f.x - x * ex[0] - y * ey[0]).powi(2)
                            + (p[1] - f.y - x * ex[1] - y * ey[1]).powi(2)
                    })
                    .sum::<f32>()
            };
            score(a).total_cmp(&score(b))
        })?;
        for (i, [x, y]) in corners.into_iter().enumerate() {
            pairs.push(([center[0] + x, center[1] + y], q[(rotation + i) % 4]));
        }
    }
    least_squares_homography(&pairs)
}
/// Block thresholds in the style of the `ZXing` hybrid binarizer: 8-pixel blocks,
/// flat blocks inherit their neighbors' black point, and each block uses the mean
/// black point of its 5x5 block neighborhood.
///
/// # Panics
///
/// Panics if `gray` is shorter than `w * h`.
#[must_use]
pub fn binarize_hybrid(gray: &[u8], w: usize, h: usize) -> Vec<bool> {
    const BLOCK: usize = 8;
    let (columns, rows) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    if columns < 5 || rows < 5 {
        return binarize(gray, w, h, true);
    }
    let offset = |block: usize, limit: usize| (block * BLOCK).min(limit - BLOCK);
    let mut black = vec![0_u32; columns * rows];
    for by in 0..rows {
        let y0 = offset(by, h);
        for bx in 0..columns {
            let x0 = offset(bx, w);
            let (mut sum, mut min, mut max) = (0_u32, 255_u8, 0_u8);
            for y in y0..y0 + BLOCK {
                for &pixel in &gray[y * w + x0..y * w + x0 + BLOCK] {
                    sum += u32::from(pixel);
                    min = min.min(pixel);
                    max = max.max(pixel);
                }
            }
            let mut average = sum >> 6;
            if max - min <= 24 {
                average = u32::from(min) / 2;
                if by > 0 && bx > 0 {
                    let neighbors = (black[(by - 1) * columns + bx]
                        + 2 * black[by * columns + bx - 1]
                        + black[(by - 1) * columns + bx - 1])
                        / 4;
                    if u32::from(min) < neighbors {
                        average = neighbors;
                    }
                }
            }
            black[by * columns + bx] = average;
        }
    }
    let mut out = vec![false; w * h];
    for by in 0..rows {
        let y0 = offset(by, h);
        let top = by.clamp(2, rows - 3);
        for bx in 0..columns {
            let x0 = offset(bx, w);
            let left = bx.clamp(2, columns - 3);
            let mut sum = 0;
            for ny in top - 2..=top + 2 {
                for nx in left - 2..=left + 2 {
                    sum += black[ny * columns + nx];
                }
            }
            let threshold = sum / 25;
            for y in y0..y0 + BLOCK {
                for x in x0..x0 + BLOCK {
                    out[y * w + x] = u32::from(gray[y * w + x]) <= threshold;
                }
            }
        }
    }
    out
}
#[must_use]
///
/// # Panics
///
/// During local thresholding, panics if `gray` is shorter than `w * h` or if
/// the dimensions overflow intermediate allocation/index calculations.
pub fn binarize(gray: &[u8], w: usize, h: usize, local: bool) -> Vec<bool> {
    if !local {
        return super::threshold(gray, 0);
    }
    let radius = 16;
    let mut out = vec![false; w * h];
    // Only the current 33-row window is needed. A full-frame u64
    // integral image costs eight bytes per pixel; column sums cost two per
    // image column (at most 33 * 255), with integer-exact window totals
    // bounded by 33 * 33 * 255.
    let mut columns = vec![0_u16; w];
    let mut prefix = vec![0_u32; w + 1];
    let mut top = 0;
    let mut bottom = 0;
    for y in 0..h {
        let next_top = y.saturating_sub(radius);
        let next_bottom = y.saturating_add(radius + 1).min(h);
        // Inside the frame the window slides by one row: add and remove in one pass.
        if bottom + 1 == next_bottom && top + 1 == next_top {
            let entering = &gray[bottom * w..(bottom + 1) * w];
            let leaving = &gray[top * w..(top + 1) * w];
            for ((column, &add), &remove) in columns.iter_mut().zip(entering).zip(leaving) {
                // A column of 33 rows always fits; wrapping only skips the overflow checks.
                *column = column
                    .wrapping_add(u16::from(add))
                    .wrapping_sub(u16::from(remove));
            }
            bottom += 1;
            top += 1;
        }
        while bottom < next_bottom {
            for (column, &pixel) in columns.iter_mut().zip(&gray[bottom * w..(bottom + 1) * w]) {
                *column += u16::from(pixel);
            }
            bottom += 1;
        }
        while top < next_top {
            for (column, &pixel) in columns.iter_mut().zip(&gray[top * w..(top + 1) * w]) {
                *column -= u16::from(pixel);
            }
            top += 1;
        }
        if w >= 33 {
            let rows = u32::try_from(bottom - top).expect("window height is at most 33");
            let input = &gray[y * w..(y + 1) * w];
            let output = &mut out[y * w..(y + 1) * w];
            let mut total = 0_u32;
            for (sum, &column) in prefix[1..].iter_mut().zip(&columns) {
                total = total.wrapping_add(u32::from(column));
                *sum = total;
            }
            // Prefix subtraction is exact modulo u32 even for very wide images:
            // each local window remains bounded by 33*33*255.
            for x in 0..16 {
                let area = rows * u32::try_from(x + 17).expect("edge window is below 33");
                output[x] = (u32::from(input[x]) + 5) * area < prefix[x + 17];
            }
            let area = rows * 33;
            // Zipped slices keep bounds checks out of the loop, which matters
            // most in WebAssembly.
            let interior = output[16..w - 16].iter_mut().zip(&input[16..w - 16]);
            let sums = prefix[33..].iter().zip(&prefix[..w - 32]);
            for ((bit, &pixel), (&high, &low)) in interior.zip(sums) {
                *bit = (u32::from(pixel) + 5) * area < high.wrapping_sub(low);
            }
            for x in w - 16..w {
                let area = rows * u32::try_from(w - x + 16).expect("edge window is below 33");
                let total = prefix[w].wrapping_sub(prefix[x - 16]);
                output[x] = (u32::from(input[x]) + 5) * area < total;
            }
            continue;
        }
        let mut left = 0;
        let mut right = 0;
        let mut total = 0_u32;
        while right < w.min(radius + 1) {
            total += u32::from(columns[right]);
            right += 1;
        }
        for x in 0..w {
            let l = x.saturating_sub(radius);
            let r = x.saturating_add(radius + 1).min(w);
            while left < l {
                total -= u32::from(columns[left]);
                left += 1;
            }
            while right < r {
                total += u32::from(columns[right]);
                right += 1;
            }
            let area = (bottom - top) * (r - l);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "Both clamped window sides are at most 33 pixels; area is at most 1089."
            )]
            let area = area as u32;
            out[y * w + x] = (u32::from(gray[y * w + x]) + 5) * area < total;
        }
    }
    out
}
fn distance(a: &Finder, b: &Finder) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}
#[must_use]
pub fn homography(src: [[f32; 2]; 4], dst: [[f32; 2]; 4]) -> Option<[f32; 8]> {
    let mut equations = [[0.; 9]; 8];
    for i in 0..4 {
        let [x, y] = src[i];
        let [u, v] = dst[i];
        equations[2 * i] = [x, y, 1., 0., 0., 0., -u * x, -u * y, u];
        equations[2 * i + 1] = [0., 0., 0., x, y, 1., -v * x, -v * y, v];
    }
    for col in 0..8 {
        let pivot = (col..8)
            .max_by(|&i, &j| equations[i][col].abs().total_cmp(&equations[j][col].abs()))?;
        if equations[pivot][col].abs() < 1e-7 {
            return None;
        }
        equations.swap(pivot, col);
        let d = equations[col][col];
        for value in &mut equations[col][col..] {
            *value /= d;
        }
        let pivot_row = equations[col];
        for (i, row) in equations.iter_mut().enumerate() {
            if i == col {
                continue;
            }
            let d = row[col];
            for (value, &coefficient) in row[col..].iter_mut().zip(&pivot_row[col..]) {
                *value -= d * coefficient;
            }
        }
    }
    Some(std::array::from_fn(|i| equations[i][8]))
}
/// The binary pixel under `point`, or `None` outside the image.
fn pixel(image: &[bool], width: usize, height: usize, point: [f32; 2]) -> Option<bool> {
    if !point[0].is_finite() || !point[1].is_finite() {
        return None;
    }
    let x = crate::numeric::f32_isize(point[0].floor());
    let y = crate::numeric::f32_isize(point[1].floor());
    (x >= 0 && y >= 0 && x < width.cast_signed() && y < height.cast_signed())
        .then(|| image[y.cast_unsigned() * width + x.cast_unsigned()])
}
#[must_use]
pub fn map(t: &[f32; 8], x: f32, y: f32) -> [f32; 2] {
    let z = t[6] * x + t[7] * y + 1.;
    [
        (t[0] * x + t[1] * y + t[2]) / z,
        (t[3] * x + t[4] * y + t[5]) / z,
    ]
}
fn alignment(
    image: &[bool],
    w: usize,
    h: usize,
    guess: [f32; 2],
    ex: [f32; 2],
    ey: [f32; 2],
) -> Vec<[f32; 2]> {
    alignment_cached::search(image, w, h, guess, ex, ey)
}

#[must_use]
pub fn sample(
    image: &[bool],
    w: usize,
    h: usize,
    n: usize,
    transform: &[f32; 8],
    offset: f32,
) -> Option<Vec<bool>> {
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let p = map(
                transform,
                crate::numeric::usize_f32(x) + 0.5 + offset,
                crate::numeric::usize_f32(y) + 0.5 + offset,
            );
            let xx = crate::numeric::f32_isize(p[0].floor());
            let yy = crate::numeric::f32_isize(p[1].floor());
            if xx < 0 || yy < 0 || xx >= (w).cast_signed() || yy >= (h).cast_signed() {
                return None;
            }
            out.push(image[(yy).cast_unsigned() * w + (xx).cast_unsigned()]);
        }
    }
    Some(out)
}
// Saturating conversion matches the scalar WASM coordinate cast, including NaN.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
#[inline]
fn finder_coordinates(base: f32, step: f32) -> [isize; 8] {
    use core::arch::wasm32::{
        f32x4, f32x4_add, f32x4_floor, f32x4_mul, f32x4_splat, i32x4_extract_lane,
        i32x4_trunc_sat_f32x4,
    };
    let coordinate = |ys| {
        i32x4_trunc_sat_f32x4(f32x4_floor(f32x4_add(
            f32x4_splat(base),
            f32x4_mul(ys, f32x4_splat(step)),
        )))
    };
    let lo = coordinate(f32x4(-3., -2., -1., 0.));
    let hi = coordinate(f32x4(1., 2., 3., 4.));
    [
        i32x4_extract_lane::<0>(lo),
        i32x4_extract_lane::<1>(lo),
        i32x4_extract_lane::<2>(lo),
        i32x4_extract_lane::<3>(lo),
        i32x4_extract_lane::<0>(hi),
        i32x4_extract_lane::<1>(hi),
        i32x4_extract_lane::<2>(hi),
        i32x4_extract_lane::<3>(hi),
    ]
    .map(|coordinate| isize::try_from(coordinate).expect("WASM32 coordinates fit isize"))
}

fn finder_grid_valid(
    image: &[bool],
    w: usize,
    h: usize,
    center: [f32; 2],
    ex: [f32; 2],
    ey: [f32; 2],
) -> bool {
    let mut errors = 0_u32;
    // The error count does not depend on the cell order, so the cells run column
    // by column with each column's base position computed once. Every position
    // is `(center + x * ex) + y * ey`. On a false candidate about half of the
    // cells mismatch at random, so a column is counted without branches and
    // the limit is tested once per column: the decision is the full count's.
    for x in -3i32..=3 {
        let fx = crate::numeric::f64_f32(f64::from(x));
        let base = [center[0] + fx * ex[0], center[1] + fx * ex[1]];
        #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
        let coordinates = (
            finder_coordinates(base[0], ey[0]),
            finder_coordinates(base[1], ey[1]),
        );
        for y in -3i32..=3 {
            #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
            let (xx, yy) = {
                let at = usize::try_from(y + 3).expect("finder row is nonnegative");
                (coordinates.0[at], coordinates.1[at])
            };
            #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
            let (xx, yy) = {
                let fy = crate::numeric::f64_f32(f64::from(y));
                (
                    crate::numeric::f32_isize((base[0] + fy * ey[0]).floor()),
                    crate::numeric::f32_isize((base[1] + fy * ey[1]).floor()),
                )
            };
            let expected = x.abs().max(y.abs()) != 2;
            // A negative coordinate wraps to a value above every image side.
            let (xx, yy) = (xx.cast_unsigned(), yy.cast_unsigned());
            let inside = xx < w && yy < h;
            let cell = image
                .get(yy.wrapping_mul(w).wrapping_add(xx))
                .is_some_and(|&cell| cell == expected);
            errors += u32::from(!(inside & cell));
        }
        if errors > 20 {
            return false;
        }
    }
    true
}
/// Alignment-grid retries of a bounded pass (budget below [`FULL_BUDGET`]).
const BOUNDED_GRID_RETRIES: usize = 2;
/// Decode attempts of a complete detection; reaching it starts partial recovery.
pub const FULL_BUDGET: usize = 1200;
/// Attempts each read adds to [`FULL_BUDGET`], so frames without reads keep its bound.
const ATTEMPTS_PER_READ: usize = 24;
/// Attempts a pass gains when its base thresholds use up the budget before the
/// foreground split it tries next.
const FOREGROUND_ALLOWANCE: usize = 300;
/// Mode-dependent work limits and decoding retries of a QR detection. Every QR
/// reader, alone or in a multi-format group, uses [`Policy::for_mode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// Once a symbol is read, a threshold mode stops trying triples after this
    /// many decode attempts without a further read. Further symbols' triples rank
    /// early, so this skips the long tail of accidental triples; images without
    /// any read keep the full attempt budget.
    pub patience: usize,
    /// The patience once two or more symbols are read. A frame that already
    /// shows several symbols likely holds more, and on a sheet of codes over a
    /// grainy background the false triples between two true ones can outlast
    /// the single-read patience.
    pub several_patience: usize,
    /// Alignment searches per detection pass. Plausible but false triples on
    /// textured frames reach this costly stage.
    pub alignment_budget: usize,
    /// Search for an alignment pattern whatever the format bits look like.
    /// Otherwise search only where an affine fit from the finders reads intact
    /// format information.
    pub align_anyway: bool,
    /// Retry the majority of the offset samplings with the modules on which they
    /// disagree as erasures.
    pub offset_erasures: bool,
    /// The gray resampling retry after the threshold samplings.
    pub gray: GrayRetry,
    /// Extend a standard pass with the foreground split once it stopped with
    /// work left and likely holds further symbols (see [`further_symbols_likely`]).
    pub dense_foreground: bool,
    /// Reads after which a pass that stopped with work left likely holds further
    /// symbols whatever its finders look like; fewer reads need finders like a sheet's.
    pub sheet_reads: usize,
    /// Finders of the standard threshold modes recorded in
    /// [`crate::regions::Regions::qr_finders`] for the QR frontend's window retry.
    pub recorded_finders: usize,
    /// Decode attempts of each pass of [`evidence_retry`], which retries a frame that
    /// read nothing but holds QR or Micro QR evidence; 0 turns the retry off. Texture
    /// that gave the evidence can hold hundreds of false triples; the budget bounds
    /// what a frame without QR pays, and the pass stops quietly.
    pub evidence_budget: usize,
    /// The symbols whose evidence [`evidence_retry`] retries.
    pub evidence_symbols: Symbols,
    /// The standard threshold modes a pass skips once earlier ones read symbols.
    pub settle: Settle,
    /// Piecewise alignment-grid samplings per detection pass, for version 7 and
    /// larger candidates whose header passed but whose single grid did not decode.
    pub grid_budget: usize,
}
/// The standard threshold modes a pass skips after reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    /// Every mode runs.
    Never,
    /// Once a symbol is read, the inverse modes are skipped, and the local mode
    /// decodes only when its own finders include unclaimed ones: three for a QR Code,
    /// one for a Micro QR. A further symbol in shadow shows its finders there; one of
    /// the other polarity beside a read symbol is left to High.
    Explained,
}
/// Resampling module centers in gray with module-space thresholds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrayRetry {
    /// No gray resampling.
    Off,
    /// Decode the gray resampling where the first threshold sampling reads intact
    /// format information. Triples of texture that pass the cheaper header check
    /// rarely do, so frames without QR keep their cost.
    Intact,
    /// Decode the gray resampling.
    Hard,
    /// Also retry the gray resampling with its weakest modules as erasures.
    Erasures,
}
impl Policy {
    /// The policy of scanner `mode` (0 Low, 1 Medium, 2 High, 3 Very High).
    #[must_use]
    pub const fn for_mode(mode: usize) -> Self {
        Self {
            // Low serves live camera frames, where the next frame is another chance.
            patience: if mode == 0 { 50 } else { 100 },
            several_patience: 100,
            // Low and Medium bound the alignment searches per pass; High keeps searching.
            alignment_budget: match mode {
                0 => 150,
                1 => 25,
                _ => usize::MAX,
            },
            // Low checks the format bits first: false triples would otherwise use up
            // its budget. Medium's budget is small enough that the check would save
            // nothing.
            align_anyway: mode != 0,
            offset_erasures: true,
            // Low resamples in gray only grids with intact format information;
            // Medium has no use for the erasure retry.
            gray: match mode {
                0 => GrayRetry::Intact,
                1 => GrayRetry::Hard,
                _ => GrayRetry::Erasures,
            },
            // High's standard pass already includes the foreground split.
            dense_foreground: mode <= 1,
            // Low and Medium continue after two or three reads only where the
            // finders look like a sheet's.
            sheet_reads: if mode <= 1 { 4 } else { 2 },
            // Low has no window retry.
            recorded_finders: if mode == 0 {
                0
            } else {
                crate::regions::MAX_QR_FINDERS
            },
            // Low and Medium retry Micro QR evidence; for QR Code, Medium and above run
            // their own foreground and sharpened recoveries.
            evidence_budget: if mode <= 1 { 200 } else { 0 },
            evidence_symbols: Symbols {
                qr: mode == 0,
                micro: true,
            },
            // High and above search every mode.
            settle: if mode <= 1 {
                Settle::Explained
            } else {
                Settle::Never
            },
            // Low tries the alignment grid of two large candidates per pass; Medium
            // and above of sixteen, as the false triples in the data area of a
            // large symbol rank among the true one.
            grid_budget: if mode == 0 { 2 } else { 16 },
        }
    }
}
/// The threshold modes and budgets of one detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    /// Threshold modes of [`crate::binarization::Images`], in search order.
    pub modes: std::ops::Range<usize>,
    /// Also test bounded timing-guided curved grids (Very High effort).
    pub curved: bool,
    /// Decode attempts. A budget below [`FULL_BUDGET`] ends the pass without
    /// partial recovery or a work-limited flag.
    pub budget: usize,
}
/// Threshold modes of a standard pass: the global, local and their inverses.
const STANDARD_MODES: usize = 4;
/// Threshold modes of a pass extended by the foreground split.
const EXTENDED_MODES: usize = 6;
impl Pass {
    /// The standard threshold modes; `extended` adds the foreground split and
    /// `curved` the curved grids.
    #[must_use]
    pub fn effort(extended: bool, curved: bool) -> Self {
        Self {
            modes: 0..if extended {
                EXTENDED_MODES
            } else {
                STANDARD_MODES
            },
            curved,
            budget: FULL_BUDGET,
        }
    }
}
/// The QR reader of the multi-format groups under `policy`: effort 2 adds the
/// foreground split and effort 3 the curved grids. Above
/// effort 1, frames up to one megapixel are searched again after sharpening;
/// its reads join unless the same payload already covers that area.
///
/// # Panics
///
/// Panics if a supplied binary image or region dimensions are inconsistent.
#[expect(
    clippy::too_many_arguments,
    reason = "The group reader carries the frame, shared region and threshold state, mode policy, effort and symbol selection."
)]
pub fn detect_group(
    image: &[u8],
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    binary_images: &mut crate::binarization::Images<'_>,
    policy: Policy,
    effort: usize,
    symbols: Symbols,
) -> (Vec<Detection>, bool) {
    let pass = Pass::effort(effort > 1, effort > 2);
    let (mut reads, mut limited) =
        detect_symbols(w, h, regions, binary_images, policy, pass.clone(), symbols);
    evidence_retry(
        image,
        [w, h],
        &mut reads,
        regions,
        binary_images,
        policy,
        symbols,
    );
    if effort > 1 && w * h <= SHARPEN_MAX_PIXELS {
        let enhanced = crate::qr_enhance::sharpen(image, w, h);
        let mut recovery = crate::binarization::Images::new(&enhanced, w, h);
        let (extra, extra_limited) =
            detect_symbols(w, h, regions, &mut recovery, policy, pass, symbols);
        limited |= extra_limited;
        for read in extra {
            if !reads.iter().any(|prior| {
                prior.format == read.format
                    && prior.text == read.text
                    && prior.structured_append == read.structured_append
                    && crate::regions::overlap(&prior.polygon, &read.polygon) >= 0.65
            }) {
                reads.push(read);
            }
        }
    }
    (reads, limited)
}
/// Frames up to this size take the sharpened passes of [`detect_group`] and
/// [`evidence_retry`].
pub const SHARPEN_MAX_PIXELS: usize = 1_048_576;
/// Retry a frame whose standard pass read nothing (`reads` empty) but left an
/// undecoded region of the selected `symbols`, or a grid close to one
/// ([`crate::regions::Regions::near_qr`], [`crate::regions::Regions::near_micro_qr`]):
/// the localization found a symbol that the frame-wide thresholds or blur kept from
/// decoding. The foreground split first separates the symbol from a dark surround,
/// then frames up to [`SHARPEN_MAX_PIXELS`] are searched again after sharpening.
/// Without such evidence, or under a policy without [`Policy::evidence_budget`], it
/// does nothing, so frames without QR keep their cost. QR evidence from a pass cut
/// by its work limits does not count: dense texture yields accidental QR grids, and
/// the retry would repeat its costly finder search.
///
/// # Panics
///
/// Panics if a supplied binary image or region dimensions are inconsistent.
pub fn evidence_retry(
    image: &[u8],
    [w, h]: [usize; 2],
    reads: &mut Vec<Detection>,
    regions: &crate::regions::Regions,
    binary_images: &mut crate::binarization::Images<'_>,
    policy: Policy,
    symbols: Symbols,
) {
    let found = |format: &str| regions.candidates.iter().any(|r| r.format == format);
    let qr = symbols.qr
        && policy.evidence_symbols.qr
        && !regions.limited
        && (regions.near_qr || found("QRCode"));
    let micro = symbols.micro
        && policy.evidence_symbols.micro
        && (regions.near_micro_qr || found("MicroQRCode"));
    if policy.evidence_budget == 0 || !reads.is_empty() || !(qr || micro) {
        return;
    }
    // The frame's undecoded regions and work flag stay those of its standard pass:
    // the retry's other geometry would displace the regions that later
    // recoveries resample.
    let mut scratch = crate::regions::Regions::default();
    let foreground = Pass {
        modes: STANDARD_MODES..EXTENDED_MODES,
        curved: false,
        budget: policy.evidence_budget,
    };
    *reads = detect_symbols(
        w,
        h,
        &mut scratch,
        binary_images,
        policy,
        foreground,
        symbols,
    )
    .0;
    if reads.is_empty() && w * h <= SHARPEN_MAX_PIXELS {
        let enhanced = crate::qr_enhance::sharpen(image, w, h);
        let mut recovery = crate::binarization::Images::new(&enhanced, w, h);
        let pass = Pass {
            budget: policy.evidence_budget,
            ..Pass::effort(false, false)
        };
        *reads = detect_symbols(w, h, &mut scratch, &mut recovery, policy, pass, symbols).0;
    }
}
/// Whether a pass that stopped with work left likely holds further symbols: it
/// read `sheet_reads` or more, or it read fewer than that, or used up its budget,
/// among `finders` that look like a sheet of equal symbols. There at least 12
/// finders (four symbols) share one module size within 25% and make up 85% of all;
/// texture and the usual photo of one or two symbols give finders of scattered sizes.
fn further_symbols_likely(
    reads: usize,
    sheet_reads: usize,
    starved: bool,
    finders: &[Finder],
) -> bool {
    if reads >= sheet_reads {
        return true;
    }
    if reads == 0 && !starved {
        return false;
    }
    let mut modules: Vec<f32> = finders.iter().map(|finder| finder.module).collect();
    modules.sort_by(f32::total_cmp);
    let mut group = 0;
    let mut first = 0;
    for (last, &module) in modules.iter().enumerate() {
        while module > modules[first] * 1.25 {
            first += 1;
        }
        group = group.max(last + 1 - first);
    }
    group >= 12 && group * 20 >= modules.len() * 17
}
/// Sampling offsets, in modules, of the three grids tried for every transform.
const GRID_OFFSETS: [f32; 3] = [0., -0.2, 0.2];
/// Whether any of the transforms reads intact format information.
fn format_intact_under(
    image: &[bool],
    [w, h]: [usize; 2],
    n: usize,
    transforms: &[[f32; 8]],
) -> bool {
    transforms.iter().any(|t| {
        GRID_OFFSETS.into_iter().any(|offset| {
            let read = |x: usize, y: usize| {
                let p = map(
                    t,
                    crate::numeric::usize_f32(x) + 0.5 + offset,
                    crate::numeric::usize_f32(y) + 0.5 + offset,
                );
                let xx = crate::numeric::f32_isize(p[0].floor());
                let yy = crate::numeric::f32_isize(p[1].floor());
                (xx >= 0 && yy >= 0 && xx < w.cast_signed() && yy < h.cast_signed())
                    .then(|| image[yy.cast_unsigned() * w + xx.cast_unsigned()])
            };
            qr::format_intact(n, read)
        })
    })
}
/// Detect QR symbols in the threshold modes of `pass` under `policy`.
///
/// # Panics
///
/// Panics if a supplied binary image or region dimensions are inconsistent.
pub fn detect_with(
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    binary_images: &mut crate::binarization::Images<'_>,
    policy: Policy,
    pass: Pass,
) -> (Vec<Detection>, bool) {
    detect_symbols(w, h, regions, binary_images, policy, pass, Symbols::QR)
}
/// The QR-family symbols a detection reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Symbols {
    /// QR Code (Model 2), from finder triples and the single- and two-finder recoveries.
    pub qr: bool,
    /// Micro QR, from finders no read claims.
    pub micro: bool,
}
impl Symbols {
    /// QR Code only.
    pub const QR: Self = Self {
        qr: true,
        micro: false,
    };
}
/// [`detect_with`] for the selected QR-family `symbols`; both share one finder
/// search per threshold mode.
///
/// # Panics
///
/// Panics if a supplied binary image or region dimensions are inconsistent.
#[expect(
    clippy::too_many_lines,
    reason = "QR detection preserves its ordered finder hypotheses and shared work budgets in one transaction."
)]
pub fn detect_symbols(
    w: usize,
    h: usize,
    regions: &mut crate::regions::Regions,
    binary_images: &mut crate::binarization::Images<'_>,
    policy: Policy,
    Pass {
        modes,
        curved: curved_recovery,
        budget,
    }: Pass,
    symbols: Symbols,
) -> (Vec<Detection>, bool) {
    let mut results: Vec<Detection> = Vec::new();
    let mut attempts = 0;
    let mut header_rejects = 0_usize;
    let mut align_calls = 0_usize;
    let mut grid_calls = 0_usize;
    // Bounded extra passes (windows, block thresholds, evidence) of the same frame
    // share its candidates: they take few grid retries.
    let grid_budget = if budget < FULL_BUDGET {
        policy.grid_budget.min(BOUNDED_GRID_RETRIES)
    } else {
        policy.grid_budget
    };
    let mut curved_attempts = 0;
    let mut curved_limited = false;
    let mut single_attempts = 0;
    let mut single_alignments = 0;
    let mut single_limited = false;
    let mut micro_budget = micro::Budget::default();
    let mut micro_renewed = false;
    let mut micro_limited = false;
    let mut used: Vec<Finder> = Vec::new();
    let mut prior_count = 0;
    let mut partial_modes: Vec<(usize, Vec<Finder>)> = Vec::new();
    // The offset samplings are kept only for the retries that use them.
    let keep_samples = policy.offset_erasures || policy.gray != GrayRetry::Off;
    // A standard pass that stopped with work left and likely holds more symbols,
    // such as a sheet or a crop of one, continues with its foreground split: it
    // separates the symbols from a dark surround that the frame-wide thresholds
    // share with them.
    let dense = if policy.dense_foreground && modes.end == STANDARD_MODES {
        STANDARD_MODES..EXTENDED_MODES
    } else {
        0..0
    };
    let standard_end = modes.end;
    let foreground_follows = standard_end > STANDARD_MODES || !dense.is_empty();
    // Set once the base thresholds (modes 0-3) used up the budget: the pass then
    // continues with its foreground split under `FOREGROUND_ALLOWANCE` extra
    // attempts instead of ending. The global threshold depends on the whole frame,
    // so without this, padding or a larger frame around the same symbols could
    // starve the split that reads them.
    let mut starved = false;
    for mode in modes.chain(dense) {
        if mode >= STANDARD_MODES && !micro_renewed {
            // Finders that fail in the standard modes are scored again in each of them; the
            // foreground modes get their own scoring allowance so they are not starved.
            micro_budget.renew_scoring();
            micro_renewed = true;
        }
        if starved && mode < STANDARD_MODES {
            continue;
        }
        if mode >= standard_end
            && !(regions.limited
                && partial_modes.iter().any(|(_, finders)| {
                    further_symbols_likely(results.len(), policy.sheet_reads, starved, finders)
                }))
        {
            break;
        }
        let mut read_count = results.len();
        let mut last_read = attempts;
        if (STANDARD_MODES..EXTENDED_MODES).contains(&mode) && !binary_images.has_qr_contrast() {
            continue;
        }
        if mode >= EXTENDED_MODES && !binary_images.has_qr_upper_contrast() {
            continue;
        }
        if binary_images.is_duplicate(mode) && results.len() == prior_count {
            continue;
        }
        let settled =
            policy.settle == Settle::Explained && !results.is_empty() && mode < STANDARD_MODES;
        if settled && mode >= 2 {
            continue;
        }
        prior_count = results.len();
        let step = row_step(w, h);
        let gray = binary_images.gray();
        let (image, row_cache) = binary_images.get_with_runs(mode, step);
        let (mut finders, capped) = finders_with_rows(image, w, h, Some(row_cache));
        if settled {
            let unclaimed = finders
                .iter()
                .filter(|p| {
                    !used
                        .iter()
                        .any(|q| distance(p, q) < p.module.min(q.module) * 2.)
                })
                .count();
            if unclaimed < if symbols.micro { 1 } else { 3 } {
                continue;
            }
        }
        regions.limited |= capped;
        if symbols.qr && mode < STANDARD_MODES {
            let room = policy
                .recorded_finders
                .saturating_sub(regions.qr_finders.len());
            regions.qr_finders.extend(
                finders
                    .iter()
                    .take(room)
                    .map(|f| [f.x, f.y, f.module, crate::numeric::usize_f32(f.support)]),
            );
        }
        if symbols.qr {
            single_limited |= single::recover(
                image,
                w,
                h,
                &finders,
                &mut results,
                &mut used,
                &mut single_attempts,
                &mut single_alignments,
            );
        }
        // Already decoded patterns cannot form another physical QR symbol.
        // Removing them also exposes distant corners of a large remaining code
        // after surrounding small symbols were decoded on an earlier pass.
        finders.retain(|p| {
            !used
                .iter()
                .any(|q| distance(p, q) < p.module.min(q.module) * 2.)
        });
        // Dense scenes skip the exhaustive fallback beyond the local triples.
        regions.limited |= finders.len() > 80;
        // Micro QR alone needs no finder triples.
        let triples = if symbols.qr { finders.as_slice() } else { &[] };
        'triples: for [a, b, c] in local_triples(triples) {
            if results.len() > read_count {
                read_count = results.len();
                last_read = attempts;
            }
            let patience = if read_count > 1 {
                policy.several_patience
            } else {
                policy.patience
            };
            if read_count > 0 && attempts - last_read > patience {
                // The remaining triples were skipped: report limited work.
                regions.limited = true;
                break;
            }
            let finder_triple = [&finders[a], &finders[b], &finders[c]];
            // A decoded symbol owns its three finder patterns. Reusing those
            // physical patterns creates duplicate or cross-symbol triples.
            if finder_triple.iter().any(|p| {
                used.iter()
                    .any(|q| distance(p, q) < p.module.min(q.module) * 2.)
            }) {
                continue;
            }
            let distances = [
                distance(finder_triple[1], finder_triple[2]),
                distance(finder_triple[0], finder_triple[2]),
                distance(finder_triple[0], finder_triple[1]),
            ];
            let longest = (0..3)
                .max_by(|&i, &j| distances[i].total_cmp(&distances[j]))
                .unwrap();
            // A corner taken from the finders' axes that fails the side and angle
            // checks falls back to the one opposite the longest side.
            let corner = top_left(finder_triple, longest);
            let Some([tl, tr, bl]) = oriented(finder_triple, corner)
                .or_else(|| oriented(finder_triple, longest).filter(|_| corner != longest))
            else {
                continue;
            };
            let dx = distance(tl, tr);
            let dy = distance(tl, bl);
            // Axis-aligned cross sections through a rotated square
            // overestimate module width (sqrt(2) at 45 degrees).
            let rotation_scale = f32::midpoint(
                (tr.x - tl.x).abs().max((tr.y - tl.y).abs()) / dx,
                (bl.x - tl.x).abs().max((bl.y - tl.y).abs()) / dy,
            );
            let module = (tl.module + tr.module + bl.module) / 3. * rotation_scale;
            // Finder separation is measured along the symbol axes;
            // use the rotation-corrected module width here too.
            if dx < module * 10. || dy < module * 10. {
                continue;
            }
            let estimate = (f32::midpoint(dx, dy) / module + 7. - 17.) / 4.;
            if !(0. ..=42.).contains(&estimate) {
                continue;
            }
            let center = [f32::midpoint(tr.x, bl.x), f32::midpoint(tr.y, bl.y)];
            if results.iter().any(|r| {
                r.polygon
                    .iter()
                    .fold([0., 0.], |a, p| [a[0] + p[0] / 4., a[1] + p[1] / 4.])
                    .iter()
                    .zip(center)
                    .map(|(&x, y)| (x - y).powi(2))
                    .sum::<f32>()
                    < module.powi(2) * 36.
            }) {
                continue;
            }
            let nearest = crate::numeric::f32_isize(estimate.round());
            // The first version whose header passed seeds the grid retry below.
            let mut triple_seed: Option<(usize, [f32; 8])> = None;
            let reads_before = results.len();
            'versions: for delta in [0, -1, 1, -2, 2] {
                let version = nearest + delta;
                if !(1..=40).contains(&version) {
                    continue;
                }
                let n = 17 + (version).cast_unsigned() * 4;
                let nf = crate::numeric::usize_f32(n);
                let ex = [(tr.x - tl.x) / (nf - 7.), (tr.y - tl.y) / (nf - 7.)];
                let ey = [(bl.x - tl.x) / (nf - 7.), (bl.y - tl.y) / (nf - 7.)];
                let affine_valid = finder_triple
                    .iter()
                    .all(|finder| finder_grid_valid(image, w, h, [finder.x, finder.y], ex, ey));
                let br = [tr.x + bl.x - tl.x, tr.y + bl.y - tl.y];
                let mut any_valid = affine_valid;
                // The latest transform whose header passed for this version: the
                // later stages, through an alignment pattern, fit a large symbol best.
                let mut grid_seed: Option<[f32; 8]> = None;
                // Preserve transform and offset order while avoiding unused geometric fits.
                let mut early: Vec<[f32; 8]> = Vec::new();
                for stage in 0..4 {
                    let mut transforms = Vec::new();
                    if stage == 0 && affine_valid {
                        let Some(affine) = homography(
                            [
                                [3.5, 3.5],
                                [nf - 3.5, 3.5],
                                [nf - 3.5, nf - 3.5],
                                [3.5, nf - 3.5],
                            ],
                            [[tl.x, tl.y], [tr.x, tr.y], br, [bl.x, bl.y]],
                        ) else {
                            continue 'versions;
                        };
                        transforms.push(affine);
                    }
                    if stage == 1 {
                        let fitted = finder_homography(tl, tr, bl, nf);
                        let fitted_valid = fitted.is_some_and(|t| {
                            [
                                (tl, [3.5, 3.5]),
                                (tr, [nf - 3.5, 3.5]),
                                (bl, [3.5, nf - 3.5]),
                            ]
                            .iter()
                            .all(|(_, [x, y])| {
                                let p = map(&t, *x, *y);
                                let px = map(&t, *x + 1., *y);
                                let py = map(&t, *x, *y + 1.);
                                finder_grid_valid(
                                    image,
                                    w,
                                    h,
                                    p,
                                    [px[0] - p[0], px[1] - p[1]],
                                    [py[0] - p[0], py[1] - p[1]],
                                )
                            })
                        });
                        any_valid |= fitted_valid;
                        if fitted_valid && let Some(t) = fitted {
                            transforms.push(t);
                        }
                    }
                    if stage == 2 {
                        let centered = component_affine(tl, tr, bl, nf).filter(|t| {
                            [[3.5, 3.5], [nf - 3.5, 3.5], [3.5, nf - 3.5]]
                                .iter()
                                .all(|&[x, y]| {
                                    finder_grid_valid(
                                        image,
                                        w,
                                        h,
                                        map(t, x, y),
                                        [t[0], t[3]],
                                        [t[1], t[4]],
                                    )
                                })
                        });
                        any_valid |= centered.is_some();
                        if let Some(t) = centered {
                            transforms.push(t);
                        }
                    }
                    if stage == 3 && !any_valid {
                        break;
                    }
                    if stage < 3 {
                        early.extend_from_slice(&transforms);
                    }
                    if stage == 3
                        && version > 1
                        && align_calls < policy.alignment_budget
                        && (policy.align_anyway || format_intact_under(image, [w, h], n, &early))
                    {
                        align_calls += 1;
                        let guess = [br[0] - 3. * (ex[0] + ey[0]), br[1] - 3. * (ex[1] + ey[1])];
                        for align in alignment(image, w, h, guess, ex, ey) {
                            if let Some(t) = homography(
                                [
                                    [3.5, 3.5],
                                    [nf - 3.5, 3.5],
                                    [nf - 6.5, nf - 6.5],
                                    [3.5, nf - 3.5],
                                ],
                                [[tl.x, tl.y], [tr.x, tr.y], align, [bl.x, bl.y]],
                            ) {
                                transforms.push(t);
                            }
                        }
                    }
                    for t in transforms {
                        let mut samples: Vec<Vec<bool>> = Vec::new();
                        for (offset_index, offset) in GRID_OFFSETS.into_iter().enumerate() {
                            attempts += 1;
                            if attempts > budget && budget < FULL_BUDGET {
                                // A bounded extra pass stops quietly.
                                return (results, false);
                            }
                            // A sheet of many symbols needs attempts for each of them:
                            // the full budget grows with every read.
                            let allowance = if starved { FOREGROUND_ALLOWANCE } else { 0 };
                            if attempts > budget + allowance + results.len() * ATTEMPTS_PER_READ {
                                if !starved
                                    && mode < STANDARD_MODES
                                    && foreground_follows
                                    && further_symbols_likely(
                                        results.len(),
                                        policy.sheet_reads,
                                        true,
                                        &finders,
                                    )
                                {
                                    starved = true;
                                    regions.limited = true;
                                    break 'triples;
                                }
                                partial::recover(
                                    image,
                                    w,
                                    h,
                                    &finders,
                                    &mut results,
                                    &mut used,
                                    regions,
                                );
                                for (previous_mode, previous_finders) in partial_modes {
                                    partial::recover(
                                        binary_images.get(previous_mode),
                                        w,
                                        h,
                                        &previous_finders,
                                        &mut results,
                                        &mut used,
                                        regions,
                                    );
                                }
                                return (results, true);
                            }
                            if curved_recovery
                                && stage == 0
                                && offset_index == 0
                                && n >= 25
                                && curved_attempts >= 24
                            {
                                curved_limited = true;
                            }
                            if curved_recovery
                                && stage == 0
                                && offset_index == 0
                                && n >= 25
                                && curved_attempts < 24
                            {
                                curved_attempts += 1;
                                if let Some(read) = curved::recover(image, w, h, n, &t) {
                                    used.extend(finder_triple.iter().map(|p| (*p).clone()));
                                    results.push(Detection {
                                        assembled_rows: false,
                                        bytes: Some(read.bytes),
                                        structured_append: read.structured_append,
                                        reader_initialization: false,
                                        linked: false,
                                        addon: None,
                                        codabar_start_stop: None,
                                        format: "QRCode".into(),
                                        text: read.text,
                                        polygon: [[0., 0.], [nf, 0.], [nf, nf], [0., nf]]
                                            .map(|[x, y]| map(&t, x, y)),
                                        support: tl.support.min(tr.support).min(bl.support),
                                        error: crate::numeric::usize_f32(read.corrected),
                                        gs1: read.gs1,
                                    });
                                    break 'versions;
                                }
                            }
                            if !qr::plausible_image_header(n, |x, y| {
                                let p = map(
                                    &t,
                                    crate::numeric::usize_f32(x) + 0.5 + offset,
                                    crate::numeric::usize_f32(y) + 0.5 + offset,
                                );
                                let xx = crate::numeric::f32_isize(p[0].floor());
                                let yy = crate::numeric::f32_isize(p[1].floor());
                                (xx >= 0
                                    && yy >= 0
                                    && xx < (w).cast_signed()
                                    && yy < (h).cast_signed())
                                .then(|| image[(yy).cast_unsigned() * w + (xx).cast_unsigned()])
                            }) {
                                // A header rejection samples a few dozen modules. Once a
                                // symbol is read it costs a quarter attempt, so the false
                                // triples between the symbols of a dense sheet do not
                                // exhaust patience; frames without a read keep the budget.
                                header_rejects += usize::from(!results.is_empty());
                                if !header_rejects.is_multiple_of(4) {
                                    attempts -= 1;
                                }
                                continue;
                            }
                            if offset_index == 0 {
                                grid_seed = Some(t);
                            }
                            let Some(matrix) = sample(image, w, h, n, &t, offset) else {
                                continue;
                            };
                            for mirror in [false, true] {
                                let matrix = transpose_if_mirrored(&matrix, n, mirror);
                                if let Some(read) = qr::decode_matrix(&matrix, n) {
                                    used.extend(finder_triple.iter().map(|p| (*p).clone()));
                                    results.push(Detection {
                                        assembled_rows: false,
                                        bytes: Some(read.bytes),
                                        structured_append: read.structured_append,
                                        reader_initialization: false,
                                        linked: false,
                                        addon: None,
                                        codabar_start_stop: None,
                                        format: "QRCode".into(),
                                        text: read.text,
                                        polygon: [[0., 0.], [nf, 0.], [nf, nf], [0., nf]]
                                            .map(|[x, y]| map(&t, x, y)),
                                        support: tl.support.min(tr.support).min(bl.support),
                                        error: crate::numeric::usize_f32(read.corrected),
                                        gs1: read.gs1,
                                    });
                                    break 'versions;
                                }
                                if let Some(score) = qr::localization_score(&matrix, n) {
                                    regions.add(
                                        "QRCode",
                                        [[0., 0.], [nf, 0.], [nf, nf], [0., nf]]
                                            .map(|[x, y]| map(&t, x, y)),
                                        score,
                                        tl.support.min(tr.support).min(bl.support),
                                    );
                                } else if policy.evidence_symbols.qr && !regions.near_qr {
                                    regions.near_qr = qr::format_copies_agree(&matrix, n);
                                }
                            }
                            if keep_samples {
                                samples.push(matrix);
                            }
                        }
                        // Modules on which the offset samplings disagree are
                        // uncertain; their codewords become erasures.
                        if policy.offset_erasures && samples.len() >= 2 {
                            let majority: Vec<bool> = (0..n * n)
                                .map(|i| {
                                    samples.iter().filter(|m| m[i]).count() * 2 > samples.len()
                                })
                                .collect();
                            let uncertain: Vec<bool> = (0..n * n)
                                .map(|i| samples.iter().any(|m| m[i] != samples[0][i]))
                                .collect();
                            // Without uncertain modules this repeats the hard decode.
                            let mirrors: &[bool] = if uncertain.contains(&true) {
                                &[false, true]
                            } else {
                                &[]
                            };
                            for &mirror in mirrors {
                                if let Some(read) = qr::decode_matrix_soft(
                                    &transpose_if_mirrored(&majority, n, mirror),
                                    n,
                                    &transpose_if_mirrored(&uncertain, n, mirror),
                                ) {
                                    used.extend(finder_triple.iter().map(|p| (*p).clone()));
                                    results.push(Detection {
                                        assembled_rows: false,
                                        bytes: Some(read.bytes),
                                        structured_append: read.structured_append,
                                        reader_initialization: false,
                                        linked: false,
                                        addon: None,
                                        codabar_start_stop: None,
                                        format: "QRCode".into(),
                                        text: read.text,
                                        polygon: [[0., 0.], [nf, 0.], [nf, nf], [0., nf]]
                                            .map(|[x, y]| map(&t, x, y)),
                                        support: tl.support.min(tr.support).min(bl.support),
                                        error: crate::numeric::usize_f32(read.corrected),
                                        gs1: read.gs1,
                                    });
                                    break 'versions;
                                }
                            }
                        }
                        if policy.gray != GrayRetry::Off
                            && !samples.is_empty()
                            && (policy.gray != GrayRetry::Intact
                                || qr::format_intact(n, |x, y| Some(samples[0][y * n + x])))
                            && let Some(read) = gray_decode(
                                gray,
                                [w, h],
                                n,
                                &t,
                                &samples[0],
                                policy.gray == GrayRetry::Erasures,
                            )
                        {
                            used.extend(finder_triple.iter().map(|p| (*p).clone()));
                            results.push(Detection {
                                assembled_rows: false,
                                bytes: Some(read.bytes),
                                structured_append: read.structured_append,
                                reader_initialization: false,
                                linked: false,
                                addon: None,
                                codabar_start_stop: None,
                                format: "QRCode".into(),
                                text: read.text,
                                polygon: [[0., 0.], [nf, 0.], [nf, nf], [0., nf]]
                                    .map(|[x, y]| map(&t, x, y)),
                                support: tl.support.min(tr.support).min(bl.support),
                                error: crate::numeric::usize_f32(read.corrected),
                                gs1: read.gs1,
                            });
                            break 'versions;
                        }
                    }
                }
                if triple_seed.is_none() {
                    triple_seed = grid_seed.map(|t| (version.cast_unsigned(), t));
                }
            }
            // A large candidate whose header passed but no version decoded is
            // sampled once more cell by cell, at the version its own version
            // information gives.
            if results.len() == reads_before
                && grid_calls < grid_budget
                && let Some((candidate, t)) = triple_seed
                && let Some(version) = grid::read_version(image, [w, h], candidate, &t)
                    .or((candidate >= grid::MIN_VERSION).then_some(candidate))
            {
                grid_calls += 1;
                if let Some((read, polygon)) = grid::recover(image, [w, h], candidate, version, &t)
                {
                    used.extend(finder_triple.iter().map(|p| (*p).clone()));
                    results.push(Detection {
                        assembled_rows: false,
                        bytes: Some(read.bytes),
                        structured_append: read.structured_append,
                        reader_initialization: false,
                        linked: false,
                        addon: None,
                        codabar_start_stop: None,
                        format: "QRCode".into(),
                        text: read.text,
                        polygon,
                        support: tl.support.min(tr.support).min(bl.support),
                        error: crate::numeric::usize_f32(read.corrected),
                        gs1: read.gs1,
                    });
                }
            }
        }
        if symbols.micro {
            micro_limited |= micro::recover(
                image,
                gray,
                w,
                h,
                &finders,
                &mut results,
                &mut used,
                &mut micro_budget,
                regions,
            );
        }
        partial_modes.push((mode, finders));
    }
    let mut limited = single_limited || curved_limited || starved || micro_limited;
    if !symbols.qr {
        partial_modes.clear();
    }
    for (mode, finders) in partial_modes {
        limited |= partial::recover(
            binary_images.get(mode),
            w,
            h,
            &finders,
            &mut results,
            &mut used,
            regions,
        );
    }
    (results, limited)
}

#[cfg(test)]
mod triple_tests {
    use super::{FALLBACK_TRIPLES, Finder, local_triples};
    fn row(count: u8) -> Vec<Finder> {
        (0..count)
            .map(|i| Finder {
                x: 40. * f32::from(i),
                y: 0.,
                module: 4.,
                support: 3,
                quad: None,
            })
            .collect()
    }
    #[test]
    fn the_exhaustive_fallback_is_bounded() {
        // 16 finders: all 560 triples are tried, each once.
        let mut all: Vec<_> = local_triples(&row(16)).collect();
        assert_eq!(all.len(), 560);
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 560);
        // 80 finders have 82,160 triples: the ranked ones and a bounded fallback
        // that starts with the strongest finders.
        let finders = row(80);
        let all: Vec<_> = local_triples(&finders).collect();
        let ranked = all.len() - FALLBACK_TRIPLES;
        assert!((220..6000).contains(&ranked));
        assert_eq!(all[ranked][..2], [0, 1]);
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
    }
}

#[cfg(test)]
mod corner_tests {
    use super::{Finder, top_left};
    fn finder(x: f32, y: f32, quad: [[f32; 2]; 4]) -> Finder {
        Finder {
            x,
            y,
            module: 6.,
            support: 3,
            quad: Some(quad),
        }
    }
    #[test]
    fn foreshortened_triples_take_the_corner_their_axes_name() {
        // Finders of a version 2 symbol seen at a steep angle: the side from the
        // top-left finder to the bottom-left one is the longest of the triple.
        let a = finder(
            436.,
            341.,
            [[429., 337.], [437., 329.], [442., 347.], [436., 354.]],
        );
        let b = finder(
            487.,
            282.,
            [[488., 268.], [496., 287.], [485., 296.], [479., 280.]],
        );
        let c = finder(
            533.,
            400.,
            [[523., 394.], [535., 386.], [542., 406.], [530., 413.]],
        );
        assert_eq!(top_left([&a, &b, &c], 0), 1);
    }
    #[test]
    fn squashed_small_triples_keep_their_corner() {
        // A version 1 symbol of 2-pixel modules squashed to 0.4 along y, its finder
        // squares 6 by 2.4 pixels with one vertex of the top-left square off by a
        // pixel. Averaged over opposite edges its axes still point at both other
        // finders; one of its edges alone would not, and the bottom-left finder,
        // whose diagonal neighbor lies near its long axis, would take the corner.
        let quad = |x: f32, y: f32, jitter: f32| {
            [
                [x - 3. + jitter, y - 1.2],
                [x + 3., y - 1.2],
                [x + 3., y + 1.2],
                [x - 3., y + 1.2 - jitter],
            ]
        };
        let tl = finder(100., 100., quad(100., 100., 1.));
        let tr = finder(128., 100., quad(128., 100., 0.));
        let bl = finder(100., 111.2, quad(100., 111.2, 0.));
        let longest = 0;
        assert_eq!(top_left([&tl, &tr, &bl], longest), longest);
    }

    /// A finder at `(x, y)` whose central square is turned by `degrees`.
    fn turned(x: f32, y: f32, degrees: f32) -> Finder {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let corner =
            |[u, v]: [f32; 2]| [x + 9. * (u * cos - v * sin), y + 9. * (u * sin + v * cos)];
        finder(
            x,
            y,
            [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(corner),
        )
    }

    #[test]
    fn another_corner_needs_a_margin() {
        // The corner opposite the longest side aligns to 0.85 (its square turned by
        // 31.8 degrees); the top-right finder's 0.92 is not 0.1 better.
        let tl = turned(0., 0., 31.8);
        let tr = turned(100., 0., 22.5);
        let bl = turned(0., 100., 0.);
        assert_eq!(top_left([&tl, &tr, &bl], 0), 0);
    }

    #[test]
    fn both_directions_need_their_own_axis() {
        // The bottom-left finder sees the other two 45 degrees apart, both within
        // 22.5 degrees of one of its axes and far from the other: no corner.
        let tl = turned(0., 0., 45.);
        let tr = turned(100., 0., 0.);
        let bl = turned(0., 100., -67.5);
        assert_eq!(top_left([&tl, &tr, &bl], 0), 0);
    }

    #[test]
    fn square_triples_keep_the_corner_opposite_the_longest_side() {
        let square = |x: f32, y: f32| {
            finder(
                x,
                y,
                [
                    [x - 9., y - 9.],
                    [x + 9., y - 9.],
                    [x + 9., y + 9.],
                    [x - 9., y + 9.],
                ],
            )
        };
        let (tl, tr, bl) = (square(100., 100.), square(300., 100.), square(100., 300.));
        assert_eq!(top_left([&tl, &tr, &bl], 0), 0);
        // Without central squares the longest side decides.
        let bare = Finder {
            quad: None,
            ..tl.clone()
        };
        assert_eq!(top_left([&bare, &tr, &bl], 0), 0);
    }
}
#[cfg(test)]
mod gray_decode_tests {
    use super::gray_decode;

    #[test]
    fn module_space_thresholds_read_a_symbol_under_an_illumination_gradient() {
        // Version 1-M "TAPIRSCAN" under a strong illumination gradient.
        let rows = [
            "111111101101001111111",
            "100000101100001000001",
            "101110100011001011101",
            "101110101110101011101",
            "101110100001001011101",
            "100000100111101000001",
            "111111101010101111111",
            "000000001111100000000",
            "101101110111101001011",
            "000001001001111100011",
            "011110110111000001001",
            "100011010001001011111",
            "001100100010100100000",
            "000000001101001010111",
            "111111101111100101101",
            "100000101010000110100",
            "101110100010111000111",
            "101110101101001101010",
            "101110101000101100000",
            "100000100110010100100",
            "111111101000010011010",
        ];
        let n = 21;
        let bits: Vec<bool> = rows
            .iter()
            .flat_map(|r| r.bytes().map(|b| b == b'1'))
            .collect();
        let (scale, margin) = (6, 4);
        let w = (n + 2 * margin) * scale;
        let gray: Vec<u8> = (0..w * w)
            .map(|i| {
                let (x, y) = (i % w / scale, i / w / scale);
                let dark = x >= margin
                    && y >= margin
                    && x < n + margin
                    && y < n + margin
                    && bits[(y - margin) * n + x - margin];
                // Illumination falls from full on the right to a fifth on the left.
                let value: usize = if dark { 40 } else { 220 };
                let light = 20 + 80 * (i % w) / w;
                u8::try_from(value * light / 100).unwrap()
            })
            .collect();
        let offset = crate::numeric::usize_f32(margin * scale);
        let step = crate::numeric::usize_f32(scale);
        let t = [step, 0., offset, 0., step, offset, 0., 0.];
        // A single global cut turns the dim light modules dark.
        let global: Vec<bool> = (0..n * n)
            .map(|i| gray[((i / n + margin) * scale + 3) * w + (i % n + margin) * scale + 3] < 128)
            .collect();
        assert!(crate::qr::decode_matrix(&global, n).is_none());
        // A light-on-dark symbol: the inverted threshold image marks its light
        // modules, and the polarity check follows that.
        let inverted_gray: Vec<u8> = gray.iter().map(|v| 255 - v).collect();
        let mirrored_gray: Vec<u8> = (0..w * w).map(|i| gray[(i % w) * w + i / w]).collect();
        let mirrored_bits: Vec<bool> = (0..n * n).map(|i| bits[(i % n) * n + i / n]).collect();
        for erasures in [false, true] {
            assert_eq!(
                gray_decode(&gray, [w, w], n, &t, &bits, erasures).map(|r| r.text),
                Some("TAPIRSCAN".into())
            );
            assert_eq!(
                gray_decode(&inverted_gray, [w, w], n, &t, &bits, erasures).map(|r| r.text),
                Some("TAPIRSCAN".into())
            );
            assert_eq!(
                gray_decode(&mirrored_gray, [w, w], n, &t, &mirrored_bits, erasures)
                    .map(|r| r.text),
                Some("TAPIRSCAN".into())
            );
        }
    }
}

#[cfg(test)]
mod rolling_binarize_tests {
    use super::{binarize, binarize_hybrid};

    /// Per-pixel restatement: a pixel belongs to the last block covering it.
    fn hybrid_reference(gray: &[u8], w: usize, h: usize) -> Vec<bool> {
        let (columns, rows) = (w.div_ceil(8), h.div_ceil(8));
        let start = |block: usize, limit: usize| (block * 8).min(limit - 8);
        let block_of = |v: usize, count: usize, limit: usize| {
            (0..count).rev().find(|&b| start(b, limit) <= v).unwrap()
        };
        let mut black = vec![vec![0_u32; columns]; rows];
        for by in 0..rows {
            for bx in 0..columns {
                let pixels: Vec<u8> = (0..64)
                    .map(|i| gray[(start(by, h) + i / 8) * w + start(bx, w) + i % 8])
                    .collect();
                let (min, max) = (*pixels.iter().min().unwrap(), *pixels.iter().max().unwrap());
                let mut value = pixels.iter().map(|&p| u32::from(p)).sum::<u32>() / 64;
                if max - min <= 24 {
                    value = u32::from(min) / 2;
                    if by > 0 && bx > 0 {
                        let neighbors =
                            (black[by - 1][bx] + 2 * black[by][bx - 1] + black[by - 1][bx - 1]) / 4;
                        if u32::from(min) < neighbors {
                            value = neighbors;
                        }
                    }
                }
                black[by][bx] = value;
            }
        }
        (0..w * h)
            .map(|i| {
                let (bx, by) = (block_of(i % w, columns, w), block_of(i / w, rows, h));
                let (left, top) = (bx.clamp(2, columns - 3), by.clamp(2, rows - 3));
                let sum: u32 = (top - 2..=top + 2)
                    .flat_map(|y| (left - 2..=left + 2).map(move |x| (x, y)))
                    .map(|(x, y)| black[y][x])
                    .sum();
                u32::from(gray[i]) <= sum / 25
            })
            .collect()
    }

    #[test]
    fn hybrid_thresholds_match_the_per_pixel_reference() {
        let mut state = 0x2545_f491_u32;
        for (w, h) in [(40, 40), (41, 33), (39, 47), (57, 40), (64, 72), (101, 53)] {
            let gray: Vec<u8> = (0..w * h)
                .map(|i| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    // Flat patches and noisy patches exercise both block rules.
                    let flat = (i % w / 9 + i / w / 7) % 3 == 0;
                    if flat {
                        200
                    } else {
                        u8::try_from(state >> 24).unwrap()
                    }
                })
                .collect();
            assert_eq!(
                binarize_hybrid(&gray, w, h),
                hybrid_reference(&gray, w, h),
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn hybrid_thresholds_follow_a_shadow_edge() {
        // 5-pixel checker squares, so blocks contain module edges as in real
        // symbols; the left half lies in shadow, where dark is
        // 20 and light is 90, while the right half has 110 and 230. One global
        // cut cannot separate both halves.
        let (w, h) = (192, 96);
        let gray: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let dark = (x / 5 + y / 5) % 2 == 0;
                match (x < w / 2, dark) {
                    (true, true) => 20,
                    (true, false) => 90,
                    (false, true) => 110,
                    (false, false) => 230,
                }
            })
            .collect();
        let bits = binarize_hybrid(&gray, w, h);
        for (i, &bit) in bits.iter().enumerate() {
            let (x, y) = (i % w, i / w);
            // Block neighborhoods span 40 pixels; next to the edge they mix both sides.
            if x.abs_diff(w / 2) < 24 {
                continue;
            }
            assert_eq!(bit, (x / 5 + y / 5) % 2 == 0, "pixel {x},{y}");
        }
        assert!(
            binarize(&gray, w, h, false)
                .iter()
                .enumerate()
                .any(|(i, &bit)| { bit != ((i % w / 24 + i / w / 24) % 2 == 0) })
        );
        // Too small for 5x5 blocks: the local mean decides.
        let small = vec![128; 30 * 30];
        assert_eq!(
            binarize_hybrid(&small, 30, 30),
            binarize(&small, 30, 30, true)
        );
    }

    fn integral_reference(gray: &[u8], w: usize, h: usize) -> Vec<bool> {
        let mut sum = vec![0_u64; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0_u64;
            for x in 0..w {
                row += u64::from(gray[y * w + x]);
                sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
            }
        }
        let mut out = vec![false; w * h];
        for y in 0..h {
            let top = y.saturating_sub(16);
            let bottom = y.saturating_add(17).min(h);
            for x in 0..w {
                let left = x.saturating_sub(16);
                let right = x.saturating_add(17).min(w);
                let area = (bottom - top) * (right - left);
                let total = sum[bottom * (w + 1) + right] + sum[top * (w + 1) + left]
                    - sum[top * (w + 1) + right]
                    - sum[bottom * (w + 1) + left];
                out[y * w + x] = (u64::from(gray[y * w + x]) + 5) * (area as u64) < total;
            }
        }
        out
    }

    #[test]
    fn rolling_matches_integral_reference_at_edges_and_small_sizes() {
        let dimensions = [
            (1, 1),
            (1, 40),
            (40, 1),
            (2, 31),
            (31, 2),
            (17, 33),
            (33, 17),
            (64, 47),
            (257, 193),
            (1024, 513),
        ];
        let mut seed = 0x9e37_79b9_u32;
        for &(w, h) in &dimensions {
            let mut gray = vec![0_u8; w * h];
            for value in &mut gray {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *value = (seed >> 24) as u8;
            }
            assert_eq!(binarize(&gray, w, h, true), integral_reference(&gray, w, h));
        }
    }

    #[test]
    fn rolling_matches_uniform_extremes() {
        for &(w, h, value) in &[(1, 80, 0_u8), (80, 1, 255), (64, 64, 127), (64, 64, 255)] {
            let gray = vec![value; w * h];
            assert_eq!(binarize(&gray, w, h, true), integral_reference(&gray, w, h));
        }
    }
}

#[cfg(test)]
mod limit_tests {
    #[test]
    fn finder_limit_is_recorded_before_candidate_validation() {
        for count in [512, 513] {
            let width = 23 * 25;
            let height = 23 * 21;
            let mut bits = vec![false; width * height];
            for i in 0..count {
                let left = (i % 25) * 23 + 4;
                let top = (i / 25) * 23 + 4;
                for y in 0..14 {
                    for x in 0..14 {
                        let a = x / 2;
                        let b = y / 2;
                        bits[(top + y) * width + left + x] = a == 0
                            || a == 6
                            || b == 0
                            || b == 6
                            || ((2..=4).contains(&a) && (2..=4).contains(&b));
                    }
                }
            }
            let (finders, limited) = super::finders(&bits, width, height);
            assert_eq!(finders.len(), 512);
            assert_eq!(limited, count > 512);
        }
    }
}

#[cfg(test)]
fn alignment_reference(
    image: &[bool],
    w: usize,
    h: usize,
    guess: [f32; 2],
    ex: [f32; 2],
    ey: [f32; 2],
) -> Vec<[f32; 2]> {
    let module = f32::midpoint(ex[0].hypot(ex[1]), ey[0].hypot(ey[1]));
    let range = crate::numeric::f32_isize((module * 8.).ceil());
    let step = crate::numeric::f32_usize((module * 0.4).round().max(1.));
    let mut candidates = Vec::new();
    for dy in (-range..=range).step_by(step) {
        'locations: for dx in (-range..=range).step_by(step) {
            let center = [
                guess[0] + crate::numeric::isize_f32(dx),
                guess[1] + crate::numeric::isize_f32(dy),
            ];
            let mut e = 0;
            for y in -2i32..=2 {
                for x in -2i32..=2 {
                    let xx = crate::numeric::f32_isize(
                        (center[0]
                            + crate::numeric::f64_f32(f64::from(x)) * ex[0]
                            + crate::numeric::f64_f32(f64::from(y)) * ey[0])
                            .floor(),
                    );
                    let yy = crate::numeric::f32_isize(
                        (center[1]
                            + crate::numeric::f64_f32(f64::from(x)) * ex[1]
                            + crate::numeric::f64_f32(f64::from(y)) * ey[1])
                            .floor(),
                    );
                    let expect = x.abs().max(y.abs()) != 1;
                    if xx < 0
                        || yy < 0
                        || xx >= (w).cast_signed()
                        || yy >= (h).cast_signed()
                        || image[(yy).cast_unsigned() * w + (xx).cast_unsigned()] != expect
                    {
                        e += 1;
                        if e > 3 {
                            continue 'locations;
                        }
                    }
                }
            }
            if e <= 3 {
                let d = crate::numeric::isize_f32(dx * dx + dy * dy) / module.powi(2);
                candidates.push((
                    crate::numeric::f64_f32(f64::from(e)) * 3. + d * 0.04,
                    center,
                ));
            }
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<[f32; 2]> = Vec::new();
    for (_, p) in candidates {
        if out
            .iter()
            .all(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > module)
        {
            out.push(p);
        }
        if out.len() == 4 {
            break;
        }
    }
    out
}
#[cfg(test)]
mod alignment_cache_tests {
    #[test]
    fn sampling_tables_preserve_exact_ranked_centers() {
        let mut state = 0x1357_9bdf_u32;
        for kind in 0..240 {
            let bits: Vec<_> = (0..33 * 29)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    match kind {
                        0 => false,
                        1 => true,
                        _ => state & 1 != 0,
                    }
                })
                .collect();
            for (guess, ex, ey) in [
                ([16.5, 14.5], [1., 0.], [0., 1.]),
                ([2.5, 3.1], [2.1, 0.3], [-0.2, 1.7]),
                ([31.2, 27.8], [3.2, -0.5], [0.4, 2.8]),
            ] {
                assert_eq!(
                    super::alignment(&bits, 33, 29, guess, ex, ey),
                    super::alignment_reference(&bits, 33, 29, guess, ex, ey)
                );
            }
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "Test arithmetic on small pixel coordinates."
)]
mod finder_grid_tests {
    use super::finder_grid_valid;

    /// Cell-by-cell reference for the column-wise check.
    fn reference(
        image: &[bool],
        w: usize,
        h: usize,
        center: [f32; 2],
        ex: [f32; 2],
        ey: [f32; 2],
    ) -> bool {
        let mut errors = 0;
        for y in -3i32..=3 {
            for x in -3i32..=3 {
                let (fx, fy) = (x as f32, y as f32);
                let xx = (center[0] + fx * ex[0] + fy * ey[0]).floor() as isize;
                let yy = (center[1] + fx * ex[1] + fy * ey[1]).floor() as isize;
                let expected = x.abs().max(y.abs()) != 2;
                if xx < 0
                    || yy < 0
                    || xx >= w as isize
                    || yy >= h as isize
                    || image[yy as usize * w + xx as usize] != expected
                {
                    errors += 1;
                }
                if errors > 20 {
                    return false;
                }
            }
        }
        true
    }

    #[test]
    fn column_order_keeps_every_decision() {
        let (w, h) = (48, 40);
        let mut state = 0x2545_f491_u32;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1_u32 << 24) as f32
        };
        let mut valid = 0;
        for round in 0..6000 {
            // Mostly noise; every third image is a finder pattern at a random pose.
            let mut image: Vec<bool> = (0..w * h).map(|_| next() < 0.5).collect();
            let angle = next() * std::f32::consts::TAU;
            let module = 1. + next() * 2.;
            let ex = [angle.cos() * module, angle.sin() * module];
            let ey = [-ex[1] * (0.8 + next() * 0.4), ex[0] * (0.8 + next() * 0.4)];
            let center = [10. + next() * 28., 10. + next() * 20.];
            if round % 3 == 0 {
                for y in -3i32..=3 {
                    for x in -3i32..=3 {
                        let px = (center[0] + x as f32 * ex[0] + y as f32 * ey[0]).floor();
                        let py = (center[1] + x as f32 * ex[1] + y as f32 * ey[1]).floor();
                        if (0. ..w as f32).contains(&px) && (0. ..h as f32).contains(&py) {
                            image[py as usize * w + px as usize] = x.abs().max(y.abs()) != 2;
                        }
                    }
                }
            }
            let expected = reference(&image, w, h, center, ex, ey);
            valid += usize::from(expected);
            assert_eq!(finder_grid_valid(&image, w, h, center, ex, ey), expected);
        }
        assert!(valid > 500, "the test must exercise both outcomes");
    }
}

#[cfg(test)]
mod bounded_work_tests {
    use super::*;
    /// Whether a texture pixel is dark.
    type Texture = fn(usize, usize) -> bool;
    fn pattern(w: usize, h: usize, dark: impl Fn(usize, usize) -> bool) -> Vec<bool> {
        (0..w * h).map(|i| dark(i % w, i / w)).collect()
    }
    #[test]
    fn periodic_textures_spend_bounded_finder_work() {
        let (w, h) = (640, 360);
        // Without the check budget these read 2.2, 7.5 and 4.3 million pixels; the
        // diagonal stripes also check the directions of thousands of candidates.
        for (name, bits, limit) in [
            (
                "checkerboard",
                pattern(w, h, |x, y| (x / 2 + y / 2) % 2 == 0),
                6,
            ),
            (
                "diagonal stripes",
                pattern(w, h, |x, y| (x + y) / 3 % 2 == 0),
                20,
            ),
            ("vertical stripes", pattern(w, h, |x, _| x / 2 % 2 == 0), 8),
        ] {
            crate::take_finder_work();
            let (_, limited) = finders(&bits, w, h);
            let work = crate::take_finder_work();
            assert!(limited, "{name}: the check budget is exhausted");
            assert!(work < limit * w * h, "{name}: {work} pixel reads");
        }
    }
    /// Three finder patterns of 4-pixel modules with their top-left corners at
    /// `corners`, each with a 4-pixel light margin.
    fn draw_finders(bits: &mut [bool], w: usize, corners: &[[usize; 2]]) {
        for &[left, top] in corners {
            for y in 0..36_usize {
                for x in 0..36_usize {
                    let (mx, my) = ((x / 4).abs_diff(4_usize), (y / 4).abs_diff(4_usize));
                    let ring = mx.max(my);
                    bits[(top + y - 4) * w + left + x - 4] = ring != 2 && ring != 4;
                }
            }
        }
    }
    #[test]
    fn finders_right_of_and_inside_textures_are_checked() {
        let (w, h) = (640, 360);
        let corners = [[420_usize, 120_usize], [540, 120], [420, 240]];
        let quiet = |x: usize, y: usize| (400..600).contains(&x) && (100..300).contains(&y);
        let textures: [(&str, Texture); 3] = [
            ("checkerboard", |x, y| (x / 2 + y / 2) % 2 == 0),
            ("vertical stripes", |x, _| x / 2 % 2 == 0),
            ("diagonal stripes", |x, y| (x + y) / 3 % 2 == 0),
        ];
        for (name, texture) in textures {
            for (place, covered) in [
                // The texture fills every row left of the finders.
                ("right of", (|x, _| x < 400) as fn(usize, usize) -> bool),
                // The texture surrounds the finders' light box.
                ("inside", |_, _| true),
            ] {
                let mut bits = pattern(w, h, |x, y| covered(x, y) && !quiet(x, y) && texture(x, y));
                draw_finders(&mut bits, w, &corners);
                let (found, limited) = finders(&bits, w, h);
                assert!(limited, "{name}, {place}: the texture exhausts the checks");
                for [left, top] in corners {
                    let (cx, cy) = (
                        crate::numeric::usize_f32(left + 14),
                        crate::numeric::usize_f32(top + 14),
                    );
                    assert!(
                        found
                            .iter()
                            .any(|f| (f.x - cx).abs() < 2. && (f.y - cy).abs() < 2.),
                        "{name}, {place}: finder at {left},{top}"
                    );
                }
            }
        }
    }
    #[test]
    fn a_textured_band_leaves_checks_for_finders_below_it() {
        let (w, h) = (640, 360);
        let mut bits = pattern(w, h, |x, y| y < 120 && (x / 2 + y / 2) % 2 == 0);
        // Three finder patterns of 4-pixel modules at the bottom.
        for [left, top] in [[400_usize, 220_usize], [520, 220], [400, 320]] {
            for y in 0..28_usize {
                for x in 0..28_usize {
                    let ring = (x / 4).abs_diff(3_usize).max((y / 4).abs_diff(3_usize));
                    bits[(top + y) * w + left + x] = ring != 2;
                }
            }
        }
        let (found, limited) = finders(&bits, w, h);
        assert!(limited, "the checkerboard band exhausts the initial checks");
        for [left, top] in [[400_usize, 220_usize], [520, 220], [400, 320]] {
            let (cx, cy) = (
                crate::numeric::usize_f32(left + 14),
                crate::numeric::usize_f32(top + 14),
            );
            assert!(
                found
                    .iter()
                    .any(|f| (f.x - cx).abs() < 2. && (f.y - cy).abs() < 2.),
                "finder at {left},{top}"
            );
        }
    }
}
#[cfg(test)]
mod policy_tests {
    use super::Policy;

    /// Version 1-M "TAPIRSCAN".
    const TAPIRSCAN: [&str; 21] = [
        "111111101101001111111",
        "100000101100001000001",
        "101110100011001011101",
        "101110101110101011101",
        "101110100001001011101",
        "100000100111101000001",
        "111111101010101111111",
        "000000001111100000000",
        "101101110111101001011",
        "000001001001111100011",
        "011110110111000001001",
        "100011010001001011111",
        "001100100010100100000",
        "000000001101001010111",
        "111111101111100101101",
        "100000101010000110100",
        "101110100010111000111",
        "101110101101001101010",
        "101110101000101100000",
        "100000100110010100100",
        "111111101000010011010",
    ];

    /// `TAPIRSCAN` with 4-pixel modules and a 4-module quiet zone at `x0` in a
    /// `w`-pixel-wide gray frame, dark and light modules as given.
    fn draw_tapirscan(gray: &mut [u8], w: usize, x0: usize, [dark, light]: [u8; 2]) {
        for y in 0..29 {
            for x in 0..29 {
                let bit = (4..25).contains(&y)
                    && (4..25).contains(&x)
                    && TAPIRSCAN[y - 4].as_bytes()[x - 4] == b'1';
                for dy in 0..4 {
                    let start = (12 + 4 * y + dy) * w + x0 + 4 * x;
                    gray[start..start + 4].fill(if bit { dark } else { light });
                }
            }
        }
    }

    #[test]
    fn several_reads_get_medium_patience_in_every_mode() {
        // Low stops early after a single read only; a sheet of several symbols
        // gets Medium's patience, so Low does not read fewer of them.
        let medium = Policy::for_mode(1);
        for mode in 0..4 {
            let policy = Policy::for_mode(mode);
            assert!(policy.several_patience >= policy.patience, "mode {mode}");
            assert!(policy.several_patience >= medium.patience, "mode {mode}");
        }
        assert!(Policy::for_mode(0).patience < medium.patience);
    }

    #[test]
    fn settled_modes_still_read_a_symbol_in_shadow_but_not_one_inverted() {
        use super::{Pass, detect_with};
        use crate::{binarization::Images, regions::Regions};
        let (w, h) = (264, 140);
        let reads = |second: [u8; 2], mode: usize| {
            let mut gray = vec![200_u8; w * h];
            draw_tapirscan(&mut gray, w, 8, [30, 220]);
            draw_tapirscan(&mut gray, w, 136, second);
            let mut images = Images::new(&gray, w, h);
            let pass = Pass::effort(false, false);
            let found = detect_with(
                w,
                h,
                &mut Regions::default(),
                &mut images,
                Policy::for_mode(mode),
                pass,
            );
            found.0.len()
        };
        for mode in 0..4 {
            // The local threshold shows the shaded symbol's finders.
            assert_eq!(reads([40, 95], mode), 2, "shadow, mode {mode}");
            // Low and Medium leave a symbol of the other polarity beside a read one to High.
            assert_eq!(
                reads([220, 30], mode),
                if mode <= 1 { 1 } else { 2 },
                "inverted, mode {mode}"
            );
        }
    }

    #[test]
    fn low_retries_qr_and_micro_medium_micro_only_on_evidence() {
        use super::{Symbols, evidence_retry};
        use crate::{binarization::Images, regions::Regions};
        assert!(Policy::for_mode(0).evidence_budget > 0 && Policy::for_mode(0).evidence_symbols.qr);
        assert!(
            Policy::for_mode(1).evidence_budget > 0 && !Policy::for_mode(1).evidence_symbols.qr
        );
        for mode in 2..4 {
            assert_eq!(Policy::for_mode(mode).evidence_budget, 0, "mode {mode}");
        }
        // Version 1-M "TAPIRSCAN" with 4-pixel modules, which a retry reads.
        let rows = TAPIRSCAN;
        let (w, h) = (140, 140);
        let mut gray = vec![220_u8; w * h];
        for (y, row) in rows.iter().enumerate() {
            for (x, bit) in row.bytes().enumerate() {
                if bit == b'1' {
                    for dy in 0..4 {
                        let start = (28 + 4 * y + dy) * w + 28 + 4 * x;
                        gray[start..start + 4].fill(30);
                    }
                }
            }
        }
        let retry = |policy: Policy, regions: &Regions| {
            let mut reads = Vec::new();
            let mut images = Images::new(&gray, w, h);
            evidence_retry(
                &gray,
                [w, h],
                &mut reads,
                regions,
                &mut images,
                policy,
                Symbols::QR,
            );
            reads
        };
        let mut evidence = Regions {
            near_qr: true,
            ..Regions::default()
        };
        let reads = retry(Policy::for_mode(0), &evidence);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, "TAPIRSCAN");
        // No retry without evidence, after a work-limited pass, or for QR Code above Low.
        assert!(retry(Policy::for_mode(0), &Regions::default()).is_empty());
        evidence.limited = true;
        assert!(retry(Policy::for_mode(0), &evidence).is_empty());
        evidence.limited = false;
        assert!(retry(Policy::for_mode(1), &evidence).is_empty());
    }

    #[test]
    fn only_sheets_of_equal_finders_continue_after_one_read() {
        let finders = |modules: &[f32]| -> Vec<super::Finder> {
            modules
                .iter()
                .map(|&module| super::Finder {
                    x: 0.,
                    y: 0.,
                    module,
                    support: 2,
                    quad: None,
                })
                .collect()
        };
        // A crop of a sheet: 36 finders of 2-2.4 px modules and two outliers.
        let mut sheet: Vec<f32> = (0..36)
            .map(|i| 2. + 0.01 * f32::from(u8::try_from(i).unwrap()))
            .collect();
        sheet.extend([5., 9.]);
        let sheet = finders(&sheet);
        assert!(super::further_symbols_likely(1, 2, false, &sheet));
        assert!(super::further_symbols_likely(0, 2, true, &sheet));
        assert!(!super::further_symbols_likely(0, 2, false, &sheet));
        assert!(super::further_symbols_likely(3, 4, false, &sheet));
        // Texture or one symbol: finder sizes scattered over a decade.
        let scattered: Vec<f32> = (0..40).map(|i| 1.5_f32 * 1.06_f32.powi(i)).collect();
        let scattered = finders(&scattered);
        assert!(!super::further_symbols_likely(1, 2, false, &scattered));
        assert!(!super::further_symbols_likely(0, 2, true, &scattered));
        assert!(super::further_symbols_likely(2, 2, false, &scattered));
        // Low and Medium continue after two or three reads only on sheet-like finders.
        assert!(!super::further_symbols_likely(3, 4, false, &scattered));
        assert!(super::further_symbols_likely(4, 4, false, &scattered));
        // Too few finders for four symbols.
        assert!(!super::further_symbols_likely(
            1,
            2,
            false,
            &finders(&[2.; 9])
        ));
    }

    #[test]
    fn sheared_symbols_are_square_in_their_finder_axes() {
        use super::{Finder, local_shape_error};
        // Module axes of a symbol turned and squashed: x = (2, 1), y = (-0.6, 1.8) px.
        let (ux, uy) = ([2_f32, 1.], [-0.6_f32, 1.8]);
        let at = |mx: f32, my: f32| [mx * ux[0] + my * uy[0], mx * ux[1] + my * uy[1]];
        let finder = |mx: f32, my: f32| {
            let [x, y] = at(mx, my);
            let quad = [
                at(mx - 1.5, my - 1.5),
                at(mx + 1.5, my - 1.5),
                at(mx + 1.5, my + 1.5),
                at(mx - 1.5, my + 1.5),
            ]
            .map(|p| [p[0], p[1]]);
            Finder {
                x,
                y,
                module: 2.,
                support: 2,
                quad: Some(quad),
            }
        };
        let (tl, tr, bl) = (finder(3.5, 3.5), finder(17.5, 3.5), finder(3.5, 17.5));
        let (orthogonal, equal) = local_shape_error([&tl, &tr, &bl]).unwrap();
        assert!(orthogonal < 0.01 && equal < 0.01, "{orthogonal} {equal}");
        // An arm into the next symbol is twice as long in modules.
        let next = finder(3.5, 31.5);
        let (_, equal) = local_shape_error([&tl, &tr, &next]).unwrap();
        assert!(equal > 0.4, "{equal}");
    }
}

#[cfg(test)]
mod borrowed_transpose_tests {
    use super::transpose_if_mirrored;
    use std::borrow::Cow;

    #[test]
    fn normal_orientation_borrows_and_mirror_matches_coordinate_transpose() {
        for n in (0..=1).chain((21..=177).step_by(4)) {
            for pattern in 0..2 {
                let matrix: Vec<bool> = (0..n * n)
                    .map(|i| {
                        if pattern == 0 {
                            (i * 17 + i / 7) % 11 < 5
                        } else {
                            i % 13 == 2
                        }
                    })
                    .collect();
                let original = matrix.clone();
                let normal = transpose_if_mirrored(&matrix, n, false);
                assert!(matches!(normal, Cow::Borrowed(_)));
                assert_eq!(normal.as_ptr(), matrix.as_ptr());
                let mirrored = transpose_if_mirrored(&matrix, n, true);
                assert!(matches!(mirrored, Cow::Owned(_)));
                assert_eq!(mirrored.len(), matrix.len());
                for y in 0..n {
                    for x in 0..n {
                        assert_eq!(mirrored[y * n + x], matrix[x * n + y]);
                    }
                }
                assert_eq!(transpose_if_mirrored(&mirrored, n, true).as_ref(), matrix);
                assert_eq!(matrix, original);
            }
        }
        let short = [true, false, true];
        assert_eq!(transpose_if_mirrored(&short, 2, false).as_ref(), short);
        assert!(std::panic::catch_unwind(|| transpose_if_mirrored(&short, 2, true)).is_err());
        let padded = [true, false, true, true, false];
        assert_eq!(transpose_if_mirrored(&padded, 2, false).len(), 5);
        assert_eq!(
            transpose_if_mirrored(&padded, 2, true).as_ref(),
            [true, true, false, true]
        );
    }
}
