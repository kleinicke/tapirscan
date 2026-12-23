//! Source-pixel refinement and final bounded proposal assembly.
#[cfg(test)]
use super::detect;
use super::proposals::{Fitted, RATIOS, projection_angle};
use super::{Bounds, Edge, Frame, Image, Proposal, Quad, Tensor, distance, raster::Raster};
use crate::multiformat::numeric::{f64_usize, usize_f64};
use crate::multiformat::outline;
pub(super) fn finish(im: Image<'_>, scale: f64, fitted: Fitted) -> Vec<Proposal> {
    let mut proposals = fitted.proposals;
    proposals.extend(fitted.bands);
    proposals.extend(fitted.rescued_bands);
    // Regions of no extendable size use up none of the 24 slots.
    let extras = fitted.extra_proposals.iter().chain(&fitted.extra_bands);
    let extended: Vec<_> = (proposals.iter().chain(extras))
        .filter(|p| extendable_width(p).is_some())
        .take(24)
        .filter_map(|p| source_extent(im, p))
        .take(8)
        .collect();
    // Proposals admitted before extension stay first, in order. Additional growth
    // proposals must earn source-axis extension evidence before admission to the
    // decoder.
    proposals.extend(extended);
    proposals.extend(fitted.angle_bands);

    let parents = &proposals[..proposals.len().min(24)];
    let pairs = (parents.iter().enumerate())
        .flat_map(|(i, a)| parents[i + 1..].iter().map(move |b| (a, b)));
    let joined: Vec<_> = pairs
        .filter_map(|(a, b)| join_fragments(a, b, 16. / scale))
        .filter(|joined| {
            let mut parents = parents.iter();
            !parents.any(|old| covers_fragment(old, joined, 2. / scale))
        })
        .take(8)
        .collect();
    proposals.extend(joined);
    // Direction correction does not require an additional extent change. Extent
    // refinements come first, then angle-only ones, under the same cap.
    let parent_count = proposals.len().min(24);
    let (grown, turned) = source_refinements(im, &mut proposals[..parent_count]);
    proposals.extend(grown.into_iter().take(8));
    proposals.extend(turned.into_iter().take(8));
    proposals.truncate(24);
    proposals
}

/// Turn each parent to the direction of its stripes in the image. Returns the turned ones
/// that also grow, and those that do not; one of these that is clear and near its parent
/// takes the parent's place instead.
fn source_refinements(im: Image<'_>, parents: &mut [Proposal]) -> (Vec<Proposal>, Vec<Proposal>) {
    let (mut grown, mut turned) = (Vec::new(), Vec::new());
    for parent in parents {
        let Some(corrected) = source_angle(im, parent) else {
            continue;
        };
        if let Some(extended) = source_extent(im, &corrected) {
            grown.push(extended);
        } else if replaces(parent, &corrected) {
            *parent = corrected;
        } else {
            turned.push(corrected);
        }
    }
    (grown, turned)
}

fn replaces(parent: &Proposal, corrected: &Proposal) -> bool {
    let turn = distance(direction(&parent.polygon), direction(&corrected.polygon));
    corrected.score >= 0.9 && turn <= 10f64.to_radians() + 1e-12
}

/// The first two sides of a quad, from its first corner on.
fn sides(quad: &Quad) -> [[f64; 2]; 2] {
    [quad[1], quad[3]].map(|end| [end[0] - quad[0][0], end[1] - quad[0][1]])
}

fn direction(quad: &Quad) -> f64 {
    let [across, _] = sides(quad);
    across[1].atan2(across[0])
}

