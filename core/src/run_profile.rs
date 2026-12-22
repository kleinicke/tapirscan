//! The EAN-13 read that the run decoders report.
#![forbid(unsafe_code)]
#[derive(Clone, Copy, Debug)]
pub struct Read {
    pub digits: [u8; 13],
    pub left: f64,
    pub right: f64,
    pub cost: f32,
    pub gap: f32,
}
