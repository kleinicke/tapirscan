//! Bounded source contrast recovery for selected matrix readers.

/// A copy of a crop that the retries of pending matrix regions read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CropCopy {
    Plain,
    Sharpened,
    /// Doubled in width and height.
    Doubled,
}

impl CropCopy {
    /// Every copy, in reading order.
    pub(crate) const ALL: &'static [Self] = &[Self::Plain, Self::Sharpened, Self::Doubled];
}

/// How [`region_retries`] reads a region's crop: the reader formats, the detector mode
/// (`formats::scan_reader`) and the copies, in order.
pub(crate) struct CropReader {
    pub mask: u64,
    pub mode: barcode_multiformat::DetectorMode,
    pub copies: &'static [CropCopy],
}

/// The crop window of `region` in a `width` x `height` frame (`crop_bounds`), unless it
/// is thinner than 3 pixels, larger than 262,144 pixels or than `budget`.
pub(crate) fn crop_window(
    region: &barcode_multiformat::regions::Region,
    [width, height]: [usize; 2],
    budget: usize,
) -> Option<[usize; 4]> {
    let window @ [x0, y0, x1, y1] = crop_bounds(region, width, height)?;
    let (w, h) = (x1 - x0, y1 - y0);
    (w.min(h) >= 3 && w * h <= 262_144 && w * h <= budget).then_some(window)
}

/// Crop retries of `region` on its crop `window` of a frame `width` pixels wide, one scan
/// per copy read until one reads the region.
pub(crate) fn region_retries(
    pixels: &[u8],
    width: usize,
    [x0, y0, x1, y1]: [usize; 4],
    region: &barcode_multiformat::regions::Region,
    reader: &CropReader,
) -> Vec<barcode_multiformat::Scan> {
    let (w, h) = (x1 - x0, y1 - y0);
    let mut crop = Vec::with_capacity(w * h);
    for y in y0..y1 {
        crop.extend_from_slice(&pixels[y * width + x0..y * width + x1]);
    }
    let mut output = Vec::new();
    for &copy in reader.copies {
        let (image, scale) = match copy {
            CropCopy::Plain => (crop.clone(), 1),
            CropCopy::Sharpened => (barcode_multiformat::qr_enhance::sharpen(&crop, w, h), 1),
            CropCopy::Doubled => (double(&crop, w, h), 2),
        };
        let request = barcode_multiformat::Request {
            mask: reader.mask,
            effort: 1,
            mode: reader.mode,
        };
        let mut retry = crate::formats::scan_reader(&image, [w * scale, h * scale], request);
        retry.barcodes.retain(|r| {
            !(reader.mask == barcode_multiformat::formats::AZTEC
                && r.text.len() == 3
                && r.text.bytes().all(|v| v.is_ascii_digit()))
        });
        map_back(
            &mut retry,
            1. / barcode_multiformat::numeric::usize_f32(scale),
            x0,
            y0,
        );
        let done = retry
            .barcodes
            .iter()
            .any(|r| covered(region.polygon, r.polygon));
        retry.unfinished = true;
        output.push(retry);
        if done {
            break;
        }
    }
    output
}

/// The crop of `region` in a `width` x `height` frame: its bounding box grown by a fifth
/// of its longer side plus 8 pixels, clamped to the frame, as `[x0, y0, x1, y1]`.
pub(crate) fn crop_bounds(
    region: &barcode_multiformat::regions::Region,
    width: usize,
    height: usize,
) -> Option<[usize; 4]> {
    let mut bounds = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for point in region.polygon {
        bounds[0] = bounds[0].min(point[0]);
        bounds[1] = bounds[1].min(point[1]);
        bounds[2] = bounds[2].max(point[0]);
        bounds[3] = bounds[3].max(point[1]);
    }
    if bounds.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let pad = (bounds[2] - bounds[0]).max(bounds[3] - bounds[1]) * 0.2 + 8.;
    let x0 = barcode_multiformat::numeric::f32_usize((bounds[0] - pad).max(0.).floor()).min(width);
    let y0 = barcode_multiformat::numeric::f32_usize((bounds[1] - pad).max(0.).floor()).min(height);
    let x1 = barcode_multiformat::numeric::f32_usize((bounds[2] + pad).max(0.).ceil()).min(width);
    let y1 = barcode_multiformat::numeric::f32_usize((bounds[3] + pad).max(0.).ceil()).min(height);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some([x0, y0, x1, y1])
}

