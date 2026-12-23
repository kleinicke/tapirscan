//! Project grouped edges into ordered parent and band proposals.
use super::{Edge, ImageView, Proposal, edge_weight, tensor_magnitude};
use super::{groups::Groups, raster::Raster, refinement::refine_band_angle};
#[derive(Default)]
pub(super) struct Fitted {
    pub proposals: Vec<Proposal>,
    pub extra_proposals: Vec<Proposal>,
    pub extra_bands: Vec<Proposal>,
    pub angle_bands: Vec<Proposal>,
    pub rescued_bands: Vec<Proposal>,
    pub band_refined: usize,
    pub band_unexamined: usize,
}
pub(super) fn fit(im: ImageView<'_>, raster: &Raster, groups: &Groups) -> Fitted {
    let mut fitted = Fitted::default();
    let mut bands = Vec::new();
    for (index, queue) in groups.items.iter().take(128).enumerate() {
        fit_group(
            im,
            raster,
            (index, groups.base_count),
            queue,
            &mut fitted,
            &mut bands,
        );
    }
    fitted.proposals.extend(bands);
    fitted
}

fn fit_group(
    im: ImageView<'_>,
    raster: &Raster,
    (group_index, base_count): (usize, usize),
    queue: &[usize],
    fitted: &mut Fitted,
    bands: &mut Vec<Proposal>,
) {
    let (working_width, working_height) = (raster.width, raster.height);
    let tiles = &raster.tiles;
    let (mut xx, mut xy, mut yy) = (0., 0., 0.);
    for &k in queue {
        xx += tiles[k].xx;
        xy += tiles[k].xy;
        yy += tiles[k].yy;
    }
    let mut angle = 0.5 * (2. * xy).atan2(xx - yy);
    let edges = collect_edges(queue, raster, angle);
    if edges.len() < 80 {
        return;
    }
    angle = projection_angle(&edges, angle, working_width, working_height);
    let (cos_angle, sin_angle) = (angle.cos(), angle.sin());
    let [mut u0, mut u1, mut v0, mut v1] = projected_bounds(&edges, cos_angle, sin_angle);
    let (across, along) = (u1 - u0, v1 - v0);
    let valid_parent = across >= 45. && along >= 7. && (0.65..=30.).contains(&(across / along));
    let rescue_tall =
        group_index < base_count && across >= 45. && along >= 24. && across / along < 0.65;
    if !valid_parent && !rescue_tall {
        return;
    }

    if along >= 24. {
        append_bands(
            &Projection {
                im,
                raster,
                edges: &edges,
                angle,
                cos_angle,
                sin_angle,
                along,
                v0,
                score: 0.99f64.min(tensor_magnitude(xx, xy, yy) / (xx + yy + 1.)),
                original: group_index < base_count,
                rescue_tall,
            },
            fitted,
            bands,
        );
    }

    // A rejected parent is never admitted merely because one band is useful.
    if !valid_parent {
        return;
    }
    u0 -= 1.;
    u1 += 1.;
    v0 += 1f64.min(along * 0.05);
    v1 -= 1f64.min(along * 0.05);
    let point = |u: f64, v: f64| {
        [
            (u * cos_angle - v * sin_angle) * crate::numeric::usize_f64(im.width)
                / crate::numeric::usize_f64(working_width),
            (u * sin_angle + v * cos_angle) * crate::numeric::usize_f64(im.height)
                / crate::numeric::usize_f64(working_height),
        ]
    };

    (if group_index < base_count {
        &mut fitted.proposals
    } else {
        &mut fitted.extra_proposals
    })
    .push(Proposal {
        polygon: [point(u0, v0), point(u1, v0), point(u1, v1), point(u0, v1)],
        score: 0.99f64.min(tensor_magnitude(xx, xy, yy) / (xx + yy + 1.)),
    });
}
struct Projection<'a> {
    im: ImageView<'a>,
    raster: &'a Raster,
    edges: &'a [Edge],
    angle: f64,
    cos_angle: f64,
    sin_angle: f64,
    along: f64,
    v0: f64,
    score: f64,
    original: bool,
    rescue_tall: bool,
}
fn append_bands(projection: &Projection<'_>, fitted: &mut Fitted, bands: &mut Vec<Proposal>) {
    let Projection {
        im,
        raster,
        edges,
        angle,
        cos_angle,
        sin_angle,
        along,
        v0,
        score,
        original,
        rescue_tall,
    } = *projection;
    let (working_width, working_height) = (raster.width, raster.height);
    let (gx, gy) = (&raster.gx, &raster.gy);

    let smooth = band_density(edges, sin_angle, cos_angle, v0, along);
    let bin_count = smooth.len();
    let peak = smooth.iter().copied().fold(0f64, f64::max);

    let threshold = (peak * 0.55).max(12.);

    let mut start = 0;
    let mut admitted = 0;
    while start < bin_count && admitted < 2 {
        if smooth[start] < threshold {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < bin_count && smooth[end] >= threshold {
            end += 1;
        }
        if end - start >= 7 && crate::numeric::usize_f64(end - start) <= along * 0.55 {
            let (bv0, bv1) = (
                v0 + crate::numeric::usize_f64(start),
                v0 + crate::numeric::usize_f64(end),
            );
            let (mut bu0, mut bu1) = (f64::INFINITY, f64::NEG_INFINITY);
            for e in edges {
                let v = -e.x * sin_angle + e.y * cos_angle;
                if v >= bv0 && v <= bv1 {
                    let u = e.x * cos_angle + e.y * sin_angle;
                    bu0 = bu0.min(u);
                    bu1 = bu1.max(u);
                }
            }
            let band_ratio = (bu1 - bu0) / (bv1 - bv0);
            if bu1 - bu0 >= 45. && (!rescue_tall || (0.65..=30.).contains(&band_ratio)) {
                let point = |u: f64, v: f64| {
                    [
                        (u * cos_angle - v * sin_angle) * crate::numeric::usize_f64(im.width)
                            / crate::numeric::usize_f64(working_width),
                        (u * sin_angle + v * cos_angle) * crate::numeric::usize_f64(im.height)
                            / crate::numeric::usize_f64(working_height),
                    ]
                };
                (if rescue_tall {
                    &mut fitted.rescued_bands
                } else if original {
                    &mut *bands
                } else {
                    &mut fitted.extra_bands
                })
                .push(Proposal {
                    polygon: [
                        point(bu0 - 1., bv0),
                        point(bu1 + 1., bv0),
                        point(bu1 + 1., bv1),
                        point(bu0 - 1., bv1),
                    ],
                    score,
                });
                if original {
                    if fitted.band_refined < 8 {
                        fitted.band_refined += 1;
                        if let Some(p) = refine_band_angle(
                            edges,
                            gx,
                            gy,
                            working_width,
                            angle,
                            [bu0, bu1, bv0, bv1],
                            crate::numeric::usize_f64(im.width)
                                / crate::numeric::usize_f64(working_width),
                            crate::numeric::usize_f64(im.height)
                                / crate::numeric::usize_f64(working_height),
                        ) {
                            fitted.angle_bands.push(p);
                        }
                    } else {
                        fitted.band_unexamined += 1;
                    }
                }
                admitted += 1;
            }
        }
        start = end;
    }
}

fn collect_edges(queue: &[usize], raster: &Raster, angle: f64) -> Vec<Edge> {
    let (width, height, tw) = (raster.width, raster.height, raster.width.div_ceil(8));
    let (ax, ay) = (angle.cos(), angle.sin());
    let mut edges = Vec::new();
    for &k in queue {
        let (tx, ty) = (k % tw, k / tw);
        for y in (ty * 8).max(1)..((ty + 1) * 8).min(height - 1) {
            let mut visit = |x: usize| {
                let i = y * width + x;
                if let Some(weight) =
                    edge_weight(f64::from(raster.gx[i]), f64::from(raster.gy[i]), ax, ay)
                {
                    edges.push(Edge {
                        x: crate::numeric::usize_f64(x) + 0.5,
                        y: crate::numeric::usize_f64(y) + 0.5,
                        weight,
                    });
                }
            };
            for x in (tx * 8).max(1)..((tx + 1) * 8).min(width - 1) {
                visit(x);
            }
        }
    }
    edges
}
fn projection_angle(
    edges: &[Edge],
    initial: f64,
    working_width: usize,
    working_height: usize,
) -> f64 {
    let offset =
        crate::numeric::usize_f64(working_width).hypot(crate::numeric::usize_f64(working_height));
    let mut bins = vec![0f32; crate::numeric::f64_usize((offset * 4.).ceil()) + 8];
    exhaustive_angle(edges, initial, offset, &mut bins)
}

/// Evaluate all 21 half-degree angles in one pass over the edges. Each angle keeps its own
/// bins and the edge order of per-angle loops, so scores match a loop per angle bit for bit.
fn exhaustive_angle(edges: &[Edge], initial: f64, offset: f64, bins: &mut Vec<f32>) -> f64 {
    let mut best = f64::NEG_INFINITY;
    let mut angle = initial;
    let len = bins.len();
    let trig: Vec<(f64, f64, f64)> = (-10..=10)
        .map(|step| {
            let a = initial + f64::from(step) * std::f64::consts::PI / 360.;
            (a, a.cos(), a.sin())
        })
        .collect();
    bins.resize(len * trig.len(), 0.);
    let mut bounds = vec![(len, 0usize); trig.len()];
    for e in edges {
        for ((row, (lo, hi)), &(_, cos_angle, sin_angle)) in
            bins.chunks_exact_mut(len).zip(&mut bounds).zip(&trig)
        {
            let p = (e.x * cos_angle + e.y * sin_angle + offset) * 2.;
            let neighbor_bounds = crate::numeric::f64_isize(p.floor());
            let f = p - crate::numeric::isize_f64(neighbor_bounds);
            if neighbor_bounds >= 0 && (neighbor_bounds.cast_unsigned() + 1) < len {
                let b = neighbor_bounds.cast_unsigned();
                *lo = (*lo).min(b);
                *hi = (*hi).max(b + 2);
                row[b] = crate::numeric::f64_f32(f64::from(row[b]) + e.weight * (1. - f));
                row[b + 1] = crate::numeric::f64_f32(f64::from(row[b + 1]) + e.weight * f);
            }
        }
    }
    for ((row, &(lo, hi)), &(a, _, _)) in bins.chunks_exact(len).zip(&bounds).zip(&trig) {
        let mut score = 0.;
        for &value in &row[lo..hi.max(lo)] {
            score += f64::from(value) * f64::from(value);
        }
        if score > best {
            best = score;
            angle = a;
        }
    }
    angle
}

fn projected_bounds(edges: &[Edge], cos_angle: f64, sin_angle: f64) -> [f64; 4] {
    let (mut u0, mut u1, mut v0, mut v1) = (
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    );
    for e in edges {
        let (u, v) = (
            e.x * cos_angle + e.y * sin_angle,
            -e.x * sin_angle + e.y * cos_angle,
        );
        u0 = u0.min(u);
        u1 = u1.max(u);
        v0 = v0.min(v);
        v1 = v1.max(v);
    }
    [u0, u1, v0, v1]
}

fn band_density(edges: &[Edge], sin_angle: f64, cos_angle: f64, v0: f64, along: f64) -> Vec<f64> {
    let bin_count = crate::numeric::f64_usize(along.ceil()) + 1;

    let mut density = vec![0usize; bin_count];

    for e in edges {
        let v = crate::numeric::f64_usize((-e.x * sin_angle + e.y * cos_angle - v0).floor());
        if v < bin_count {
            density[v] += 1;
        }
    }

    let smooth: Vec<f64> = (0..bin_count)
        .map(|i| {
            let lo = i.saturating_sub(2);
            let hi = (i + 3).min(bin_count);
            crate::numeric::usize_f64(density[lo..hi].iter().sum::<usize>())
                / crate::numeric::usize_f64(hi - lo)
        })
        .collect();

    smooth
}
