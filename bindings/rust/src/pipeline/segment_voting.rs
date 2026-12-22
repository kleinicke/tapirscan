//! Bar-segment voting localizer used by Low, Medium, High and Very High.
//!
//! A linear barcode is a family of parallel, similarly long edge segments whose centres lie on
//! one line across the bars. Strong Scharr edges on a working raster (never upscaled) are
//! labelled into elongated segments by polarity-aware orientation; segments grown from the
//! longest unused seed form one cluster per symbol. Each cluster becomes one parallelogram: the
//! scan axis follows the principal axis of the member centres, the bar direction the
//! length-weighted mean segment angle. Split clusters of one symbol are merged, and every
//! cluster keeps a few alternative boxes that the pipeline tries only when its box stays
//! unread.
#![allow(
    // Raster indices and small counts convert between usize, isize and f32/f64 throughout;
    // all values are bounded by the working raster (<= 768 px per side).
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names
)]
use super::{Image, Proposal, Quad};

/// Long side of the working raster; smaller images keep their resolution.
const WORK: f64 = 768.;
/// Polarity-aware gradient orientation bins.
const BINS: usize = 16;
/// Minimum Scharr gradient magnitude of an edge pixel.
const EDGE: f32 = 250.;
/// Minimum segment length (pixels) and length-to-width ratio.
const MIN_LENGTH: f64 = 6.;
const ELONGATION: f64 = 3.;
/// Cluster growth: parallel within 8 degrees, length within 0.5-2x of the seed, offset along
/// the bars below 0.35 seed lengths, gaps across the bars below 0.6 seed lengths.
const PARALLEL_DEGREES: f64 = 8.;
const ALONG: f64 = 0.35;
const GAP: f64 = 0.6;
const MIN_SEGMENTS: usize = 6;
/// Quiet-zone pad across the bars, as a fraction of the cluster width.
const PAD: f64 = 0.08;
/// Member count at which a cluster scores 1.
const FULL: f64 = 25.;
/// Clusters with at least this many segments keep alternative boxes.
const ALTERNATIVE_SEGMENTS: usize = 10;
/// Split clusters merge when less than this many box heights apart across the bars. A
/// box within another's length stays apart if it is lower than this share of the other
/// and has the segments to be kept on its own: a symbol on stripes or similar texture
/// would vanish into the texture's larger box. Lower parts that lengthen a box, as an
/// occluded stretch of a symbol, and specks inside it still join.
const MERGE_GAP: f64 = 0.3;
const MERGE_HEIGHT: f64 = 0.5;
const MAX_PROPOSALS: usize = 24;
/// Boxes kept beyond [`MAX_PROPOSALS`] for a sheet of symbols, scanned only once the first
/// boxes read many of them.
const SHEET_PROPOSALS: usize = 64;
/// Boxes below this share of the frame need this many voting segments: small clusters of a few
/// parallel strokes are mostly text, while even an 8-digit symbol has about 40 bar edges.
const SMALL_BOX: f64 = 0.03;
const SMALL_MEMBERS: usize = 10;
/// A frame of more than [`FINE_MIN_SIDE`] pixels with a read symbol shorter than
/// [`FINE_READ_LENGTH`] pixels on the working raster is voted again on a raster of
/// [`FINE_WORK`] pixels: the working raster merges or blurs away more symbols of that size.
/// A fine box that covers this share of a working-raster box, and is covered by it as much,
/// repeats it.
#[cfg(feature = "medium")]
const FINE_MIN_SIDE: f64 = 1024.;
#[cfg(feature = "medium")]
const FINE_READ_LENGTH: f64 = 80.;
#[cfg(feature = "medium")]
const FINE_WORK: f64 = 1152.;
#[cfg(feature = "medium")]
const FINE_REPEAT: f64 = 0.5;
/// A frame of more than [`EMPTY_MIN_SIDE`] pixels in which nothing was read is voted again
/// on a raster of [`EMPTY_WORK`] pixels: a sheet of small labels in a 20-megapixel photo
/// leaves too few bar segments on the working raster, and even on [`FINE_WORK`].
#[cfg(feature = "medium")]
const EMPTY_MIN_SIDE: f64 = 3000.;
#[cfg(feature = "medium")]
const EMPTY_WORK: f64 = 1536.;

pub(crate) struct Localized {
    pub proposals: Vec<Proposal>,
    /// Alternative boxes per primary box, tried only for unread clusters.
    #[cfg(not(feature = "low"))]
    pub alternatives: Vec<(Quad, Vec<Quad>)>,
    /// Further boxes, by member count, beyond the proposal limit.
    pub more: Vec<Proposal>,
}

struct Segment {
    x: f64,
    y: f64,
    angle: f64,
    length: f64,
}

