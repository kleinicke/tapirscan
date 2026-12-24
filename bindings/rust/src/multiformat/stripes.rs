//! Boxes around stripes of one direction, for frames in which segment voting read nothing: tiles
//! of a working raster take their direction from a few gradients of the image.
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64};
use crate::multiformat::outline::{Proposal, Quad};
use crate::multiformat::sampling::Gray;
/// Sums of the products of gradients.
#[derive(Clone, Copy, Default)]
struct Tensor {
    xx: f64,
    xy: f64,
    yy: f64,
}
impl Tensor {
    #[inline]
    fn add(&mut self, [dx, dy]: [f64; 2]) {
        self.xx += dx * dx;
        self.xy += dx * dy;
        self.yy += dy * dy;
    }
    /// The main direction of the gradients, across the stripes.
    fn angle(self) -> f64 {
        0.5 * (2. * self.xy).atan2(self.xx - self.yy)
    }
    /// How well the gradients keep to that direction: about one for clean stripes.
    fn coherence(self) -> f64 {
        (self.xx - self.yy).hypot(2. * self.xy) / (self.xx + self.yy + 1.)
    }
}

struct Tile {
    tensor: Tensor,
    angle: f64,
    active: bool,
}
impl Tile {
    fn new(tensor: Tensor) -> Self {
        Self {
            tensor,
            angle: tensor.angle(),
            active: tensor.xx + tensor.yy > 64. * 80. && tensor.coherence() > 0.65,
        }
    }
}

/// A frame turned by `angle`: `u` runs across the stripes and `v` along them.
#[derive(Clone, Copy)]
struct Frame {
    cos: f64,
    sin: f64,
}
impl Frame {
    fn new(angle: f64) -> Self {
        let (sin, cos) = (angle.sin(), angle.cos());
        Self { cos, sin }
    }
    /// The coordinates `[u, v]` of a point.
    #[inline]
    fn place(self, [x, y]: [f64; 2]) -> [f64; 2] {
        [x * self.cos + y * self.sin, -x * self.sin + y * self.cos]
    }
    /// The point with the coordinates `[u, v]`.
    fn point(self, [u, v]: [f64; 2]) -> [f64; 2] {
        [u * self.cos - v * self.sin, u * self.sin + v * self.cos]
    }
    fn bounds(self, points: impl IntoIterator<Item = [f64; 2]>) -> Bounds {
        let mut bounds = Bounds {
            u0: f64::INFINITY,
            u1: f64::NEG_INFINITY,
            v0: f64::INFINITY,
            v1: f64::NEG_INFINITY,
        };
        for [u, v] in points.into_iter().map(|point| self.place(point)) {
            bounds.u0 = bounds.u0.min(u);
            bounds.u1 = bounds.u1.max(u);
            bounds.v0 = bounds.v0.min(v);
            bounds.v1 = bounds.v1.max(v);
        }
        bounds
    }
    /// The bounds of the tiles `ids` of a raster that is `tw` tiles wide.
    fn tile_bounds(self, ids: &[usize], tw: usize) -> Bounds {
        self.bounds(ids.iter().flat_map(|k| {
            let (x, y) = (usize_f64(k % tw * 8), usize_f64(k / tw * 8));
            [[x, y], [x + 8., y], [x, y + 8.], [x + 8., y + 8.]]
        }))
    }
    fn corners(self, Bounds { u0, u1, v0, v1 }: Bounds) -> Quad {
        [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|place| self.point(place))
    }
}
#[derive(Clone, Copy)]
struct Bounds {
    u0: f64,
    u1: f64,
    v0: f64,
    v1: f64,
}

/// The angle between two undirected axes, which repeat every half turn.
fn distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % std::f64::consts::PI;
    d.min(std::f64::consts::PI - d)
}

