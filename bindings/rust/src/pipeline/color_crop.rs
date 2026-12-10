//! Alternate contrast within one local window after Medium exhausts its ordinary readers.
use super::{
    Error, Image, Proposal, ScanContext, Scanner, TextureSource, scan_prepared_impl,
    source_contradiction,
};
use crate::retail_projection::Plane;
use barcode_research_core::numeric::usize_f64;

const MAX_PATCH_PIXELS: usize = 384_000;
const SECOND_PLANE_PIXELS: usize = MAX_PATCH_PIXELS / 4;

/// Relocalize the strongest box on its brightest-channel projection. A still-unread
/// small patch has enough budget for a darkest-channel attempt as well.
pub(crate) fn recover(
    scanner: &mut Scanner,
    image: Image<'_>,
    proposals: &[Proposal],
    context: ScanContext,
    scan: &mut crate::ScanResult,
) -> Result<(), Error> {
    let Some(proposal) = proposals
        .iter()
        .rev()
        .filter(|p| p.score >= 0.9)
        .max_by(|a, b| a.score.total_cmp(&b.score))
    else {
        return Ok(());
    };
    let Some([x, y, width, height]) = crate::geometry::padded_retail_crop(
        proposal.polygon,
        [image.width, image.height],
        0.12,
        MAX_PATCH_PIXELS,
    ) else {
        return Ok(());
    };
    let origin = [usize_f64(x), usize_f64(y)];
    let patch = Image {
        data: &image.data[y * image.stride + x * image.channels..],
        width,
        height,
        ..image
    };
    let mut gray = Vec::new();
    for plane in [Plane::Brightest, Plane::Darkest] {
        if plane == Plane::Darkest
            && (!scan.frame.barcodes.is_empty() || width * height > SECOND_PLANE_PIXELS)
        {
            break;
        }
        if !plane.project(patch, &mut gray) {
            return Ok(());
        }
        let crop = Image {
            data: &gray,
            width,
            height,
            channels: 1,
            stride: width,
        };
        // A changed channel can move the apparent edges. Localize once within the bounded
        // patch. A crop source disables recursive frame-level restoration.
        let extra = scan_prepared_impl(
            scanner,
            crop,
            context.for_crop(false),
            &[],
            TextureSource::crop(image, origin, 1.),
        )?;
        for mut read in extra.scan.frame.barcodes {
            if read.detection.support < 3 {
                continue;
            }
            read.detection.polygon = read
                .detection
                .polygon
                .map(|p| [p[0] + origin[0], p[1] + origin[1]]);
            let q = read.detection.polygon;
            let bar_width =
                crate::geometry::distance(q[0], q[1]).min(crate::geometry::distance(q[3], q[2]));
            // A three-row color rescue near one source pixel per narrow module can
            // fit a different valid number. Require another supporting row there.
            if bar_width < 2. * 95. && read.detection.support < 4 {
                continue;
            }
            if crate::geometry::overlap_quads(&read.detection.polygon, &proposal.polygon).0 < 0.3
                || source_contradiction(
                    image,
                    read.detection.polygon,
                    read.detection.digits,
                    &mut scanner.fast_profiles,
                )?
            {
                continue;
            }
            read.candidate_indices.clear();
            scan.frame.barcodes.push(read);
        }
    }
    Ok(())
}