fn gray(image: Image<'_>, work: f64) -> (Vec<f32>, usize, usize, f64) {
    let long = image.width.max(image.height) as f64;
    let s = (work / long).min(1.);
    let w = ((image.width as f64 * s).round() as usize).max(3);
    let h = ((image.height as f64 * s).round() as usize).max(3);
    let mut g = vec![0f32; w * h];
    if s >= 1. {
        // Row slices instead of per-pixel indexing. The integer luma sum is exact, so
        // the f32 result equals the per-channel f32 formula.
        for (y, out) in g.chunks_exact_mut(w).enumerate() {
            let row = &image.data[y * image.stride..][..w * image.channels];
            match image.channels {
                1 => {
                    for (v, &p) in out.iter_mut().zip(row) {
                        *v = f32::from(p);
                    }
                }
                3 => {
                    for (v, p) in out.iter_mut().zip(row.as_chunks::<3>().0) {
                        let sum =
                            77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2]);
                        *v = sum as f32 / 256.;
                    }
                }
                _ => {
                    for (v, p) in out.iter_mut().zip(row.as_chunks::<4>().0) {
                        let sum =
                            77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2]);
                        *v = sum as f32 / 256.;
                    }
                }
            }
        }
        return (g, w, h, s);
    }
    // Average a 2 x 2 sample grid per working cell: single point samples alias bars whose
    // modules shrink below one working pixel into short, misplaced segments. Four samples keep
    // the cost bounded by the working raster rather than the source size.
    let at = |o: usize, f: f64, n: usize| (((o as f64 + f) / s) as usize).min(n - 1);
    let channels = image.channels;
    // Byte offsets of each cell's two sample columns.
    let xs: Vec<[usize; 2]> = (0..w)
        .map(|ox| {
            [
                at(ox, 0.25, image.width) * channels,
                at(ox, 0.75, image.width) * channels,
            ]
        })
        .collect();
    for oy in 0..h {
        let r0 = &image.data[at(oy, 0.25, image.height) * image.stride..];
        let r1 = &image.data[at(oy, 0.75, image.height) * image.stride..];
        let cells = &mut g[oy * w..(oy + 1) * w];
        match channels {
            1 => average_cells::<1>(r0, r1, &xs, cells),
            3 => average_cells::<3>(r0, r1, &xs, cells),
            _ => average_cells::<4>(r0, r1, &xs, cells),
        }
    }
    (g, w, h, s)
}

/// Average each cell's 2 x 2 luma samples, specialized per channel count.
fn average_cells<const C: usize>(r0: &[u8], r1: &[u8], xs: &[[usize; 2]], cells: &mut [f32]) {
    let luma = |row: &[u8], x: usize| -> u32 {
        if C == 1 {
            256 * u32::from(row[x])
        } else {
            let p = &row[x..x + 3];
            77 * u32::from(p[0]) + 150 * u32::from(p[1]) + 29 * u32::from(p[2])
        }
    };
    for (v, &[x0, x1]) in cells.iter_mut().zip(xs) {
        let sum = luma(r0, x0) + luma(r0, x1) + luma(r1, x0) + luma(r1, x1);
        *v = sum as f32 / 1024.;
    }
}

/// Polynomial arctangent (error below 0.005 rad), ample for 22.5 degree bins.
fn fast_angle(gx: f32, gy: f32) -> f32 {
    let (ax, ay) = (gx.abs(), gy.abs());
    let (mn, mx) = (ax.min(ay), ax.max(ay).max(1e-9));
    let t = mn / mx;
    let mut r = t * (0.9724 - 0.1919 * t * t);
    if ay > ax {
        r = std::f32::consts::FRAC_PI_2 - r;
    }
    if gx < 0. {
        r = std::f32::consts::PI - r;
    }
    if gy < 0. {
        r = -r;
    }
    r
}

/// Claim the segment of `seed`: the pixels connected to it through pixels whose bin lies
/// within one circular step of its own. Returns the pixel count and the sums of x, y, x², y²
/// and xy. Claimed pixels' bins become `u8::MAX`, like weak pixels', so each pixel joins at
/// most one segment.
fn grow(bin: &mut [u8], w: usize, seed: usize, stack: &mut [usize]) -> [u64; 6] {
    let k = bin[seed];
    let near = (0b111u32 << k | 0b111u32 << (k + BINS as u8)) >> 1;
    let near = (near | near >> BINS) & ((1 << BINS) - 1);
    bin[seed] = u8::MAX;
    stack[0] = seed;
    let mut len = 1;
    // Integer sums (below 2^53 on the <= 768 px raster) convert exactly, so the moments
    // equal per-pixel f64 sums in any visiting order.
    let mut sums = [0u64; 6];
    while len > 0 {
        len -= 1;
        let i = stack[len];
        let (x, y) = ((i % w) as u64, (i / w) as u64);
        for (sum, v) in sums.iter_mut().zip([1, x, y, x * x, y * y, x * y]) {
            *sum += v;
        }
        // Strong pixels never lie on the border, so all neighbours are in range. Each
        // neighbour is written to the stack top and kept only when claimed.
        for j in [
            i - w - 1,
            i - w,
            i - w + 1,
            i - 1,
            i + 1,
            i + w - 1,
            i + w,
            i + w + 1,
        ] {
            let b = bin[j];
            let take = usize::from(b < BINS as u8) & ((near >> (b & 15)) & 1) as usize;
            bin[j] = if take != 0 { u8::MAX } else { b };
            stack[len] = j;
            len += take;
        }
    }
    sums
}

