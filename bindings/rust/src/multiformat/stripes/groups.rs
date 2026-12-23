//! Ordered tile components, compatible merges and bounded growth.
use super::raster::Raster;
use super::{Frame, Tensor, Tile, distance};
use crate::multiformat::numeric::usize_f64;
pub(super) struct Groups {
    pub items: Vec<Vec<usize>>,
    pub base_count: usize,
}
/// The groups of the tiles of `raster`, merged where they belong together, and then those that
/// grow into fainter tiles if `include_growth`.
pub(super) fn collect(raster: &Raster, include_growth: bool) -> Groups {
    let (tw, th) = (raster.tiles_across(), raster.height.div_ceil(8));
    let tiles = &raster.tiles;
    let mut groups = components(tiles, tw, th);
    let originals = groups.len();
    let merged = merge(&groups, tiles, tw);
    groups.extend(merged);
    let base_count = groups.len();
    if include_growth {
        grow(&mut groups, tiles, tw, th, originals);
    }
    Groups {
        items: groups,
        base_count,
    }
}

/// The sum of the tensors of the tiles `ids`.
pub(super) fn tensor(ids: &[usize], tiles: &[Tile]) -> Tensor {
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

fn components(tiles: &[Tile], tw: usize, th: usize) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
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
fn grow(groups: &mut Vec<Vec<usize>>, tiles: &[Tile], tw: usize, th: usize, originals: usize) {
    let mut grown = Vec::new();
    for seed in groups.iter().take(originals.min(64)) {
        if !(3..=24).contains(&seed.len()) {
            continue;
        }
        let frame = Frame::new(tensor(seed, tiles).angle());
        let bounds = frame.tile_bounds(seed, tw);
        let mut ids = seed.clone();
        let mut frontier = seed.clone();
        // Fixed seed direction and bar-height envelope prevent indirect angle or height
        // bridges. Three tile rings, at most 64 tiles per seed.
        for _ in 0..3 {
            let mut next = Vec::new();
            for k in frontier.iter().flat_map(|&k| around(k, tw, th)) {
                if ids.contains(&k)
                    || ids.len() >= 64
                    || !tiles[k].can_grow()
                    || distance(tiles[k].angle, frame.angle) > std::f64::consts::PI / 9.
                {
                    continue;
                }
                let [u, v] = frame.place([k % tw, k / tw].map(|v| usize_f64(v) * 8. + 4.));
                if (bounds.u0 - 24.0..=bounds.u1 + 24.).contains(&u)
                    && (bounds.v0..=bounds.v1).contains(&v)
                {
                    ids.push(k);
                    next.push(k);
                }
            }
            frontier = next;
            if frontier.is_empty() {
                break;
            }
        }
        if ids.len() > seed.len() {
            grown.push(ids);
        }
    }
    groups.extend(grown);
}
