//! One localized contrast retry after Medium has exhausted its normal retail readers.
use super::{
    Error, Image, Proposal, ScanContext, Scanner, TextureSource, scan_prepared_impl,
    source_contradiction,
};
use barcode_research_core::numeric::{f64_usize, usize_f64};

/// The frame decoder already supplied an angle. Read its strongest box on the
/// brightest-channel projection, whose bars can survive a colored background.
pub(super) fn recover(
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
    let bounds = |axis: usize| {
        let coords = proposal.polygon.map(|p| p[axis]);
        (
            coords.into_iter().fold(f64::INFINITY, f64::min),
            coords.into_iter().fold(f64::NEG_INFINITY, f64::max),
        )
    };
    let (xmin, xmax) = bounds(0);
    let (ymin, ymax) = bounds(1);
    let pad = (0.12 * (xmax - xmin).max(ymax - ymin)).ceil();
    let x = f64_usize(xmin.floor() - pad).min(image.width);
    let y = f64_usize(ymin.floor() - pad).min(image.height);
    let width = f64_usize(xmax.ceil() + pad)
        .min(image.width)
        .saturating_sub(x);
    let height = f64_usize(ymax.ceil() + pad)
        .min(image.height)
        .saturating_sub(y);
    if width < 16 || height < 16 || width * height > 384_000 {
        return Ok(());
    }
    let mut gray = Vec::with_capacity(width * height);
    let mut chromatic = false;
    for row in y..y + height {
        let start = row * image.stride + x * image.channels;
        for rgb in image.data[start..start + width * image.channels].chunks_exact(image.channels) {
            chromatic |= rgb[0] != rgb[1] || rgb[1] != rgb[2];
            gray.push(rgb[0].max(rgb[1]).max(rgb[2]));
        }
    }
    if !chromatic {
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
    let origin = [usize_f64(x), usize_f64(y)];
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
            .map(|p| [p[0] + usize_f64(x), p[1] + usize_f64(y)]);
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
    Ok(())
}