fn segments(g: &[f32], w: usize, h: usize) -> Vec<Segment> {
    let n = w * h;
    let mut bin = vec![u8::MAX; n];
    let mut strong = Vec::new();
    let limit = EDGE * EDGE;
    let mut gxs = vec![0f32; w];
    let mut gys = vec![0f32; w];
    let mut m2 = vec![0f32; w];
    for y in 1..h - 1 {
        let (r0, r1, r2) = (
            &g[(y - 1) * w..y * w],
            &g[y * w..(y + 1) * w],
            &g[(y + 1) * w..(y + 2) * w],
        );
        for x in 1..w - 1 {
            let gx = 3. * (r0[x + 1] - r0[x - 1])
                + 10. * (r1[x + 1] - r1[x - 1])
                + 3. * (r2[x + 1] - r2[x - 1]);
            let gy =
                3. * (r2[x - 1] - r0[x - 1]) + 10. * (r2[x] - r0[x]) + 3. * (r2[x + 1] - r0[x + 1]);
            gxs[x] = gx;
            gys[x] = gy;
            m2[x] = gx * gx + gy * gy;
        }
        for x in 1..w - 1 {
            if m2[x] > limit {
                let a = fast_angle(gxs[x], gys[x]);
                let i = y * w + x;
                bin[i] = ((((a + std::f32::consts::PI) / (2. * std::f32::consts::PI)) * BINS as f32)
                    as usize
                    % BINS) as u8;
                strong.push(i);
            }
        }
    }
    // Each pixel enters the stack at most once.
    let mut stack = vec![0usize; strong.len() + 8];
    let mut out = Vec::new();
    // Each pixel joins the segment of the first seed, in `strong` order, that reaches it.
    for &seed in &strong {
        if bin[seed] == u8::MAX {
            continue;
        }
        let [c, sx, sy, sxx, syy, sxy] = grow(&mut bin, w, seed, &mut stack).map(|v| v as f64);
        if c < MIN_LENGTH {
            continue;
        }
        let (mx, my) = (sx / c, sy / c);
        let (vxx, vyy, vxy) = (sxx / c - mx * mx, syy / c - my * my, sxy / c - mx * my);
        let tr = vxx + vyy;
        let det = vxx * vyy - vxy * vxy;
        let disc = (tr * tr / 4. - det).max(0.).sqrt();
        let (l1, l2) = (tr / 2. + disc, (tr / 2. - disc).max(1e-6));
        let length = 4. * l1.sqrt();
        let width = 4. * l2.sqrt();
        if length < MIN_LENGTH || length < ELONGATION * width {
            continue;
        }
        let angle = (0.5 * (2. * vxy).atan2(vxx - vyy)).rem_euclid(std::f64::consts::PI);
        out.push(Segment {
            x: mx,
            y: my,
            angle,
            length,
        });
    }
    out
}

/// Parallelogram of a cluster: scan axis from the principal axis of the member centres (unless
/// a narrow cluster spreads mostly along its bars, more than 45 degrees off the bar normal; a
/// symbol sheared by a curved label stays within that), bar direction from the length-weighted
/// mean segment angle. Returns `None` when the two axes are nearly parallel.
fn parallelogram(
    segs: &[Segment],
    members: &[usize],
    across: [f64; 2],
    along: [f64; 2],
    bar_length: f64,
    s: f64,
) -> Option<Quad> {
    let k = members.len() as f64;
    let (mx, my) = members.iter().fold((0., 0.), |(x, y), &m| {
        (x + segs[m].x / k, y + segs[m].y / k)
    });
    let (mut cxx, mut cyy, mut cxy) = (0., 0., 0.);
    for &m in members {
        let (dx, dy) = (segs[m].x - mx, segs[m].y - my);
        cxx += dx * dx;
        cyy += dy * dy;
        cxy += dx * dy;
    }
    let theta = 0.5 * (2. * cxy).atan2(cxx - cyy);
    let mut d = [theta.cos(), theta.sin()];
    if d[0] * across[0] + d[1] * across[1] < 0. {
        d = [-d[0], -d[1]];
    }
    if d[0] * across[0] + d[1] * across[1] < 45_f64.to_radians().cos() {
        d = across;
    }
    let (c2, s2) = members.iter().fold((0., 0.), |(c, s_), &m| {
        let w = segs[m].length;
        (
            c + w * (2. * segs[m].angle).cos(),
            s_ + w * (2. * segs[m].angle).sin(),
        )
    });
    let bar = 0.5 * s2.atan2(c2);
    let mut vb = [bar.cos(), bar.sin()];
    if vb[0] * along[0] + vb[1] * along[1] < 0. {
        vb = [-vb[0], -vb[1]];
    }
    let cross = d[0] * vb[1] - d[1] * vb[0];
    if cross.abs() <= 0.3 {
        return None;
    }
    let mut ts: Vec<f64> = Vec::new();
    let mut ws: Vec<f64> = Vec::new();
    for &m in members {
        let (ex, ey) = (segs[m].x - mx, segs[m].y - my);
        // e = t * d + w * vb
        ts.push((ex * vb[1] - ey * vb[0]) / cross);
        ws.push((d[0] * ey - d[1] * ex) / cross);
    }
    ts.sort_by(f64::total_cmp);
    ws.sort_by(f64::total_cmp);
    let (t0, t1) = (ts[0], ts[ts.len() - 1]);
    let pad = PAD * (t1 - t0);
    let (t0, t1) = (t0 - pad, t1 + pad);
    let wc = ws[ws.len() / 2];
    let l = bar_length;
    let c = |t: f64, w: f64| {
        [
            (mx + t * d[0] + w * vb[0]) / s,
            (my + t * d[1] + w * vb[1]) / s,
        ]
    };
    Some([
        c(t0, wc - l / 2.),
        c(t1, wc - l / 2.),
        c(t1, wc + l / 2.),
        c(t0, wc + l / 2.),
    ])
}

/// Box scaled along its first (`su`) and second (`sv`) edge around its centre, then rotated.
fn scaled(q: Quad, su: f64, sv: f64, rotation: f64) -> Quad {
    let centre = [
        q.iter().map(|p| p[0]).sum::<f64>() / 4.,
        q.iter().map(|p| p[1]).sum::<f64>() / 4.,
    ];
    let eu = [q[1][0] - q[0][0], q[1][1] - q[0][1]];
    let ev = [q[3][0] - q[0][0], q[3][1] - q[0][1]];
    let (c, sn) = (rotation.cos(), rotation.sin());
    let r = |d: [f64; 2]| [d[0] * c - d[1] * sn, d[0] * sn + d[1] * c];
    let (hu, hv) = (
        r([eu[0] * su / 2., eu[1] * su / 2.]),
        r([ev[0] * sv / 2., ev[1] * sv / 2.]),
    );
    [
        [centre[0] - hu[0] - hv[0], centre[1] - hu[1] - hv[1]],
        [centre[0] + hu[0] - hv[0], centre[1] + hu[1] - hv[1]],
        [centre[0] + hu[0] + hv[0], centre[1] + hu[1] + hv[1]],
        [centre[0] - hu[0] + hv[0], centre[1] - hu[1] + hv[1]],
    ]
}