/// The gradient in the middle of three rows of three gray levels. Levels that are multiples of
/// 1/256 give the exact one: no intermediate needs more than 20 bits.
#[inline]
fn scharr([top, middle, bottom]: [[f32; 3]; 3]) -> [f32; 2] {
    let dx = 3. * (top[2] - top[0]) + 10. * (middle[2] - middle[0]) + 3. * (bottom[2] - bottom[0]);
    let dy = 3. * (bottom[0] - top[0]) + 10. * (bottom[1] - top[1]) + 3. * (bottom[2] - top[2]);
    [dx / 16., dy / 16.]
}

/// The sum of the tensors of the tiles `ids`.
fn tensor(ids: &[usize], tiles: &[Tile]) -> Tensor {
    let mut sum = Tensor::default();
    for tile in ids.iter().map(|&k| tiles[k].tensor) {
        sum.xx += tile.xx;
        sum.xy += tile.xy;
        sum.yy += tile.yy;
    }
    sum
}

/// Tile `k` and those around it, of `tw` by `th` tiles.
fn around(k: usize, tw: usize, th: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (k % tw, k / tw);
    let columns = x.saturating_sub(1)..(x + 2).min(tw);
    let rows = y.saturating_sub(1)..(y + 2).min(th);
    rows.flat_map(move |y| columns.clone().map(move |x| y * tw + x))
}

