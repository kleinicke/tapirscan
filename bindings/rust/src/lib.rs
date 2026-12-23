//! The scanner engine: one scan of a whole image in a mode chosen per scan.
#![forbid(unsafe_code)]
mod fast_linear;
mod format_registry;
pub mod formats;
mod geometry;
mod linear_duplicates;
mod matrix_frontend;
mod pipeline;
mod read;
#[path = "pipeline/segment_voting.rs"]
mod segment_voting;
mod signal_recovery;
mod texture;
mod timer;
pub use barcode_multiformat::outline::{Proposal, Quad};
pub use barcode_multiformat::sampling::{Error, ImageView};

#[derive(Clone, Copy)]
pub struct Image<'a> {
    pub data: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    pub stride: usize,
}
impl<'a> Image<'a> {
    /// The pixels as the core readers take them; both sides must be at least three pixels.
    pub(crate) fn view(self) -> std::result::Result<ImageView<'a>, Error> {
        let view = ImageView::new(
            self.data,
            self.width,
            self.height,
            self.channels,
            self.stride,
        )?;
        if self.width < 3 || self.height < 3 {
            return Err(Error::Parameters);
        }
        Ok(view)
    }

    /// Luminance as a binary fraction: all weighted terms and their sum are exact integers below 65536.
    #[inline]
    pub(crate) fn fixed_luminance(self, offset: usize) -> f64 {
        if self.channels == 1 {
            f64::from(self.data[offset])
        } else {
            f64::from(
                77 * u32::from(self.data[offset])
                    + 150 * u32::from(self.data[offset + 1])
                    + 29 * u32::from(self.data[offset + 2]),
            ) / 256.
        }
    }
    /// Edge-clamped bilinear [`Self::fixed_luminance`] at the source position (`x`, `y`).
    #[inline]
    pub(crate) fn bilinear_luminance(self, x: f64, y: f64) -> f64 {
        use barcode_multiformat::numeric::{f64_usize, usize_f64};
        let x = x.clamp(0., usize_f64(self.width - 1));
        let y = y.clamp(0., usize_f64(self.height - 1));
        let (x0, y0) = (f64_usize(x), f64_usize(y));
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - usize_f64(x0), y - usize_f64(y0));
        let at = |x: usize, y: usize| self.fixed_luminance(y * self.stride + x * self.channels);
        (at(x0, y0) * (1. - fx) + at(x1, y0) * fx) * (1. - fy)
            + (at(x0, y1) * (1. - fx) + at(x1, y1) * fx) * fy
    }
}
/// How much work a scan may take. High is a Medium scan of the image and of altered copies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effort {
    /// One bounded pass for live frames, which reads linear formats in `fast_linear`.
    Low,
    #[default]
    Medium,
}

impl Effort {
    /// Whether this is Medium. A constant in builds without it, which drops its passes.
    #[inline]
    pub(crate) const fn is_medium(self) -> bool {
        cfg!(feature = "mode-medium") && matches!(self, Self::Medium)
    }

    pub(crate) const fn name(self) -> &'static str {
        if self.is_medium() { "medium" } else { "low" }
    }

    /// The detector limits of the 2D readers.
    pub(crate) const fn detector(self) -> barcode_multiformat::DetectorMode {
        barcode_multiformat::DetectorMode::Scanner(self.is_medium() as usize)
    }

    /// A scan with the 2D readers of `mask` at the reader effort `level`.
    pub(crate) const fn request(self, mask: u64, level: usize) -> barcode_multiformat::Request {
        barcode_multiformat::Request {
            mask,
            effort: level,
            mode: self.detector(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent effort and output controls are not mutually exclusive states."
)]
pub struct ScanOptions {
    pub effort: Effort,
    /// Permit early termination at an accepted stage boundary.
    pub stop_after_first: bool,
    /// Report the regions left unread.
    pub include_regions: bool,
    pub retain_diagnostics: bool,
    /// Run the formats of one scan on separate threads where the host allows it.
    /// Results are identical either way; WebAssembly always scans on one thread.
    pub parallel: bool,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            effort: Effort::default(),
            stop_after_first: false,
            include_regions: false,
            retain_diagnostics: false,
            parallel: true,
        }
    }
}
/// Linear reads of the first boxes that mark a sheet of symbols, whose further boxes
/// are then decoded too.
pub(crate) const SHEET_READS: usize = 8;

#[derive(Default)]
pub struct Scanner {
    localizer: barcode_multiformat::stripes::Detector,
    additional_gray: Vec<u8>,
    fast_profiles: barcode_multiformat::fast_profile::Sampler,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn integer_luminance_preserves_all_rgb_triples() {
        for red in 0..=255_u8 {
            for green in 0..=255_u8 {
                for blue in 0..=255_u8 {
                    let data = [red, green, blue];
                    let image = Image {
                        data: &data,
                        width: 1,
                        height: 1,
                        channels: 3,
                        stride: 3,
                    };
                    let expected =
                        (77. * f64::from(red) + 150. * f64::from(green) + 29. * f64::from(blue))
                            / 256.;
                    assert_eq!(image.fixed_luminance(0).to_bits(), expected.to_bits());
                }
            }
        }
    }
}