/// Segments bucketed by centre on a square grid with the median segment length as cell size.
/// Cell `c` holds `items[starts[c]..starts[c + 1]]`, in increasing segment order.
struct Grid {
    starts: Vec<usize>,
    items: Vec<usize>,
    width: usize,
    height: usize,
    cell: f64,
}

impl Grid {
    fn new(segs: &[Segment], w: usize, h: usize, cell: f64) -> Self {
        let width = (w as f64 / cell) as usize + 1;
        let height = (h as f64 / cell) as usize + 1;
        let index = |sg: &Segment| (sg.y / cell) as usize * width + (sg.x / cell) as usize;
        let mut starts = vec![0usize; width * height + 1];
        for sg in segs {
            starts[index(sg) + 1] += 1;
        }
        for c in 0..width * height {
            starts[c + 1] += starts[c];
        }
        let mut fill = starts.clone();
        let mut items = vec![0usize; segs.len()];
        for (i, sg) in segs.iter().enumerate() {
            let c = index(sg);
            items[fill[c]] = i;
            fill[c] += 1;
        }
        Self {
            starts,
            items,
            width,
            height,
            cell,
        }
    }

    /// Unused segments parallel to seed `i`, of similar length and aligned along its bars,
    /// as (offset across the bars, index) pairs.
    ///
    /// Only the cells of each grid row that can hold a centre less than `ALONG` seed lengths
    /// along the bars from the seed are visited, one cell of margin on each side; the pairs
    /// keep the order of a full scan of the window.
    fn candidates(&self, segs: &[Segment], used: &[bool], i: usize, out: &mut Vec<(f64, usize)>) {
        let a = &segs[i];
        let (va, ua) = (
            [a.angle.cos(), a.angle.sin()],
            [-a.angle.sin(), a.angle.cos()],
        );
        let parallel = PARALLEL_DEGREES.to_radians();
        let r = (4. * a.length / self.cell).ceil() as isize;
        let (cx, cy) = ((a.x / self.cell) as isize, (a.y / self.cell) as isize);
        let reach = ALONG * a.length;
        out.clear();
        for gy in (cy - r).max(0)..=(cy + r).min(self.height as isize - 1) {
            let (mut x0, mut x1) = (cx - r, cx + r);
            if va[0].abs() > 1e-3 {
                // |dx * va0 + dy * va1| < reach over the row's dy range bounds dx.
                let (y0, y1) = (
                    gy as f64 * self.cell - a.y,
                    (gy + 1) as f64 * self.cell - a.y,
                );
                let ends = [
                    (-reach - y0 * va[1]) / va[0],
                    (reach - y0 * va[1]) / va[0],
                    (-reach - y1 * va[1]) / va[0],
                    (reach - y1 * va[1]) / va[0],
                ];
                let lo = ends.iter().copied().fold(f64::INFINITY, f64::min) + a.x;
                let hi = ends.iter().copied().fold(f64::NEG_INFINITY, f64::max) + a.x;
                x0 = x0.max((lo / self.cell).floor() as isize - 1);
                x1 = x1.min((hi / self.cell).floor() as isize + 1);
            }
            let (x0, x1) = (x0.max(0), x1.min(self.width as isize - 1));
            if x0 > x1 {
                continue;
            }
            let row = gy as usize * self.width;
            let span = self.starts[row + x0 as usize]..self.starts[row + x1 as usize + 1];
            for &j in &self.items[span] {
                if used[j] {
                    continue;
                }
                let b = &segs[j];
                let mut da = (a.angle - b.angle).abs();
                da = da.min(std::f64::consts::PI - da);
                if da > parallel || b.length < 0.5 * a.length || b.length > 2. * a.length {
                    continue;
                }
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                if (dx * va[0] + dy * va[1]).abs() < reach {
                    out.push((dx * ua[0] + dy * ua[1], j));
                }
            }
        }
    }
}