/// The groups of neighbouring active tiles of about the same direction, larger ones first.
fn components(tiles: &[Tile], tw: usize) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let th = tiles.len() / tw;
    let mut seen = vec![false; tiles.len()];
    for seed in 0..tiles.len() {
        if seen[seed] || !tiles[seed].active {
            continue;
        }
        let mut group = vec![seed];
        seen[seed] = true;
        let mut head = 0;
        while head < group.len() {
            let k = group[head];
            head += 1;
            for next in around(k, tw, th) {
                if !seen[next]
                    && tiles[next].active
                    && distance(tiles[k].angle, tiles[next].angle) < std::f64::consts::PI / 9.
                {
                    seen[next] = true;
                    group.push(next);
                }
            }
        }
        if group.len() >= 3 {
            groups.push(group);
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    groups
}
/// Groups beside each other that look like parts of one symbol, joined.
fn merge(groups: &[Vec<usize>], tiles: &[Tile], tw: usize) -> Vec<Vec<usize>> {
    let eligible = groups.len().min(64);
    let angles: Vec<_> = groups
        .iter()
        .take(eligible)
        .map(|g| tensor(g, tiles).angle())
        .collect();
    let mut used = vec![false; eligible];
    let mut merged = Vec::new();
    for seed in 0..eligible {
        if used[seed] {
            continue;
        }
        let mut members = vec![seed];
        used[seed] = true;
        let mut cache = vec![None; eligible];
        let frame = Frame::new(angles[seed]);
        let mut changed = true;
        while changed && members.len() < 8 {
            changed = false;
            for i in 0..eligible {
                if used[i] {
                    continue;
                }

                let mut bounds =
                    |i: usize| *cache[i].get_or_insert_with(|| frame.tile_bounds(&groups[i], tw));
                let b = bounds(i);
                let (mut close, mut compatible) = (false, true);
                for &j in &members {
                    let a = bounds(j);
                    let (ha, hb) = (a.v1 - a.v0, b.v1 - b.v0);
                    let overlap = a.v1.min(b.v1) - a.v0.max(b.v0);
                    let gap = (a.u0 - b.u1).max(b.u0 - a.u1);
                    if distance(angles[i], angles[j]) > std::f64::consts::PI / 18.
                        || ha.min(hb) / ha.max(hb) < 0.65
                        || overlap < 0.8 * ha.min(hb)
                    {
                        compatible = false;
                        break;
                    }
                    close |= gap <= 16.;
                }
                if compatible && close {
                    members.push(i);
                    used[i] = true;
                    changed = true;
                    if members.len() == 8 {
                        break;
                    }
                }
            }
        }
        if members.len() > 1 {
            merged.push(
                members
                    .iter()
                    .flat_map(|&i| groups[i].iter().copied())
                    .collect::<Vec<_>>(),
            );
        }
    }
    merged
}

/// The tiles of `im`, of eight pixels of a raster of 768 pixels at most on its long side, with
/// their number across, and the size of a pixel of the raster in the image.
fn tiles(im: Gray<'_>) -> (Vec<Tile>, usize, [f64; 2]) {
    let source = [im.width, im.height].map(usize_f64);
    let scale = (768. / source[0].max(source[1])).min(1.);
    let raster = source.map(|side| f64_usize((side * scale).round()).max(3));
    let pixel = [0, 1].map(|k| source[k] / usize_f64(raster[k]));
    // Four staggered source neighborhoods per working tile. Source-scale
    // gradients avoid erasing a small barcode through coarse nearest resizing.
    let places = |k: usize, offsets: [usize; 4]| -> Vec<[usize; 4]> {
        let last = [im.width, im.height][k] - 2;
        (0..raster[k].div_ceil(8))
            .map(|tile| {
                offsets.map(|offset| {
                    let at = usize_f64((tile * 8 + offset).min(raster[k] - 1)) + 0.5;
                    f64_usize(at * source[k] / usize_f64(raster[k])).clamp(1, last)
                })
            })
            .collect()
    };
    let (columns, rows) = (places(0, [1, 3, 5, 7]), places(1, [2, 6, 1, 5]));
    let gray = |x: usize, y: usize| f64_f32(im.at(x, y));
    let three = |x: usize, y: usize| [gray(x - 1, y), gray(x, y), gray(x + 1, y)];
    let tile = |(row, column): (&[usize; 4], &[usize; 4])| {
        let mut tensor = Tensor::default();
        for (&x, &y) in column.iter().zip(row) {
            let gradient = scharr([three(x, y - 1), three(x, y), three(x, y + 1)]);
            // Each stands for 16 pixels of the tile.
            tensor.add(gradient.map(|v| 4. * f64::from(v)));
        }
        Tile::new(tensor)
    };
    let places = rows
        .iter()
        .flat_map(|row| columns.iter().map(move |column| (row, column)));
    (places.map(tile).collect(), columns.len(), pixel)
}

/// The boxes around the largest groups of tiles, larger ones first.
pub fn detect(im: Gray<'_>) -> Vec<Proposal> {
    let (tiles, tw, pixel) = tiles(im);
    let mut groups = components(&tiles, tw);
    groups.extend(merge(&groups, &tiles, tw));
    let proposal = |group: &Vec<usize>| {
        let frame = Frame::new(tensor(group, &tiles).angle());
        let bounds = frame.tile_bounds(group, tw);
        let (across, along) = (bounds.u1 - bounds.u0, bounds.v1 - bounds.v0);
        (across >= 16. && along >= 6. && across / along <= 40.).then(|| Proposal {
            polygon: frame
                .corners(bounds)
                .map(|[x, y]| [x * pixel[0], y * pixel[1]]),
            score: 0.75,
        })
    };
    groups
        .iter()
        .take(64)
        .filter_map(proposal)
        .take(24)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Gray, detect};

    #[test]
    fn stripes_have_a_box_and_plain_paper_has_none() {
        let (width, height) = (400, 200);
        let mut pixels = vec![220u8; width * height];
        assert_eq!(detect(Gray::new(&pixels, width, height)).len(), 0);
        for y in 60..140 {
            for x in (100..300).filter(|x| x / 3 % 2 == 0) {
                pixels[y * width + x] = 30;
            }
        }
        let found = detect(Gray::new(&pixels, width, height));
        let [start, _, end, _] = found[0].polygon;
        let near = |place: f64, edge: f64| (place - edge).abs() <= 8.;
        assert!(near(start[0], 100.) && near(end[0], 300.), "{found:?}");
        assert!(near(start[1], 60.) && near(end[1], 140.), "{found:?}");
    }
}