/// `proposal` turned to the direction of the gradients in the image.
fn source_angle(im: Image<'_>, proposal: &Proposal) -> Option<Proposal> {
    let quad = &proposal.polygon;
    let [ex, ey] = sides(quad);
    if ex[0].hypot(ex[1]) < 76. || ey[0].hypot(ey[1]) < 12. {
        return None;
    }
    let gray = |x: usize, y: usize| im.fixed_luminance(y * im.stride + x * im.channels);
    let (mut tensor, mut count) = (Tensor::default(), 0);
    for j in 0..32 {
        for i in 0..64 {
            let u = (f64::from(i) + 0.5) / 64.;
            let v = (f64::from(j) + 0.5) / 32.;
            let x = (quad[0][0] + ex[0] * u + ey[0] * v).floor();
            let y = (quad[0][1] + ex[1] * u + ey[1] * v).floor();
            if x < 1. || y < 1. || x >= usize_f64(im.width - 1) || y >= usize_f64(im.height - 1) {
                continue;
            }
            let (x, y) = (f64_usize(x), f64_usize(y));
            let dx = gray(x + 1, y) - gray(x - 1, y);
            let dy = gray(x, y + 1) - gray(x, y - 1);
            if dx.hypot(dy) >= 18. {
                tensor.add([dx, dy]);
                count += 1;
            }
        }
    }
    let coherence = tensor.coherence();
    if count < 80 || coherence < 0.6 {
        return None;
    }
    let delta = (tensor.angle() - direction(quad) + std::f64::consts::PI / 2.)
        .rem_euclid(std::f64::consts::PI)
        - std::f64::consts::PI / 2.;
    if delta.abs() < 0.5f64.to_radians() || delta.abs() > 30f64.to_radians() {
        return None;
    }
    let center = [0, 1].map(|i| f64::midpoint(quad[0][i], quad[2][i]));
    let turn = Frame::new(delta);
    Some(Proposal {
        polygon: quad.map(|corner| {
            let [x, y] = turn.point([corner[0] - center[0], corner[1] - center[1]]);
            [center[0] + x, center[1] + y]
        }),
        score: coherence.min(0.99),
    })
}

/// Fit the direction of the edges in `band`, which lies in the frame `parent`.
pub(super) fn refine_band_angle(
    raster: &Raster,
    edges: &[Edge],
    parent: Frame,
    band: Bounds,
) -> Option<Proposal> {
    let rows = band.v0..=band.v1;
    let edges: Vec<_> = (edges.iter().copied())
        .filter(|edge| rows.contains(&parent.place(edge.at)[1]))
        .collect();
    if edges.len() < 80 {
        return None;
    }
    let mut tensor = Tensor::default();
    for [x, y] in edges.iter().map(|edge| edge.at.map(f64_usize)) {
        let i = y * raster.width + x;
        tensor.add([raster.gx[i], raster.gy[i]].map(f64::from));
    }
    let (coherence, initial) = (tensor.coherence(), tensor.angle());
    if coherence < 0.60 || distance(initial, parent.angle) > 15f64.to_radians() {
        return None;
    }
    let mut angle = projection_angle(&edges, initial, raster);
    // The end of the search range that falls on the parent is no fit of its own.
    if (angle - initial).abs() > 4.75f64.to_radians()
        && distance(angle, parent.angle) < 0.5f64.to_radians()
    {
        angle = initial;
    }
    if !(0.5f64.to_radians()..=15f64.to_radians()).contains(&distance(angle, parent.angle)) {
        return None;
    }
    let frame = Frame::new(angle);
    let mut bounds = frame.bounds(edges.iter().map(|edge| edge.at));
    let (across, along) = (bounds.u1 - bounds.u0, bounds.v1 - bounds.v0);
    if across < 45. || along < 7. || !RATIOS.contains(&(across / along)) {
        return None;
    }
    bounds.u0 -= 1.;
    bounds.u1 += 1.;
    Some(Proposal {
        polygon: raster.outline(frame, bounds),
        score: coherence.min(0.99),
    })
}

/// The width of a proposal that [`source_extent`] looks at.
fn extendable_width(p: &Proposal) -> Option<f64> {
    let [width, height] = sides(&p.polygon).map(|[x, y]| x.hypot(y));
    ((76. ..=400.).contains(&width) && (12. ..=200.).contains(&height)).then_some(width)
}

