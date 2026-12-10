//! Alternate contrast for empty retail frames in the higher effort modes.
use super::{EAN13, Error, Image, RETAIL_MASK, ScanOptions, Scanner, UPCA};
use crate::retail_projection::Plane;
use scanner_types::{Barcode, EngineScan};

/// A checksum alone cannot arbitrate a conflicting color decode. Compare the projected
/// payload's bars with the independent original luminance and look for a coherent rival.
fn source_agrees(scanner: &mut Scanner, image: Image<'_>, read: &Barcode) -> Result<bool, Error> {
    let Some(digits) = super::retail_evidence::long_digits(read) else {
        return Ok(false);
    };
    Ok(
        crate::pipeline::recovered_ean_source_agreement(image, read.polygon, &digits)
            && !crate::pipeline::source_contradiction(
                image,
                read.polygon,
                digits,
                &mut scanner.fast_profiles,
            )?,
    )
}

fn verify(
    scanner: &mut Scanner,
    image: Image<'_>,
    trial: &mut EngineScan,
    plane: Plane,
    include_regions: bool,
) -> Result<(), Error> {
    super::retail_evidence::retain_verified(trial, include_regions, |read| {
        // A darkest-plane-only read near one source pixel per narrow module can fit
        // another valid string, even when both digit halves agree with luminance.
        let q = read.polygon;
        let width =
            crate::geometry::distance(q[0], q[1]).min(crate::geometry::distance(q[3], q[2]));
        if plane == Plane::Darkest && width < 2. * 95. {
            return Ok(false);
        }
        source_agrees(scanner, image, read)
    })
}

/// Keep the entire barcode and some neighboring quiet area when rescanning the
/// strongest projected proposal. Coordinates stay in the source pixel grid.
fn projected_window(gray: Image<'_>, q: crate::Quad) -> Option<(Image<'_>, [f64; 2])> {
    use barcode_research_core::numeric::usize_f64;
    let [x, y, width, height] =
        crate::geometry::padded_retail_crop(q, [gray.width, gray.height], 0.18, 1_250_000)?;
    Some((
        Image {
            data: &gray.data[y * gray.stride + x..],
            width,
            height,
            ..gray
        },
        [usize_f64(x), usize_f64(y)],
    ))
}

/// Keep the original frame as the coordinate system for localized results and unread regions.
fn window_scan(
    scanner: &mut Scanner,
    image: Image<'_>,
    gray: Image<'_>,
    q: crate::Quad,
    mask: u64,
    options: ScanOptions,
) -> Result<Option<EngineScan>, Error> {
    let Some((crop, origin)) = projected_window(gray, q) else {
        return Ok(None);
    };
    let start = crate::timer::Timer::start();
    let result = scanner.scan_primary(crop, options, &[], false, mask)?;
    let mut reads = super::primary_reads(&result);
    super::retain_requested_primary(&mut reads, mask);
    if reads.is_empty() {
        return Ok(None);
    }
    let source = |p: [f64; 2]| [p[0] + origin[0], p[1] + origin[1]];
    let mut pending = if options.include_regions {
        super::unread_regions(&result, &reads)
    } else {
        Vec::new()
    };
    for region in &mut pending {
        region.polygon = region.polygon.map(source);
    }
    for read in &mut reads {
        read.polygon = read.polygon.map(source);
        read.candidate_indices = None;
    }
    let reads = crate::linear_duplicates::merge_output(reads, image);
    let mut scan = super::ranked_result(
        image,
        reads,
        pending,
        true,
        None,
        options,
        start.elapsed().as_secs_f64() * 1000.,
    )?;
    if let Some(raw) = &mut scan.diagnostics {
        raw["projectedWindow"] = serde_json::json!({"proposal": {"polygon": q}});
    }
    Ok(Some(scan))
}

fn scan_plane(
    scanner: &mut Scanner,
    image: Image<'_>,
    gray: Image<'_>,
    plane: Plane,
    mask: u64,
    options: ScanOptions,
) -> Result<Option<EngineScan>, Error> {
    let localized = crate::pipeline::segment_voting::localize(gray);
    let Some(proposal) = localized
        .proposals
        .iter()
        .rev()
        .filter(|p| p.score >= 0.9)
        .max_by(|a, b| a.score.total_cmp(&b.score))
    else {
        return Ok(None);
    };
    // Finish the plane's search before verification can reject a proposed read.
    let options = ScanOptions {
        stop_after_first: false,
        ..options
    };
    #[cfg(feature = "very-high")]
    {
        let mut full = scanner.scan_formats_inner(gray, options, mask)?;
        verify(scanner, image, &mut full, plane, options.include_regions)?;
        if !full.barcodes.is_empty() {
            return Ok(Some(full));
        }
    }
    let Some(mut window) = window_scan(scanner, image, gray, proposal.polygon, mask, options)?
    else {
        return Ok(None);
    };
    verify(scanner, image, &mut window, plane, options.include_regions)?;
    Ok((!window.barcodes.is_empty()).then_some(window))
}

pub(super) fn recover(
    scanner: &mut Scanner,
    image: Image<'_>,
    options: ScanOptions,
    mask: u64,
    mut base: EngineScan,
) -> Result<EngineScan, Error> {
    if !base.barcodes.is_empty()
        || image.channels < 3
        || mask & !RETAIL_MASK != 0
        || mask & (EAN13 | UPCA) == 0
    {
        return Ok(base);
    }
    let start = crate::timer::Timer::start();
    let mut pixels = Vec::new();
    for &plane in if cfg!(feature = "very-high") {
        &[Plane::Brightest, Plane::Darkest][..]
    } else {
        &[Plane::Brightest][..]
    } {
        if !plane.project(image, &mut pixels) {
            break;
        }
        let gray = Image {
            data: &pixels,
            width: image.width,
            height: image.height,
            channels: 1,
            stride: image.width,
        };
        let Some(mut trial) =
            scan_plane(scanner, image, gray, plane, mask & (EAN13 | UPCA), options)?
        else {
            continue;
        };
        if options.include_regions {
            for region in base.undecoded.drain(..) {
                if !trial
                    .undecoded
                    .iter()
                    .any(|r| r.format == region.format && r.polygon == region.polygon)
                    && !trial.barcodes.iter().any(|b| {
                        crate::geometry::overlap_quads(&region.polygon, &b.polygon).1 >= 0.65
                    })
                {
                    trial.undecoded.push(region);
                }
            }
        }
        if let Some(raw) = &mut trial.diagnostics {
            let name = match plane {
                Plane::Brightest => "brightest",
                Plane::Darkest => "darkest",
            };
            if let Some(primary) = base.diagnostics.as_ref() {
                if raw.get("projectedWindow").is_some() {
                    for key in ["localization", "localizationLimited", "searchWindows"] {
                        if let Some(value) = primary.get(key) {
                            raw[key] = value.clone();
                        }
                    }
                }
                if let Some(elapsed) = primary["elapsedMs"].as_f64() {
                    raw["elapsedMs"] =
                        serde_json::json!(elapsed + start.elapsed().as_secs_f64() * 1000.);
                }
            }
            raw["colorRecovery"] = serde_json::json!({"plane": name, "primary": base.diagnostics});
        }
        return Ok(trial);
    }
    Ok(base)
}
