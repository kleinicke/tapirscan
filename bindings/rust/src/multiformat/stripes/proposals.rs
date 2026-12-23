//! Project grouped edges into ordered parent and band proposals.
use super::{Bounds, Edge, Frame, Proposal, edge_weight};
use super::{groups, groups::Groups, raster::Raster, refinement::refine_band_angle};
use crate::multiformat::numeric::{f64_f32, f64_isize, f64_usize, isize_f64, usize_f64};
#[derive(Default)]
pub(super) struct Fitted {
    pub proposals: Vec<Proposal>,
    pub bands: Vec<Proposal>,
    /// Bands of groups that are too tall for a symbol themselves.
    pub rescued_bands: Vec<Proposal>,
    pub extra_proposals: Vec<Proposal>,
    pub extra_bands: Vec<Proposal>,
    pub angle_bands: Vec<Proposal>,
}
pub(super) fn fit(raster: &Raster, groups: &Groups) -> Fitted {
    let mut fitted = Fitted::default();
    for (index, tiles) in groups.items.iter().take(128).enumerate() {
        fit_group(raster, tiles, index < groups.base_count, &mut fitted);
    }
    fitted
}

fn fit_group(raster: &Raster, tiles: &[usize], original: bool, fitted: &mut Fitted) {
    let tensor = groups::tensor(tiles, &raster.tiles);
    let edges = collect_edges(tiles, raster, Frame::new(tensor.angle()));
    if edges.len() < 80 {
        return;
    }
    let frame = Frame::new(projection_angle(&edges, tensor.angle(), raster));
    let mut bounds = frame.bounds(edges.iter().map(|edge| edge.at));
    let score = tensor.coherence().min(0.99);
    let (across, along) = (bounds.u1 - bounds.u0, bounds.v1 - bounds.v0);
    let valid = across >= 45. && along >= 7. && RATIOS.contains(&(across / along));
    let tall = original && across >= 45. && across / along < 0.65;
    if along >= 24. && (valid || tall) {
        append_bands(raster, &edges, frame, bounds, score, original, fitted);
    }
    // A rejected parent is never admitted merely because one band is useful.
    if valid {
        let margin = 1f64.min(along * 0.05);
        bounds.u0 -= 1.;
        bounds.u1 += 1.;
        bounds.v0 += margin;
        bounds.v1 -= margin;
        let proposals = if original {
            &mut fitted.proposals
        } else {
            &mut fitted.extra_proposals
        };
        let polygon = raster.outline(frame, bounds);
        proposals.push(Proposal { polygon, score });
    }
}

/// How often the length across the bars of a symbol holds their height.
pub(super) const RATIOS: std::ops::RangeInclusive<f64> = 0.65..=30.;

/// Add up to two parts of a group, along the stripes, that hold many more of its edges than
/// the rest.
fn append_bands(
    raster: &Raster,
    edges: &[Edge],
    frame: Frame,
    bounds: Bounds,
    score: f64,
    original: bool,
    fitted: &mut Fitted,
) {
    let along = bounds.v1 - bounds.v0;
    let tall = (bounds.u1 - bounds.u0) / along < 0.65;
    let density = band_density(edges, frame, bounds);
    let peak = density.iter().copied().fold(0f64, f64::max);
    let threshold = (peak * 0.55).max(12.);
    let (mut end, mut admitted) = (0, 0);
    for run in density.chunk_by(|&a, &b| (a < threshold) == (b < threshold)) {
        let (start, length) = (end, usize_f64(run.len()));
        end += run.len();
        if run[0] < threshold || length < 7. || length > along * 0.55 || admitted == 2 {
            continue;
        }
        let rows = bounds.v0 + usize_f64(start)..=bounds.v0 + usize_f64(end);
        let points = edges.iter().map(|edge| edge.at);
        let mut band = frame.bounds(points.filter(|&at| rows.contains(&frame.place(at)[1])));
        (band.v0, band.v1) = rows.into_inner();
        let across = band.u1 - band.u0;
        if across < 45. || tall && !RATIOS.contains(&(across / (band.v1 - band.v0))) {
            continue;
        }
        band.u0 -= 1.;
        band.u1 += 1.;
        let bands = if tall {
            &mut fitted.rescued_bands
        } else if original {
            &mut fitted.bands
        } else {
            &mut fitted.extra_bands
        };
        let polygon = raster.outline(frame, band);
        bands.push(Proposal { polygon, score });
        if original && fitted.bands.len() + fitted.rescued_bands.len() <= 8 {
            let refined = refine_band_angle(raster, edges, frame, band);
            fitted.angle_bands.extend(refined);
        }
        admitted += 1;
    }
}