/// One cluster per symbol, grown from the longest unused segment; candidates are compared with
/// the seed only, so segment lengths cannot drift along a chain.
fn clusters(segs: &[Segment], w: usize, h: usize, s: f64) -> Localized {
    let n = segs.len();
    let mut lens: Vec<f64> = segs.iter().map(|s| s.length).collect();
    lens.sort_by(f64::total_cmp);
    let cell = lens[n / 2].max(4.);
    let grid = Grid::new(segs, w, h, cell);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&i, &j| segs[j].length.total_cmp(&segs[i].length));
    let mut used = vec![false; n];
    let mut out: Vec<(Proposal, usize)> = Vec::new();
    let mut alternatives: Vec<(Quad, Vec<Quad>)> = Vec::new();
    let mut cand: Vec<(f64, usize)> = Vec::new();
    for &i in &order {
        if used[i] {
            continue;
        }
        let a = &segs[i];
        let (va, ua) = (
            [a.angle.cos(), a.angle.sin()],
            [-a.angle.sin(), a.angle.cos()],
        );
        grid.candidates(segs, &used, i, &mut cand);
        if cand.len() < MIN_SEGMENTS {
            continue;
        }
        cand.sort_by(|x, y| x.0.total_cmp(&y.0));
        let Some(seed) = cand.iter().position(|c| c.1 == i) else {
            continue;
        };
        let limit = GAP * a.length;
        let mut lo = seed;
        while lo > 0 && cand[lo].0 - cand[lo - 1].0 < limit {
            lo -= 1;
        }
        let mut hi = seed;
        while hi + 1 < cand.len() && cand[hi + 1].0 - cand[hi].0 < limit {
            hi += 1;
        }
        if hi - lo + 1 < MIN_SEGMENTS {
            continue;
        }
        let members: Vec<usize> = cand[lo..=hi].iter().map(|c| c.1).collect();
        for &m in &members {
            used[m] = true;
        }
        let pad = PAD * (cand[hi].0 - cand[lo].0);
        let (u0, u1) = (cand[lo].0 - pad, cand[hi].0 + pad);
        let mut pv: Vec<f64> = members
            .iter()
            .map(|&m| (segs[m].x - a.x) * va[0] + (segs[m].y - a.y) * va[1])
            .collect();
        let mut ls: Vec<f64> = members.iter().map(|&m| segs[m].length).collect();
        pv.sort_by(f64::total_cmp);
        ls.sort_by(f64::total_cmp);
        let vc = pv[pv.len() / 2];
        let l = ls[ls.len() / 2];
        let corner = |uu: f64, vv: f64| {
            [
                (a.x + uu * ua[0] + vv * va[0]) / s,
                (a.y + uu * ua[1] + vv * va[1]) / s,
            ]
        };
        let mut polygon = [
            corner(u0, vc - l / 2.),
            corner(u1, vc - l / 2.),
            corner(u1, vc + l / 2.),
            corner(u0, vc + l / 2.),
        ];
        if let Some(q) = parallelogram(segs, &members, ua, va, l, s) {
            polygon = q;
        }
        // Match the stripe proposals: positive shoelace area, first edge across the bars.
        let area: f64 = (0..4)
            .map(|k| {
                polygon[k][0] * polygon[(k + 1) % 4][1] - polygon[(k + 1) % 4][0] * polygon[k][1]
            })
            .sum();
        if area < 0. {
            polygon = [polygon[1], polygon[0], polygon[3], polygon[2]];
        }
        let score = 0.5 + 0.5 * (members.len() as f64 / FULL).min(1.);
        out.push((Proposal { polygon, score }, members.len()));
        if members.len() >= ALTERNATIVE_SEGMENTS {
            alternatives.push((polygon, alternative_boxes(polygon)));
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v.1));
    let mut out = merge_split(out, &mut alternatives);
    let more = limit_boxes(&mut out, w as f64 * h as f64 / (s * s));
    alternatives.retain(|(q, _)| out.iter().any(|(p, _)| p.polygon == *q));
    #[cfg(feature = "low")]
    let _ = alternatives;
    Localized {
        proposals: out.into_iter().map(|(p, _)| p).collect(),
        #[cfg(not(feature = "low"))]
        alternatives,
        more,
    }
}

/// Keep the first [`MAX_PROPOSALS`] boxes plus their fragment unions in `out`, and return
/// up to [`SHEET_PROPOSALS`] in all of the further ones; small boxes need
/// [`SMALL_MEMBERS`] segments in both. `frame` is the frame area in voting pixels.
fn limit_boxes(out: &mut Vec<(Proposal, usize)>, frame: f64) -> Vec<Proposal> {
    let kept = |(p, n): &(Proposal, usize)| {
        *n >= SMALL_MEMBERS || quad_area(&p.polygon) >= SMALL_BOX * frame
    };
    let more = out
        .drain(MAX_PROPOSALS.min(out.len())..)
        .take(SHEET_PROPOSALS - MAX_PROPOSALS)
        .filter(kept)
        .map(|(p, _)| p)
        .collect();
    let unions = fragment_unions(out);
    out.extend(unions);
    out.retain(kept);
    more
}

/// Alternative geometric hypotheses for one box: taller and wider, and rotated by 1.5 and 3 degrees.
fn alternative_boxes(polygon: Quad) -> Vec<Quad> {
    vec![
        scaled(polygon, 1.15, 1.4, 0.),
        scaled(polygon, 1.05, 1.0, (-1.5_f64).to_radians()),
        scaled(polygon, 1.05, 1.0, 1.5_f64.to_radians()),
        scaled(polygon, 1.05, 1.0, (-3_f64).to_radians()),
        scaled(polygon, 1.05, 1.0, 3_f64.to_radians()),
    ]
}

