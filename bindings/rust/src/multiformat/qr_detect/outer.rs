//! The outer ring of a finder pattern and frames from its rings, for the symbols with one
//! full finder: Micro QR and rMQR.
use super::Finder;
use crate::multiformat::component_geometry;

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
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "The outer-ring finder clips finite projected geometry in its f32 image-coordinate domain before converting accepted bounds and seeds to indices."
)]
pub(super) fn quad(image: &[bool], w: usize, h: usize, finder: &Finder) -> Option<[[f32; 2]; 4]> {
    let inner = frame(finder.quad?, 0, false, 3.);
    let center = [inner[4], inner[5]];
    let module = inner[0].hypot(inner[1]).max(inner[2].hypot(inner[3]));
    let radius = (module * 5. + 3.).ceil();
    let bounds = [
        (center[0] - radius).max(0.) as usize,
        (center[1] - radius).max(0.) as usize,
        (center[0] + radius + 1.).min(w as f32) as usize,
        (center[1] + radius + 1.).min(h as f32) as usize,
    ];
    // The black outer ring is separated from payload and central square by
    // white modules. Its seven-module edges give a longer orientation baseline.
    for side in [[0., -3.], [3., 0.], [0., 3.], [-3., 0.]] {
        let x = (center[0] + inner[0] * side[0] + inner[2] * side[1]).floor();
        let y = (center[1] + inner[1] * side[0] + inner[3] * side[1]).floor();
        if x < 0. || y < 0. || x >= w as f32 || y >= h as f32 {
            continue;
        }
        let seed = [x as usize, y as usize];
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
