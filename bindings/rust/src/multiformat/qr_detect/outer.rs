//! The outer ring of a finder pattern and frames from its rings, for the symbols with one
//! full finder: Micro QR and rMQR.
use super::Finder;
use crate::multiformat::component_geometry;
use crate::multiformat::numeric::{f32_usize, usize_f32};

/// The frame of the finder `quad`, `span` modules wide, with its corners turned by
/// `rotation` and mirrored: the pixel steps of one module along both axes and the centre.
pub(super) fn frame(quad: [[f32; 2]; 4], rotation: usize, mirror: bool, span: f32) -> [f32; 6] {
    let ordered: [[f32; 2]; 4] =
        std::array::from_fn(|i| quad[(rotation + if mirror { 4 - i } else { i }) % 4]);
    std::array::from_fn(|i| {
        let axis = i % 2;
        match i / 2 {
            0 => {
                ((ordered[1][axis] - ordered[0][axis]) + (ordered[2][axis] - ordered[3][axis]))
                    / (span * 2.)
            }
            1 => {
                ((ordered[3][axis] - ordered[0][axis]) + (ordered[2][axis] - ordered[1][axis]))
                    / (span * 2.)
            }
            _ => ordered.iter().map(|p| p[axis]).sum::<f32>() * 0.25,
        }
    })
}

/// The corners of the black outer ring of `finder`, seven modules wide.
pub(super) fn quad(image: &[bool], w: usize, h: usize, finder: &Finder) -> Option<[[f32; 2]; 4]> {
    let inner = frame(finder.quad?, 0, false, 3.);
    let center = [inner[4], inner[5]];
    let module = inner[0].hypot(inner[1]).max(inner[2].hypot(inner[3]));
    let radius = (module * 5. + 3.).ceil();
    let [width, height] = [w, h].map(usize_f32);
    let bounds = [
        f32_usize((center[0] - radius).max(0.)),
        f32_usize((center[1] - radius).max(0.)),
        f32_usize((center[0] + radius + 1.).min(width)),
        f32_usize((center[1] + radius + 1.).min(height)),
    ];
    // The black outer ring is separated from payload and central square by
    // white modules. Its seven-module edges give a longer orientation baseline.
    for side in [[0., -3.], [3., 0.], [0., 3.], [-3., 0.]] {
        let x = (center[0] + inner[0] * side[0] + inner[2] * side[1]).floor();
        let y = (center[1] + inner[1] * side[0] + inner[3] * side[1]).floor();
        if x < 0. || y < 0. || x >= width || y >= height {
            continue;
        }
        let seed = [x, y].map(f32_usize);
        if !image[seed[1] * w + seed[0]] {
            continue;
        }
        if let Some(quad) = component_geometry::quad(
            image,
            w,
            seed,
            bounds,
            [module * module * 12., module * module * 40.],
        ) {
            return Some(quad);
        }
    }
    None
}