fn collect_edges(tiles: &[usize], raster: &Raster, frame: Frame) -> Vec<Edge> {
    let (width, height, tw) = (raster.width, raster.height, raster.tiles_across());
    let mut edges = Vec::new();
    for &k in tiles {
        let (tx, ty) = (k % tw, k / tw);
        for y in (ty * 8).max(1)..((ty + 1) * 8).min(height - 1) {
            for x in (tx * 8).max(1)..((tx + 1) * 8).min(width - 1) {
                let i = y * width + x;
                let (dx, dy) = (f64::from(raster.gx[i]), f64::from(raster.gy[i]));
                if let Some(weight) = edge_weight(dx, dy, frame) {
                    let at = [usize_f64(x) + 0.5, usize_f64(y) + 0.5];
                    edges.push(Edge { at, weight });
                }
            }
        }
    }
    edges
}
/// The angle near `initial` whose projection gathers the edges best, of 21 half-degree steps.
/// They are evaluated in one pass over the edges.
pub(super) fn projection_angle(edges: &[Edge], initial: f64, raster: &Raster) -> f64 {
    let offset = usize_f64(raster.width).hypot(usize_f64(raster.height));
    let len = f64_usize((offset * 4.).ceil()) + 8;
    let mut best = f64::NEG_INFINITY;
    let mut angle = initial;
    let frames: Vec<Frame> = (-10..=10)
        .map(|step| Frame::new(initial + f64::from(step) * std::f64::consts::PI / 360.))
        .collect();
    let mut bins = vec![0f32; len * frames.len()];
    let mut bounds = vec![(len, 0usize); frames.len()];
    for e in edges {
        for ((row, (lo, hi)), frame) in bins.chunks_exact_mut(len).zip(&mut bounds).zip(&frames) {
            let p = (frame.place(e.at)[0] + offset) * 2.;
            let neighbor_bounds = f64_isize(p.floor());
            let f = p - isize_f64(neighbor_bounds);
            if neighbor_bounds >= 0 && (neighbor_bounds.cast_unsigned() + 1) < len {
                let b = neighbor_bounds.cast_unsigned();
                *lo = (*lo).min(b);
                *hi = (*hi).max(b + 2);
                row[b] = f64_f32(f64::from(row[b]) + e.weight * (1. - f));
                row[b + 1] = f64_f32(f64::from(row[b + 1]) + e.weight * f);
            }
        }
    }
    for ((row, &(lo, hi)), frame) in bins.chunks_exact(len).zip(&bounds).zip(&frames) {
        let mut score = 0.;
        for &value in &row[lo..hi.max(lo)] {
            score += f64::from(value) * f64::from(value);
        }
        if score > best {
            best = score;
            angle = frame.angle;
        }
    }
    angle
}

fn band_density(edges: &[Edge], frame: Frame, bounds: Bounds) -> Vec<f64> {
    let bin_count = f64_usize((bounds.v1 - bounds.v0).ceil()) + 1;
    let mut density = vec![0usize; bin_count];
    for edge in edges {
        let v = f64_usize((frame.place(edge.at)[1] - bounds.v0).floor());
        if v < bin_count {
            density[v] += 1;
        }
    }
    let smooth = |i: usize| {
        let near = &density[i.saturating_sub(2)..(i + 3).min(bin_count)];
        usize_f64(near.iter().sum::<usize>()) / usize_f64(near.len())
    };
    (0..bin_count).map(smooth).collect()
}
