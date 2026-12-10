//! Alternate contrast for empty retail frames in the higher effort modes.
use super::{EAN13, Error, Image, RETAIL_MASK, ScanOptions, Scanner, UPCA};
use scanner_types::{Barcode, EngineScan, Format, UndecodedRegion};

/// Project each source pixel onto its brightest or darkest channel. Constant-gray RGB
/// already went through the ordinary reader. Alpha and row padding carry no contrast.
fn plane(source: Image<'_>, brightest: bool, out: &mut Vec<u8>) -> bool {
    out.clear();
    out.reserve(source.width * source.height);
    let mut chromatic = false;
    for row in source.data.chunks(source.stride).take(source.height) {
        for pixel in row[..source.width * source.channels].chunks_exact(source.channels) {
            let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
            chromatic |= r != g || r != b;
            out.push(if brightest {
                r.max(g).max(b)
            } else {
                r.min(g).min(b)
            });
        }
    }
    chromatic
}

/// A checksum alone cannot arbitrate a conflicting color decode. Compare the projected
/// payload's bars with the independent original luminance and look for a coherent rival.
fn source_agrees(scanner: &mut Scanner, image: Image<'_>, read: &Barcode) -> Result<bool, Error> {
    let length = match read.format {
        Format::Ean13 => 13,
        Format::Upca => 12,
        _ => return Ok(false),
    };
    let bytes = read.text.as_bytes();
    if bytes.len() != length || !bytes.iter().all(u8::is_ascii_digit) {
        return Ok(false);
    }
    let mut digits = [0; 13];
    for (out, &b) in digits[13 - length..].iter_mut().zip(bytes) {
        *out = b - b'0';
    }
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

/// Keep the same physical candidate in the typed result and the inspected reader evidence.
fn verify(scanner: &mut Scanner, image: Image<'_>, trial: &mut EngineScan) -> Result<(), Error> {
    let mut accepted = Vec::new();
    let mut keep_raw = Vec::new();
    for read in trial.barcodes.drain(..) {
        let keep = source_agrees(scanner, image, &read)?;
        if trial.diagnostics.is_some() {
            keep_raw.push(keep);
        }
        if keep {
            accepted.push(read);
        } else if trial.diagnostics.is_some() {
            trial.undecoded.push(UndecodedRegion {
                format: Some(read.format),
                polygon: read.polygon,
            });
        }
    }
    trial.barcodes = accepted;
    if let Some(raw) = &mut trial.diagnostics
        && let Some(reads) = raw["scan"]["barcodes"].as_array_mut()
    {
        // typed_result emits these raw reads in exactly the typed result's order.
        let mut decisions = keep_raw.into_iter();
        reads.retain(|_| decisions.next() == Some(true));
    }
    Ok(())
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
    let mut pixels = Vec::new();
    for &brightest in if cfg!(feature = "very-high") {
        &[true, false][..]
    } else {
        &[true][..]
    } {
        if !plane(image, brightest, &mut pixels) {
            break;
        }
        let gray = Image {
            data: &pixels,
            width: image.width,
            height: image.height,
            channels: 1,
            stride: image.width,
        };
        // Complete the projection's scan before source verification can reject any read.
        let mut trial = scanner.scan_formats_inner(
            gray,
            ScanOptions {
                stop_after_first: false,
                ..options
            },
            mask,
        )?;
        verify(scanner, image, &mut trial)?;
        if trial.barcodes.is_empty() {
            continue;
        }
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
            let name = if brightest { "brightest" } else { "darkest" };
            raw["colorRecovery"] = serde_json::json!({"plane": name, "primary": base.diagnostics});
        }
        return Ok(trial);
    }
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projections_read_rgb_and_ignore_alpha_and_padding() {
        let bytes = [90, 12, 72, 0, 9, 9, 9, 3, 10, 50, 255];
        let image = Image {
            data: &bytes,
            width: 1,
            height: 2,
            channels: 4,
            stride: 7,
        };
        let mut pixels = Vec::new();
        assert!(plane(image, true, &mut pixels));
        assert_eq!(pixels, [90, 50]);
        assert!(plane(image, false, &mut pixels));
        assert_eq!(pixels, [12, 3]);
        assert!(!plane(
            Image {
                data: &[30, 30, 30],
                width: 1,
                height: 1,
                channels: 3,
                stride: 3
            },
            true,
            &mut pixels
        ));
        assert_eq!(pixels, [30]);
    }
}
