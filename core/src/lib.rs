//! Production scanner kernels. Select one effort mode at compile time.
//! Algorithm changes are made directly in this tree.
use barcode_multiformat::formats::{EAN8, UPCE};
/// The short retail formats, EAN-8 and UPC-E, read by their own retail stages.
pub(crate) const SHORT_RETAIL: u64 = EAN8 | UPCE;
pub mod association;
pub mod ean;
#[doc(hidden)]
pub mod numeric;
pub mod oriented;
pub mod profile;
pub mod run_ean;
pub mod run_profile;
pub mod sampling;
pub mod scan;

// Selected find-all scanner and physical-instance reconciliation.
pub mod candidate_scanner;
pub mod frame;
mod geometry;
pub mod identity;

pub(crate) mod invalid_visual;
pub mod local_signal;
pub mod multi_profile;
pub mod multi_scan;
pub mod region_json;
pub mod region_scan;
pub(crate) mod retail_pipeline;
mod scanner_clock;
pub mod shear;

pub mod stripes;
pub mod transition;

pub mod fast_profile;

pub mod qr_frontend;

pub mod qr_grid;

#[cfg(not(feature = "mode-low"))]
mod lowres;
