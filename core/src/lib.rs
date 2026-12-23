//! Production scanner kernels. Select one effort mode at compile time.
//! Algorithm changes are made directly in this tree.
pub mod ean;
pub mod fast_profile;
#[doc(hidden)]
pub mod numeric;
pub mod outline;
pub mod qr_frontend;
pub mod qr_grid;
pub mod sampling;

// Medium looks for boxes of stripes that the segment vote misses and shears its first box.
#[cfg(not(feature = "mode-low"))]
pub mod shear;
#[cfg(not(feature = "mode-low"))]
pub mod stripes;