/// `p` grown along its first side to the ends of its stripes in the image: of the edges that
/// cross at least three of five lines.
fn source_extent(im: Image<'_>, p: &Proposal) -> Option<Proposal> {
    let quad = &p.polygon;
    let [ex, ey] = sides(quad);
    let at = |u: f64, v: f64| [0, 1].map(|i| quad[0][i] + ex[i] * u + ey[i] * v);
    let width = extendable_width(p)?;
    let margin = (width * 0.35).min(100.);
    let start = -margin.ceil();
    let count = f64_usize((width + margin).ceil() - start) + 1;
    // How many lines get lighter, and darker, at each pixel.
    let mut steps = vec![[0u8; 2]; count];
    for line in [0.2, 0.35, 0.5, 0.65, 0.8] {
        let mut last = None;
        for (i, [lighter, darker]) in steps.iter_mut().enumerate() {
            let [x, y] = at((start + usize_f64(i)) / width, line);
            let inside = (0. ..usize_f64(im.width - 1)).contains(&x)
                && (0. ..usize_f64(im.height - 1)).contains(&y);
            let value = inside.then(|| im.bilinear_luminance(x, y));
            if let (Some(value), Some(last)) = (value, last) {
                *lighter += u8::from(value - last >= 18.);
                *darker += u8::from(last - value >= 18.);
            }
            last = value;
        }
    }
    let mut edges = Vec::new();
    let mut prior = 0;
    for (i, [lighter, darker]) in steps.into_iter().enumerate() {
        let polarity = i8::from(lighter >= 3) - i8::from(lighter < 3 && darker >= 3);
        if polarity != 0 && polarity != prior {
            edges.push(start + usize_f64(i));
        }
        prior = polarity;
    }
    let gap = (width * 0.05).clamp(8., 24.);
    let stripes = edges
        .chunk_by(|a, b| b - a <= gap)
        .find(|run| run.len() >= 30 && run[0] < width * 0.5 && run[run.len() - 1] > width * 0.5)?;
    let lo = (stripes[0] - 2.).min(0.);
    let hi = (stripes[stripes.len() - 1] + 2.).max(width);
    if lo >= -2. && hi <= width + 2. {
        return None;
    }
    let [lo, hi] = [lo, hi].map(|u| u / width);
    Some(Proposal {
        polygon: [at(lo, 0.), at(hi, 0.), at(hi, 1.), at(lo, 1.)],
        score: p.score,
    })
}
#[cfg(test)]
mod extent_tests {
    use super::*;
    fn image(kind: usize) -> Vec<u8> {
        let mut d = vec![255; 360 * 100];
        for y in 20..80 {
            for x in 60..260 {
                if kind > 0 && ((x - 60) / if kind == 2 { 1 } else { 3 }) % 2 == 0 {
                    d[y * 360 + x] = 0;
                }
            }
        }
        d
    }
    fn quad() -> Proposal {
        Proposal {
            polygon: [[90., 25.], [275., 25.], [275., 75.], [90., 75.]],
            score: 1.,
        }
    }
    #[test]
    fn source_angle_then_extent_preserves_source_stripes() {
        let d = image(1);
        let im = Image::gray(&d, 360, 100);
        let a = 5f64.to_radians();
        let (cos_angle, sin_angle) = (a.cos(), a.sin());
        let quad = Proposal {
            polygon: [[90., 40.], [275., 40.], [275., 60.], [90., 60.]].map(|p| {
                let (x, y) = (p[0] - 182.5, p[1] - 50.);
                [
                    182.5 + cos_angle * x - sin_angle * y,
                    50. + sin_angle * x + cos_angle * y,
                ]
            }),
            score: 1.,
        };

        let corrected = source_angle(im, &quad).expect("native stripe tensor corrects slant");

        let grown = source_extent(im, &corrected).expect("clipped stripe extent grows");
        assert!(grown.polygon[0][0] < 70.);
        assert!((grown.polygon[1][1] - grown.polygon[0][1]).abs() < 1.);
        // The parent stays beside a region that grows.
        let mut parents = [quad];
        let (grown, turned) = source_refinements(im, &mut parents);
        assert_eq!((grown.len(), turned.len()), (1, 0));
        assert_eq!(parents[0].polygon, quad.polygon);
        let blank = image(0);
        assert!(source_angle(Image::gray(&blank, 360, 100), &quad).is_none());
    }
    #[test]
    fn source_extent_recovers_clipped_bars_and_polarity() {
        for kind in [1, 2] {
            let d = image(kind);
            let im = Image::gray(&d, 360, 100);
            let q = quad();
            let r = source_extent(im, &q).unwrap();
            assert!(r.polygon[0][0] <= 62.);
            assert_eq!(r.polygon[1][0], 275.);
            assert_eq!(q.polygon[0], [90., 25.]);
        }
    }
    #[test]
    fn source_extent_rejects_blank_and_single_row_artifacts() {
        let mut d = image(0);
        let q = quad();
        assert!(source_extent(Image::gray(&d, 360, 100), &q).is_none());
        for x in 60..260 {
            d[50 * 360 + x] = ((x / 3) % 2 * 255).to_le_bytes()[0];
        }
        assert!(source_extent(Image::gray(&d, 360, 100), &q).is_none());
    }
    #[test]
    fn source_extent_respects_quiet_gap() {
        let mut d = image(1);
        for y in 20..80 {
            for x in 8..35 {
                d[y * 360 + x] = ((x / 3) % 2 * 255).to_le_bytes()[0];
            }
        }
        let r = source_extent(Image::gray(&d, 360, 100), &quad()).unwrap();
        assert!(r.polygon[0][0] > 50.);
    }
}
#[cfg(test)]
mod proposal_limit_tests {
    use super::*;
    #[test]
    fn clutter_stays_within_the_proposal_limit() {
        let (w, h) = (1000, 800);
        let mut data = vec![255u8; w * h];
        for row in 0..6 {
            for col in 0..8 {
                let (x0, y0) = (15 + col * 122, 20 + row * 125);
                for y in y0..y0 + 40 {
                    for x in x0..x0 + 96 {
                        data[y * w + x] = if (x - x0) / 3 % 2 == 0 { 0 } else { 255 };
                    }
                }
            }
        }
        let r = detect(Image::gray(&data, w, h));
        assert_eq!(r.len(), 24);
    }
    #[test]
    fn blank_has_no_proposals() {
        let d = vec![255u8; 256 * 256];
        let r = detect(Image::gray(&d, 256, 256));
        assert!(r.is_empty());
    }
}
#[cfg(test)]
mod angle_distance_tests {
    use super::distance;
    #[test]
    fn angle_gate_preserves_sides_of_all_used_thresholds() {
        let pi = std::f64::consts::PI;
        for threshold in [pi / 9., pi / 18.] {
            for base in [-pi / 2., -0.3, 0., 0.7, pi / 2.] {
                for sign in [-1., 1.] {
                    for delta in [-1e-12, 1e-12] {
                        let other = base + sign * (threshold + delta);
                        assert_eq!(distance(base, other) < threshold, delta < 0.);
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tall_band_tests {
    use super::*;
    #[test]
    fn dense_barcode_band_survives_tall_connected_border() {
        let (w, h) = (400, 400);

        let mut d = vec![255u8; w * h];

        for y in 20..380 {
            for x in 80..83 {
                d[y * w + x] = 0;
            }
        }
        for y in 200..260 {
            for x in 80..280 {
                if ((x - 80) / 3) % 2 == 0 {
                    d[y * w + x] = 0;
                }
            }
        }
        let im = Image::gray(&d, w, h);

        let mut raster = Raster::default();
        raster.prepare(im, 768.);
        let groups = super::super::groups::collect(&raster, true);
        let fitted = super::super::proposals::fit(&raster, &groups);
        assert!(
            !fitted.rescued_bands.is_empty(),
            "the rejected tall parent is not rescued"
        );
        let r = detect(im);
        assert!(
            r.iter().any(|p| {
                let quad = p.polygon;
                let width = (quad[1][0] - quad[0][0]).hypot(quad[1][1] - quad[0][1]);
                let height = (quad[3][0] - quad[0][0]).hypot(quad[3][1] - quad[0][1]);
                let cy = quad.iter().map(|p| p[1]).sum::<f64>() / 4.;
                width > 180. && height < 80. && (200. ..260.).contains(&cy)
            }),
            "dense band missing"
        );
    }
    #[test]
    fn lone_tall_border_does_not_become_a_barcode_band() {
        let (w, h) = (400, 400);
        let mut d = vec![255u8; w * h];
        for y in 20..380 {
            for x in 80..83 {
                d[y * w + x] = 0;
            }
        }
        assert!(detect(Image::gray(&d, w, h)).is_empty());
    }
}
#[cfg(test)]
mod extent_dimension_tests {
    use super::*;
    fn q(w: f64, h: f64) -> Proposal {
        Proposal {
            polygon: [[0., 0.], [w, 0.], [w, h], [0., h]],
            score: 1.,
        }
    }
    #[test]
    fn extends_regions_of_a_plausible_size_only() {
        for (w, h, valid) in [
            (76., 12., true),
            (400., 200., true),
            (75.9, 20., false),
            (400.1, 20., false),
            (100., 11.9, false),
            (100., 200.1, false),
            (f64::NAN, 50., false),
        ] {
            assert_eq!(extendable_width(&q(w, h)).is_some(), valid);
        }
    }
}
#[cfg(test)]
mod band_angle_tests {
    use super::*;
    use crate::multiformat::numeric::f64_f32;
    fn raster(width: usize, height: usize) -> Raster {
        Raster {
            width,
            height,
            source: [width, height],
            gx: vec![0.; width * height],
            gy: vec![0.; width * height],
            ..Raster::default()
        }
    }
    fn refine(raster: &Raster, edges: &[Edge], [v0, v1]: [f64; 2]) -> Option<Proposal> {
        let (u0, u1) = (0., usize_f64(raster.width));
        refine_band_angle(raster, edges, Frame::new(0.), Bounds { u0, u1, v0, v1 })
    }
    #[test]
    fn band_angle_rejects_blank_or_unsupported_edges() {
        let blank = raster(100, 100);
        assert!(refine(&blank, &[], [0., 99.]).is_none());
        let edges: Vec<_> = (0..100)
            .map(|i| Edge {
                at: [f64::from(i % 50) + 10.5, f64::from(i / 50) + 20.5],
                weight: 50.,
            })
            .collect();
        assert!(refine(&blank, &edges, [0., 99.]).is_none());
    }
    #[test]
    fn band_angle_fits_coherent_slanted_edges_in_parent_band() {
        let mut raster = raster(320, 240);
        let slanted = Frame::new(0.10);
        let mut edges = Vec::new();
        for u in (-90..=90).step_by(6) {
            for v in -25..=25 {
                let [x, y] = slanted.point([u, v].map(f64::from));
                let [x, y] = [160. + x, 120. + y].map(f64::floor);
                let i = f64_usize(y) * raster.width + f64_usize(x);
                raster.gx[i] = f64_f32(100. * slanted.cos);
                raster.gy[i] = f64_f32(100. * slanted.sin);
                edges.push(Edge {
                    at: [x + 0.5, y + 0.5],
                    weight: 100.,
                });
            }
        }
        let p = refine(&raster, &edges, [85., 155.]).expect("coherent slanted band");
        assert!(distance(direction(&p.polygon), slanted.angle) < 1f64.to_radians());
    }
}

// Apply component compatibility after dense bands have isolated bar height.
fn join_fragments(a: &Proposal, b: &Proposal, max_gap: f64) -> Option<Proposal> {
    let frame = Frame::new(direction(&a.polygon));
    if distance(frame.angle, direction(&b.polygon)) > std::f64::consts::PI / 18. {
        return None;
    }
    let [x, y] = [a, b].map(|p| frame.bounds(p.polygon));
    let (hx, hy) = (x.v1 - x.v0, y.v1 - y.v0);
    let gap = (x.u0 - y.u1).max(y.u0 - x.u1);
    if gap <= 0.
        || gap > max_gap
        || hx.min(hy) / hx.max(hy) < 0.65
        || x.v1.min(y.v1) - x.v0.max(y.v0) < 0.8 * hx.min(hy)
    {
        return None;
    }
    let both = Bounds {
        u0: x.u0.min(y.u0),
        u1: x.u1.max(y.u1),
        v0: x.v0.min(y.v0),
        v1: x.v1.max(y.v1),
    };
    Some(Proposal {
        polygon: frame.corners(both),
        score: a.score.min(b.score),
    })
}
#[cfg(test)]
mod fragment_tests {
    use super::*;
    fn p(x: f64, y: f64, w: f64, h: f64) -> Proposal {
        Proposal {
            polygon: [[x, y], [x + w, y], [x + w, y + h], [x, y + h]],
            score: 0.9,
        }
    }
    #[test]
    fn adjacent_fragments_join_without_stacking_or_wide_gap() {
        let a = p(10., 20., 90., 60.);
        let b = p(110., 22., 140., 58.);
        let r = join_fragments(&a, &b, 16.).unwrap();
        assert_eq!(
            r.polygon,
            [[10., 20.], [250., 20.], [250., 80.], [10., 80.]]
        );
        assert!(join_fragments(&a, &p(10., 92., 90., 60.), 16.).is_none());
        assert!(join_fragments(&a, &p(130., 20., 90., 60.), 16.).is_none());
        assert!(join_fragments(&a, &p(90., 20., 90., 60.), 16.).is_none());
        assert!(join_fragments(&a, &p(110., 60., 90., 60.), 16.).is_none());
    }
}
fn covers_fragment(old: &Proposal, new: &Proposal, tolerance: f64) -> bool {
    let q = old.polygon;
    let area = outline::signed_area(&q);
    if area.abs() < 1e-6 {
        return false;
    }
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let length = dx.hypot(dy);
        if length < 1e-6 {
            return false;
        }
        for p in new.polygon {
            if area.signum() * (dx * (p[1] - a[1]) - dy * (p[0] - a[0])) < -tolerance * length {
                return false;
            }
        }
    }
    true
}
#[cfg(test)]
mod fragment_coverage_tests {
    use super::*;
    fn p(x: f64, w: f64) -> Proposal {
        Proposal {
            polygon: [[x, 0.], [x + w, 0.], [x + w, 60.], [x, 60.]],
            score: 1.,
        }
    }
    #[test]
    fn coverage_only_suppresses_existing_extent() {
        assert!(covers_fragment(&p(0., 100.), &p(-1., 102.), 2.));
        assert!(!covers_fragment(&p(0., 100.), &p(0., 150.), 2.));
        let mut reversed = p(0., 100.);
        reversed.polygon.reverse();
        assert!(covers_fragment(&reversed, &p(1., 98.), 2.));
    }
}
#[cfg(test)]
mod angle_only_refinement_tests {
    use super::*;
    #[test]
    fn useful_rotation_does_not_require_crop_growth() {
        let (width, height) = (360, 160);
        let mut pixels = vec![255u8; width * height];
        for y in 30..130 {
            for x in 60..280 {
                pixels[y * width + x] = if x % 6 < 3 { 0 } else { 255 };
            }
        }
        let a = 5f64.to_radians();
        let (c, t) = (a.cos(), a.sin());
        let p = Proposal {
            polygon: [[-130., -45.], [130., -45.], [130., 45.], [-130., 45.]]
                .map(|[x, y]| [180. + c * x - t * y, 80. + t * x + c * y]),
            score: 0.9,
        };
        let im = Image::gray(&pixels, width, height);
        let turned = source_angle(im, &p).expect("a turned region");
        assert!(source_extent(im, &turned).is_none());
        assert!((turned.polygon[1][1] - turned.polygon[0][1]).abs() < 1.);
    }
}
#[cfg(test)]
mod angle_replacement_tests {
    use super::*;
    fn proposal(degree: f64, score: f64) -> Proposal {
        let a = degree.to_radians();
        let (c, s) = (a.cos(), a.sin());
        Proposal {
            polygon: [[-130., -45.], [130., -45.], [130., 45.], [-130., 45.]]
                .map(|[x, y]| [180. + c * x - s * y, 80. + s * x + c * y]),
            score,
        }
    }
    #[test]
    fn only_high_coherence_small_correction_replaces_parent_geometry() {
        for (angle, score, replaces) in [
            (5., 0.9, true),
            (10., 0.95, true),
            (10.1, 0.99, false),
            (5., 0.899, false),
        ] {
            assert_eq!(
                super::replaces(&proposal(angle, 0.8), &proposal(0., score)),
                replaces
            );
        }
        assert!(super::replaces(
            &proposal(175., 0.8),
            &proposal(-179., 0.95)
        ));
    }
    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "This regression checks exact deterministic samples and unchanged geometry; approximate equality would hide a behavior change."
    )]
    fn source_tensor_replaces_qualified_angle_only_but_preserves_large_correction() {
        let (w, h) = (360, 160);
        let mut pixels = vec![255u8; w * h];
        for y in 30..130 {
            for x in 60..280 {
                pixels[y * w + x] = if x % 6 < 3 { 0 } else { 255 };
            }
        }
        let im = Image::gray(&pixels, w, h);
        for degree in [5., 15.] {
            let parent = proposal(degree, 0.8);
            let before = parent.polygon;
            let mut parents = vec![parent];
            let corrected = source_angle(im, &parent).expect("a turned region").polygon;
            let (grown, angles) = source_refinements(im, &mut parents);
            assert!(grown.is_empty());
            if degree == 5. {
                assert!(angles.is_empty());
                assert_eq!(parents[0].polygon, corrected);
                assert_ne!(parents[0].polygon, before);
            } else {
                assert_eq!(parents[0].polygon, before);
                assert_eq!(angles.len(), 1);
                assert_eq!(angles[0].polygon, corrected);
            }
        }
    }
}