/// Join split clusters of one symbol: parallel (< 5 degrees), less than 0.3 box heights apart
/// perpendicular to the scan axis, and adjacent across the bars. Larger clusters absorb smaller.
fn merge_split(
    out: Vec<(Proposal, usize)>,
    alternatives: &mut [(Quad, Vec<Quad>)],
) -> Vec<(Proposal, usize)> {
    let mut merged: Vec<(Proposal, usize)> = Vec::new();
    for (p, n) in out {
        let q = p.polygon;
        let mut absorbed = false;
        for (k, kn) in &mut merged {
            let a = k.polygon;
            let (ux, uy) = (a[1][0] - a[0][0], a[1][1] - a[0][1]);
            let (vx, vy) = (a[3][0] - a[0][0], a[3][1] - a[0][1]);
            let (wa, ha) = (ux.hypot(uy), vx.hypot(vy));
            if wa < 1e-6 || ha < 1e-6 {
                continue;
            }
            let (u, v) = ([ux / wa, uy / wa], [vx / ha, vy / ha]);
            let (bx, by) = (q[1][0] - q[0][0], q[1][1] - q[0][1]);
            let bw = bx.hypot(by).max(1e-6);
            if ((u[0] * by - u[1] * bx) / bw).abs() > 5_f64.to_radians().sin() {
                continue;
            }
            let ca = [
                a.iter().map(|c| c[0]).sum::<f64>() / 4.,
                a.iter().map(|c| c[1]).sum::<f64>() / 4.,
            ];
            let cb = [
                q.iter().map(|c| c[0]).sum::<f64>() / 4.,
                q.iter().map(|c| c[1]).sum::<f64>() / 4.,
            ];
            // Distance perpendicular to the scan axis; the bar direction need not be orthogonal.
            let dv = u[0] * (cb[1] - ca[1]) - u[1] * (cb[0] - ca[0]);
            let hp = (u[0] * vy - u[1] * vx).abs();
            let proj: Vec<f64> = q
                .iter()
                .map(|c| (c[0] - a[0][0]) * u[0] + (c[1] - a[0][1]) * u[1])
                .collect();
            let b0 = proj.iter().copied().fold(f64::INFINITY, f64::min);
            let b1 = proj.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let hq = (q[3][0] - q[0][0]).hypot(q[3][1] - q[0][1]);
            let inside = b0 >= 0. && b1 <= wa;
            if dv.abs() > 0.3 * hp
                || (b0 - wa).max(-b1) > MERGE_GAP * ha
                || (inside && n >= SMALL_MEMBERS && hq < MERGE_HEIGHT * ha)
            {
                continue;
            }
            let (lo, hi) = (b0.min(0.), b1.max(wa));
            let c = |t: f64, w: f64| [a[0][0] + t * u[0] + w * v[0], a[0][1] + t * u[1] + w * v[1]];
            let old = k.polygon;
            k.polygon = [c(lo, 0.), c(hi, 0.), c(hi, ha), c(lo, ha)];
            *kn += n;
            for entry in alternatives.iter_mut() {
                if entry.0 == old {
                    entry.0 = k.polygon;
                }
            }
            absorbed = true;
            break;
        }
        if !absorbed {
            merged.push((p, n));
        }
    }
    merged.sort_by_key(|v| std::cmp::Reverse(v.1));
    merged
}

fn quad_area(q: &Quad) -> f64 {
    (0..4)
        .map(|k| q[k][0] * q[(k + 1) % 4][1] - q[(k + 1) % 4][0] * q[k][1])
        .sum::<f64>()
        .abs()
        / 2.
}

/// Collinear fragments of one symbol (blur, damage, glare or an image border can split its
/// bars into several clusters) also get their union box: scan axes within 15 degrees (curved
/// labels shear the fragments), offset across the bars below half a box height, and along the
/// scan axis less than 30% of the longer box apart. The fragments stay as proposals, so two separate adjacent symbols keep their boxes.
fn fragment_unions(out: &[(Proposal, usize)]) -> Vec<(Proposal, usize)> {
    const CONSIDERED: usize = 12;
    const UNIONS: usize = 4;
    let frame = |q: &Quad| {
        let (ux, uy) = (q[1][0] - q[0][0], q[1][1] - q[0][1]);
        let width = ux.hypot(uy).max(1e-9);
        let u = [ux / width, uy / width];
        let n = [-u[1], u[0]];
        let across = |p: [f64; 2]| (p[0] - q[0][0]) * n[0] + (p[1] - q[0][1]) * n[1];
        let (lo, hi) = q
            .iter()
            .map(|&p| across(p))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                (l.min(v), h.max(v))
            });
        (u, n, width, hi - lo)
    };
    let mut unions = Vec::new();
    for i in 0..out.len().min(CONSIDERED) {
        for j in i + 1..out.len().min(CONSIDERED) {
            if unions.len() == UNIONS {
                return unions;
            }
            let (a, b) = (out[i].0.polygon, out[j].0.polygon);
            let (u, n, wa, ha) = frame(&a);
            let (ub, _, wb, hb) = frame(&b);
            if (u[0] * ub[1] - u[1] * ub[0]).abs() > 15_f64.to_radians().sin() {
                continue;
            }
            let along = |p: [f64; 2]| (p[0] - a[0][0]) * u[0] + (p[1] - a[0][1]) * u[1];
            let across = |p: [f64; 2]| (p[0] - a[0][0]) * n[0] + (p[1] - a[0][1]) * n[1];
            let centre = |q: &Quad| {
                [
                    q.iter().map(|p| p[0]).sum::<f64>() / 4.,
                    q.iter().map(|p| p[1]).sum::<f64>() / 4.,
                ]
            };
            if (across(centre(&b)) - across(centre(&a))).abs() > 0.5 * ha.max(hb) {
                continue;
            }
            let (b0, b1) = b
                .iter()
                .map(|&p| along(p))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                    (l.min(v), h.max(v))
                });
            let (lo, hi) = (b0.min(0.), b1.max(wa));
            // Disjoint along the axis by at most 30% of the longer box, and extending both.
            if (b0 - wa).max(-b1) > 0.3 * wa.max(wb) || hi - lo < 1.1 * wa.max(b1 - b0) {
                continue;
            }
            let (c0, c1) = a
                .iter()
                .chain(&b)
                .map(|&p| across(p))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                    (l.min(v), h.max(v))
                });
            let corner =
                |t: f64, d: f64| [a[0][0] + t * u[0] + d * n[0], a[0][1] + t * u[1] + d * n[1]];
            let mut polygon = [
                corner(lo, c0),
                corner(hi, c0),
                corner(hi, c1),
                corner(lo, c1),
            ];
            let area: f64 = (0..4)
                .map(|k| {
                    polygon[k][0] * polygon[(k + 1) % 4][1]
                        - polygon[(k + 1) % 4][0] * polygon[k][1]
                })
                .sum();
            if area < 0. {
                polygon = [polygon[1], polygon[0], polygon[3], polygon[2]];
            }
            let score = 0.9 * out[i].0.score.min(out[j].0.score);
            unions.push((Proposal { polygon, score }, out[i].1 + out[j].1));
        }
    }
    unions
}

