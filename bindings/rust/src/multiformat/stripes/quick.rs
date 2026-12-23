//! Sparse original-pixel orientation hypotheses, for frames segment voting read nothing in.
//! This is localization only: source profiles still validate every payload.
use super::{Frame, Image, Proposal, groups, raster::Raster, scharr};
use crate::multiformat::numeric::{f64_f32, f64_usize, usize_f64};

fn prepare(raster: &mut Raster, im: Image<'_>) {
    raster.resize(im, 768.);
    let tw = raster.tiles_across();
    let columns: Vec<[usize; 4]> = (0..tw)
        .map(|tx| {
            [1, 3, 5, 7].map(|dx| {
                let wx = (tx * 8 + dx).min(raster.width - 1);
                f64_usize((usize_f64(wx) + 0.5) * usize_f64(im.width) / usize_f64(raster.width))
                    .clamp(1, im.width - 2)
            })
        })
        .collect();
    let rows: Vec<[usize; 4]> = (0..raster.height.div_ceil(8))
        .map(|ty| {
            [2, 6, 1, 5].map(|dy| {
                let wy = (ty * 8 + dy).min(raster.height - 1);
                f64_usize((usize_f64(wy) + 0.5) * usize_f64(im.height) / usize_f64(raster.height))
                    .clamp(1, im.height - 2)
            })
        })
        .collect();
    let gray = |x: usize, y: usize| f64_f32(im.fixed_luminance(y * im.stride + x * im.channels));
    let three = |x: usize, y: usize| [gray(x - 1, y), gray(x, y), gray(x + 1, y)];
    // Four staggered source neighborhoods per working tile. Source-scale
    // gradients avoid erasing a small barcode through coarse nearest resizing.
    for (ty, row) in rows.iter().enumerate() {
        for (tx, column) in columns.iter().enumerate() {
            let tile = &mut raster.tiles[ty * tw + tx];
            for (&x, &y) in column.iter().zip(row) {
                let gradient = scharr([three(x, y - 1), three(x, y), three(x, y + 1)]);
                // Each stands for 16 pixels of the tile.
                tile.tensor.add(gradient.map(|v| 4. * f64::from(v)));
            }
            tile.classify(0.65);
        }
    }
}

pub(super) fn detect(raster: &mut Raster, im: Image<'_>) -> Vec<Proposal> {
    prepare(raster, im);
    let tw = raster.tiles_across();
    let groups = groups::collect(raster, false);
    let proposal = |queue: &Vec<usize>| {
        let frame = Frame::new(groups::tensor(queue, &raster.tiles).angle());
        let bounds = frame.tile_bounds(queue, tw);
        let (across, along) = (bounds.u1 - bounds.u0, bounds.v1 - bounds.v0);
        (across >= 16. && along >= 6. && across / along <= 40.).then(|| Proposal {
            polygon: raster.outline(frame, bounds),
            score: 0.75,
        })
    };
    let queues = groups.items.iter().take(groups.base_count.min(64));
    queues.filter_map(proposal).take(24).collect()
}
