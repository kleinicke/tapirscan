//! A localized region, not a confirmed barcode instance.
#![forbid(unsafe_code)]
use crate::scan::Quad;
#[derive(Clone, Copy, Debug)]
pub struct Proposal {
    pub polygon: Quad,
    pub score: f64,
}
