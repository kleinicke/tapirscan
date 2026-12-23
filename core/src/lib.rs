//! Production scanner kernels. Select one effort mode at compile time.
//! Algorithm changes are made directly in this tree.
pub mod ean;
pub mod fast_profile;
#[doc(hidden)]
pub mod numeric;
pub mod oriented;
pub mod qr_frontend;
pub mod qr_grid;
pub mod run_ean;
pub mod sampling;
pub mod scan;
pub mod short_widths;

// The find-all retail scanner with its localizer and physical-instance
// reconciliation. Only Medium runs it.
#[cfg(not(feature = "mode-low"))]
pub mod association;
#[cfg(not(feature = "mode-low"))]
pub mod candidate_scanner;
#[cfg(not(feature = "mode-low"))]
pub mod frame;
#[cfg(not(feature = "mode-low"))]
mod geometry;
#[cfg(not(feature = "mode-low"))]
pub(crate) mod guard_bias;
#[cfg(not(feature = "mode-low"))]
pub mod identity;
#[cfg(not(feature = "mode-low"))]
pub(crate) mod invalid_visual;
#[cfg(not(feature = "mode-low"))]
pub mod local_signal;
#[cfg(not(feature = "mode-low"))]
mod lowres;
#[cfg(not(feature = "mode-low"))]
pub mod multi_profile;
#[cfg(not(feature = "mode-low"))]
pub mod multi_scan;
#[cfg(not(feature = "mode-low"))]
pub(crate) mod partial_symbol;
#[cfg(not(feature = "mode-low"))]
pub mod profile;
#[cfg(not(feature = "mode-low"))]
pub mod region_json;
#[cfg(not(feature = "mode-low"))]
pub mod region_scan;
#[cfg(not(feature = "mode-low"))]
pub(crate) mod retail_pipeline;
#[cfg(not(feature = "mode-low"))]
pub mod run_profile;
#[cfg(not(feature = "mode-low"))]
pub mod shear;
#[cfg(not(feature = "mode-low"))]
pub mod stripes;
#[cfg(not(feature = "mode-low"))]
pub mod transition;

/// The short retail formats, EAN-8 and UPC-E, read by their own retail stages.
#[cfg(not(feature = "mode-low"))]
pub(crate) const SHORT_RETAIL: u64 =
    barcode_multiformat::formats::EAN8 | barcode_multiformat::formats::UPCE;
