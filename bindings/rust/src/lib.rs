//! Safe full-image facade for one compile-time-selected scanner mode.
#![forbid(unsafe_code)]
mod fast_linear;
mod format_registry;
mod geometry;
mod linear_duplicates;
#[cfg(not(feature = "low"))]
mod pipeline;
mod read;
#[path = "pipeline/segment_voting.rs"]
mod segment_voting;
mod texture;
mod timer;
pub use barcode_research_core::sampling::{Error, ImageView};
pub use barcode_research_core::outline::{Proposal, Quad};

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
        use barcode_research_core::numeric::{f64_usize, usize_f64};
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
#[derive(Clone, Copy, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent effort and output controls are not mutually exclusive states."
)]
pub struct ScanOptions {
    /// Permit early termination at an accepted stage boundary.
    pub stop_after_first: bool,
    /// Include localization proposals, search windows and per-candidate evidence.
    pub include_regions: bool,
    pub retain_diagnostics: bool,
    /// Run the formats of one scan on separate threads where the host allows it.
    /// Results are identical either way; WebAssembly always scans on one thread.
    pub parallel: bool,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            stop_after_first: false,
            include_regions: false,
            retain_diagnostics: false,
            parallel: true,
        }
    }
}
#[derive(Default)]
pub struct Scanner {
    #[cfg(not(feature = "low"))]
    localizer: barcode_research_core::stripes::Detector,
    additional_gray: Vec<u8>,
    fast_profiles: barcode_research_core::fast_profile::Sampler,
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

// Low reads every selection with a linear format in fast_linear, add-ons included, and has
// no primary retail scan. Medium must never inherit the bounded Low policy.
pub(crate) const LOW_FAST_PATH: bool = cfg!(feature = "low");

/// The compiled engine: 0 for Low, 1 for Medium.
pub const MODE_ID: u32 = if LOW_FAST_PATH { 0 } else { 1 };
pub const MODE: &str = if LOW_FAST_PATH { "low" } else { "medium" };
/// Linear reads of the first boxes that mark a sheet of symbols, whose further boxes
/// are then decoded too.
pub(crate) const SHEET_READS: usize = 8;

pub mod formats;
#[cfg(not(feature = "low"))]
mod signal_recovery;

mod matrix_frontend;