/// Scan `window` of the frame averaged down by the integer factor that fits the QR
/// frontend's [`WINDOW_MAX`](barcode_multiformat::qr_frontend::WINDOW_MAX) (at least
/// 2), with polygons in frame coordinates. A large symbol whose grid was located but
/// whose data did not decode reads from a coarser grid that blur and module noise affect
/// less.
pub(crate) fn reduced_retry(
    pixels: &[u8],
    width: usize,
    window: [usize; 4],
    mask: u64,
) -> barcode_multiformat::Scan {
    let [x0, y0, x1, y1] = window;
    let factor = (x1 - x0)
        .max(y1 - y0)
        .div_ceil(barcode_multiformat::qr_frontend::WINDOW_MAX)
        .max(2);
    let (small, w, h) =
        barcode_multiformat::qr_frontend::window_pixels(pixels, width, window, factor);
    let request = crate::Effort::Medium.request(mask, 1);
    let mut retry = crate::formats::scan_reader(&small, [w, h], request);
    map_back(
        &mut retry,
        barcode_multiformat::numeric::usize_f32(factor),
        x0,
        y0,
    );
    retry.unfinished = true;
    retry
}

/// Multiply the polygons of a scan of a scaled crop by `scale` and shift them by `(x0, y0)`
/// into frame coordinates.
fn map_back(scan: &mut barcode_multiformat::Scan, scale: f32, x0: usize, y0: usize) {
    let (dx, dy) = (
        barcode_multiformat::numeric::usize_f32(x0),
        barcode_multiformat::numeric::usize_f32(y0),
    );
    for polygon in scan
        .barcodes
        .iter_mut()
        .map(|r| &mut r.polygon)
        .chain(scan.regions.iter_mut().map(|r| &mut r.polygon))
    {
        for point in polygon {
            point[0] = point[0] * scale + dx;
            point[1] = point[1] * scale + dy;
        }
    }
}
pub(crate) fn double(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut output = vec![0; width * height * 4];
    for y in 0..height * 2 {
        let sy = y / 2;
        let ny = if y % 2 == 0 {
            sy.saturating_sub(1)
        } else {
            (sy + 1).min(height - 1)
        };
        for x in 0..width * 2 {
            let sx = x / 2;
            let nx = if x % 2 == 0 {
                sx.saturating_sub(1)
            } else {
                (sx + 1).min(width - 1)
            };
            let value = u16::from(pixels[sy * width + sx]) * 9
                + u16::from(pixels[sy * width + nx]) * 3
                + u16::from(pixels[ny * width + sx]) * 3
                + u16::from(pixels[ny * width + nx]);
            output[y * width * 2 + x] = u8::try_from((value + 8) / 16).expect("pixel fits");
        }
    }
    output
}

/// A small decoded polygon cannot hide a larger pending matrix candidate.
pub(crate) fn covered(region: [[f32; 2]; 4], decoded: [[f32; 2]; 4]) -> bool {
    let quad = decoded.map(|p| p.map(f64::from));
    region
        .into_iter()
        .all(|p| crate::formats::contains_point(p.map(f64::from), &quad))
}

#[cfg(test)]
mod tests {
    use super::double;
    use barcode_multiformat::qr_enhance::sharpen;
    #[test]
    fn constant_sources_stay_constant_at_edges() {
        for value in [0, 127, 255] {
            let pixels = vec![value; 35];
            assert_eq!(sharpen(&pixels, 7, 5), pixels);
            assert_eq!(double(&pixels, 7, 5), vec![value; 140]);
        }
    }
    #[test]
    fn doubled_source_keeps_pixel_center_alignment() {
        assert_eq!(
            double(&[0, 160], 2, 1),
            vec![0, 40, 120, 160, 0, 40, 120, 160]
        );
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::covered;
    #[test]
    fn pending_coverage_requires_every_corner_not_small_polygon_overlap() {
        let region = [[0., 0.], [20., 0.], [20., 20.], [0., 20.]];
        assert!(covered(region, region));
        assert!(!covered(
            region,
            [[5., 5.], [15., 5.], [15., 15.], [5., 15.]]
        ));
        assert!(!covered(
            region,
            [[10., 0.], [30., 0.], [30., 20.], [10., 20.]]
        ));
        assert!(covered(
            region,
            [region[0], region[3], region[2], region[1]]
        ));
    }
}