pub(crate) fn localize(image: Image<'_>) -> Localized {
    localize_at(image, WORK)
}

/// The boxes of a second vote over a frame with small reads (see [`FINE_WORK`]), or `None`
/// where the frame is not voted again. Boxes that repeat one of `proposals` or `further`, the
/// first vote's, or that cross one of `reads` are left out.
#[cfg(feature = "medium")]
pub(crate) fn fine_boxes(
    image: Image<'_>,
    reads: &[Quad],
    proposals: &[Proposal],
    further: &[Proposal],
) -> Option<Vec<Proposal>> {
    use crate::geometry::distance;
    let long = image.width.max(image.height) as f64;
    let length = |q: &Quad| distance(q[0], q[1]).max(distance(q[1], q[2]));
    if long <= FINE_MIN_SIDE
        || !reads
            .iter()
            .any(|q| length(q) * WORK / long < FINE_READ_LENGTH)
    {
        return None;
    }
    Some(finer_boxes(
        image,
        FINE_WORK.min(long),
        reads,
        proposals,
        further,
    ))
}

/// The boxes of a second vote over a frame in which nothing was read (see [`EMPTY_WORK`]), or
/// `None` where the frame is not voted again. Boxes that repeat one of `proposals` or
/// `further`, the first vote's, are left out.
#[cfg(feature = "medium")]
pub(crate) fn empty_frame_boxes(
    image: Image<'_>,
    proposals: &[Proposal],
    further: &[Proposal],
) -> Option<Vec<Proposal>> {
    (image.width.max(image.height) as f64 > EMPTY_MIN_SIDE)
        .then(|| finer_boxes(image, EMPTY_WORK, &[], proposals, further))
}

/// The boxes of a vote on a raster of `work` pixels that neither cross one of `reads` nor
/// repeat one of `proposals` or `further`.
#[cfg(feature = "medium")]
fn finer_boxes(
    image: Image<'_>,
    work: f64,
    reads: &[Quad],
    proposals: &[Proposal],
    further: &[Proposal],
) -> Vec<Proposal> {
    use crate::geometry::overlap_quads;
    let fine = localize_at(image, work);
    let repeats = |p: &Quad, q: &Quad| {
        overlap_quads(p, q).1 >= FINE_REPEAT && overlap_quads(q, p).1 >= FINE_REPEAT
    };
    fine.proposals
        .into_iter()
        .chain(fine.more)
        .filter(|p| !reads.iter().any(|q| overlap_quads(q, &p.polygon).0 > 0.))
        .filter(|p| {
            !proposals
                .iter()
                .chain(further)
                .any(|q| repeats(&p.polygon, &q.polygon))
        })
        .collect()
}

