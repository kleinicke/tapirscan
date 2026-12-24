//! The scanner engine: one scan of a whole image in a mode chosen per scan.
#![forbid(unsafe_code)]
mod even_light;
mod fast_linear;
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
pub use crate::multiformat::outline::{Proposal, Quad};
use crate::multiformat::sampling::Gray;
use crate::multiformat::{DetectorMode, Request, fast_profile, stripes};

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
    pub(crate) const fn detector(self) -> DetectorMode {
        DetectorMode::Scanner(self.is_medium() as usize)
    }

    /// A scan with the 2D readers of `mask` at the reader effort `level`.
    pub(crate) const fn request(self, mask: u64, level: usize) -> Request {
        Request {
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
    /// Other symbols of the image are read already: leave out the steps for an image in
    /// which nothing at all is read.
    pub partly_read: bool,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            effort: Effort::default(),
            stop_after_first: false,
            include_regions: false,
            retain_diagnostics: false,
            parallel: true,
            partly_read: false,
        }
    }
}
/// Linear reads of the first boxes that mark a sheet of symbols, whose further boxes
/// are then decoded too.
pub(crate) const SHEET_READS: usize = 8;

#[derive(Default)]
pub struct Scanner {
    localizer: stripes::Detector,
    fast_profiles: fast_profile::Sampler,
    /// Boxes of the image whose gray levels read no bar code other than EAN/UPC.
    gray_misses: Vec<Quad>,
}