fn localize_at(image: Image<'_>, work: f64) -> Localized {
    let (g, w, h, s) = gray(image, work);
    let segs = segments(&g, w, h);
    if segs.is_empty() {
        return Localized {
            proposals: Vec::new(),
            #[cfg(not(feature = "low"))]
            alternatives: Vec::new(),
            more: Vec::new(),
        };
    }
    clusters(&segs, w, h, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(data: &[u8], width: usize, height: usize) -> Image<'_> {
        Image {
            data,
            width,
            height,
            channels: 1,
            stride: width,
        }
    }

    #[test]
    fn one_box_spans_a_bar_pattern_across_its_bars() {
        // 30 dark bars with varying widths in a 400 x 200 white image, bars x 100..~300.
        let (width, height) = (400, 200);
        let mut data = vec![255u8; width * height];
        let mut x = 100;
        for k in 0..30 {
            let bar = 2 + k % 3;
            for y in 60..140 {
                for dx in 0..bar {
                    data[y * width + x + dx] = 0;
                }
            }
            x += bar + 2 + (k * 7) % 3;
        }
        let found = localize(image(&data, width, height));
        assert_eq!(found.proposals.len(), 1);
        let q = found.proposals[0].polygon;
        let across = (q[1][0] - q[0][0]).hypot(q[1][1] - q[0][1]);
        let along = (q[3][0] - q[0][0]).hypot(q[3][1] - q[0][1]);
        assert!(across > 180. && along > 50. && across > along);
        let centre_x = q.iter().map(|p| p[0]).sum::<f64>() / 4.;
        let centre_y = q.iter().map(|p| p[1]).sum::<f64>() / 4.;
        assert!((150. ..250.).contains(&centre_x) && (80. ..120.).contains(&centre_y));
        #[cfg(feature = "medium")]
        assert_eq!(found.alternatives.len(), 1);
        #[cfg(feature = "medium")]
        assert_eq!(found.alternatives[0].1.len(), 5);
    }

    #[test]
    fn blank_images_have_no_proposals() {
        let data = vec![200u8; 64 * 48];
        let found = localize(image(&data, 64, 48));
        assert!(found.proposals.is_empty(), "{:?}", found.proposals);
        #[cfg(feature = "medium")]
        assert!(found.alternatives.is_empty(), "expected no alternatives");
    }

    #[test]
    fn boxes_beyond_the_limit_are_kept_aside_for_sheets() {
        let boxes: Vec<(Proposal, usize)> = (0..30_u32)
            .map(|k| {
                let (x, y) = (f64::from(k % 6) * 100., f64::from(k / 6) * 100.);
                let polygon = [[x, y], [x + 40., y], [x + 40., y + 20.], [x, y + 20.]];
                (Proposal { polygon, score: 1. }, 40 - k as usize)
            })
            .collect();
        let mut out = boxes.clone();
        let more = limit_boxes(&mut out, 1e6);
        assert_eq!(more.len(), boxes.len() - MAX_PROPOSALS);
        assert_eq!(more[0].polygon, boxes[MAX_PROPOSALS].0.polygon);
        assert!(
            boxes[..MAX_PROPOSALS]
                .iter()
                .all(|(b, _)| out.iter().any(|(p, _)| p.polygon == b.polygon))
        );
        assert!(
            !out.iter()
                .any(|(p, _)| more.iter().any(|m| m.polygon == p.polygon))
        );
    }

    #[cfg(feature = "medium")]
    #[test]
    fn small_reads_in_a_large_frame_vote_again_for_boxes_not_yet_known() {
        let (width, height) = (1600, 1200);
        let mut data = vec![255u8; width * height];
        let origins = [(200, 200), (900, 300), (500, 800)];
        for &(x0, y0) in &origins {
            let mut x = x0;
            for k in 0..30 {
                let bar = 3 + k % 3;
                for y in y0..y0 + 100 {
                    data[y * width + x..y * width + x + bar].fill(0);
                }
                x += bar + 3 + (k * 7) % 3;
            }
        }
        let frame = image(&data, width, height);
        let rect = |x: f64, y: f64, w: f64| [[x, y], [x + w, y], [x + w, y + 40.], [x, y + 40.]];
        // A read 100 pixels long is 48 pixels on the working raster; one of 400 is not small.
        let small = rect(1300., 1000., 100.);
        assert!(fine_boxes(frame, &[], &[], &[]).is_none());
        assert!(fine_boxes(frame, &[rect(1100., 1000., 400.)], &[], &[]).is_none());
        let boxes = fine_boxes(frame, &[small], &[], &[]).expect("voted again");
        let centre = |q: &Quad| {
            [
                q.iter().map(|p| p[0]).sum::<f64>() / 4.,
                q.iter().map(|p| p[1]).sum::<f64>() / 4.,
            ]
        };
        let at_pattern = |q: &Quad, (x0, y0): (usize, usize)| {
            let [x, y] = centre(q);
            (x - x0 as f64 - 130.).abs() < 60. && (y - y0 as f64 - 50.).abs() < 30.
        };
        for &origin in &origins {
            assert!(
                boxes.iter().any(|p| at_pattern(&p.polygon, origin)),
                "{boxes:?}"
            );
        }
        // Boxes crossing a read, or repeating a known box, are left out.
        let read = rect(250., 220., 150.);
        let fewer = fine_boxes(frame, &[small, read], &[], &[]).expect("voted again");
        assert!(!fewer.iter().any(|p| at_pattern(&p.polygon, origins[0])));
        assert!(fewer.iter().any(|p| at_pattern(&p.polygon, origins[1])));
        let known = fine_boxes(frame, &[small], &[], &boxes).expect("voted again");
        assert!(known.is_empty(), "{known:?}");
        // A frame the working raster already samples at about this scale is not voted again.
        let narrow = image(&data[..width * 1000], 1000, 1000);
        assert!(fine_boxes(narrow, &[small], &[], &[]).is_none());
        // Without reads, only a frame of more than 3000 pixels is voted again.
        assert!(empty_frame_boxes(frame, &[], &[]).is_none());
    }

    #[cfg(feature = "medium")]
    #[test]
    fn a_very_large_frame_without_reads_votes_again_for_small_symbols() {
        let (width, height) = (3200, 2400);
        let mut data = vec![255u8; width * height];
        // A symbol 130 pixels long: 31 pixels on the working raster.
        let (x0, y0) = (2000, 1500);
        let mut x = x0;
        for k in 0..30 {
            let bar = 3 + k % 3;
            for y in y0..y0 + 100 {
                data[y * width + x..y * width + x + bar].fill(0);
            }
            x += bar + 3 + (k * 7) % 3;
        }
        let frame = image(&data, width, height);
        let boxes = empty_frame_boxes(frame, &[], &[]).expect("voted again");
        assert!(
            boxes.iter().any(|p| {
                let [cx, cy] = [
                    p.polygon.iter().map(|q| q[0]).sum::<f64>() / 4.,
                    p.polygon.iter().map(|q| q[1]).sum::<f64>() / 4.,
                ];
                (cx - x0 as f64 - 130.).abs() < 60. && (cy - y0 as f64 - 50.).abs() < 30.
            }),
            "{boxes:?}"
        );
    }

    #[test]
    fn parts_of_one_height_merge_but_symbols_keep_their_box_inside_texture() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64, n: usize| {
            (
                Proposal {
                    polygon: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
                    score: 1.,
                },
                n,
            )
        };
        let halves = merge_split(
            vec![rect(0., 0., 100., 50., 30), rect(110., 0., 200., 50., 25)],
            &mut [],
        );
        assert_eq!(halves.len(), 1);
        assert_eq!(halves[0].0.polygon[1], [200., 0.]);
        // A frame of stripes votes for one large box around the symbol's smaller one.
        let symbol = rect(400., 200., 800., 330., 60);
        let kept = merge_split(vec![rect(0., 0., 1280., 720., 300), symbol], &mut []);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().any(|(p, _)| p.polygon == symbol.0.polygon));
        // Specks too few to stand alone, and a lower stretch that lengthens a box, join.
        let specks = merge_split(
            vec![rect(0., 0., 100., 50., 30), rect(40., 20., 50., 32., 6)],
            &mut [],
        );
        assert_eq!((specks.len(), specks[0].1), (1, 36));
        let stretch = merge_split(
            vec![rect(0., 0., 100., 50., 30), rect(95., 20., 150., 32., 17)],
            &mut [],
        );
        assert_eq!((stretch.len(), stretch[0].0.polygon[1]), (1, [150., 0.]));
    }
}
