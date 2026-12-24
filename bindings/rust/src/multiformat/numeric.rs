//! The crate's conversions between number types, with Rust's cast semantics: a float is cut
//! toward zero and saturates, NaN becomes zero, and an integer rounds to the nearest float.
#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "Every caller names the conversion it wants, which is the point of this module."
)]

/// Truncate an f32 toward zero and saturate to usize; NaN maps to zero.
#[inline]
pub const fn f32_usize(value: f32) -> usize {
    value as usize
}

/// Round a usize coordinate or count to the nearest f32.
#[inline]
pub const fn usize_f32(value: usize) -> f32 {
    value as f32
}

/// Round an f64 to the nearest f32.
#[inline]
pub const fn f64_f32(value: f64) -> f32 {
    value as f32
}

/// Truncate an f32 toward zero and saturate to isize; NaN maps to zero.
#[inline]
pub const fn f32_isize(value: f32) -> isize {
    value as isize
}

/// Round an isize coordinate or count to the nearest f32.
#[inline]
pub const fn isize_f32(value: isize) -> f32 {
    value as f32
}

/// Truncate an f32 toward zero and saturate to u8; NaN maps to zero.
#[inline]
pub const fn f32_u8(value: f32) -> u8 {
    value as u8
}

/// The low 16 bits of a word.
#[inline]
pub const fn usize_u16(value: usize) -> u16 {
    value as u16
}

/// The low 32 bits of a word.
#[inline]
pub const fn usize_u32(value: usize) -> u32 {
    value as u32
}

/// A word as a place in memory.
#[inline]
pub const fn u64_usize(value: u64) -> usize {
    value as usize
}

/// Round a usize coordinate or count to the nearest f64.
#[inline]
pub const fn usize_f64(value: usize) -> f64 {
    value as f64
}

/// Truncate an f32 toward zero and saturate to i32; NaN maps to zero.
#[inline]
pub const fn f32_i32(value: f32) -> i32 {
    value as i32
}

/// Round an i32 sum to the nearest f32.
#[inline]
pub const fn i32_f32(value: i32) -> f32 {
    value as f32
}

/// The two's complement of a sign-extended offset.
#[inline]
pub const fn i32_usize(value: i32) -> usize {
    value as usize
}

/// Round a u64 coordinate or count to the nearest f64.
#[inline]
pub const fn u64_f64(value: u64) -> f64 {
    value as f64
}

/// Truncate an f64 toward zero and saturate to isize; NaN maps to zero.
#[inline]
pub const fn f64_isize(value: f64) -> isize {
    value as isize
}

/// Round an isize coordinate or count to the nearest f64.
#[inline]
pub const fn isize_f64(value: isize) -> f64 {
    value as f64
}

/// Truncate an f64 toward zero and saturate to u8; NaN maps to zero.
#[inline]
#[cfg(test)]
pub const fn f64_u8(value: f64) -> u8 {
    value as u8
}

/// Truncate an f64 toward zero and saturate to usize; NaN maps to zero.
#[inline]
pub const fn f64_usize(value: f64) -> usize {
    value as usize
}

/// Truncate an f64 toward zero and saturate to i64; NaN maps to zero.
#[inline]
pub const fn f64_i64(value: f64) -> i64 {
    value as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_indices_truncate_and_saturate() {
        assert_eq!(f32_usize(-3.75), 0);
        assert_eq!(f32_usize(f32::NAN), 0);
        assert_eq!(f32_usize(f32::NEG_INFINITY), 0);
        assert_eq!(f32_usize(f32::INFINITY), usize::MAX);
        assert_eq!(f32_usize(3.99), 3);
    }

    #[test]
    fn coordinate_rounding_uses_nearest_even_and_preserves_signed_zero() {
        assert_eq!(usize_f32(16_777_217).to_bits(), 16_777_216f32.to_bits());
        assert_eq!(usize_f32(16_777_219).to_bits(), 16_777_220f32.to_bits());
        assert_eq!(f64_f32(-0.).to_bits(), (-0f32).to_bits());
        assert!(f64_f32(f64::MAX).is_infinite());
        assert!(f64_f32(f64::NAN).is_nan());
    }

    #[test]
    fn signed_offsets_keep_their_wrapping_word_representation() {
        assert_eq!(i32_usize(-1), usize::MAX);
        assert_eq!(i32_usize(-2).wrapping_add(2), 0);
        assert_eq!(i32_usize(i32::MIN).wrapping_add(2_147_483_648), 0);
    }

    #[test]
    fn payload_words_wrap_but_sample_bytes_saturate() {
        assert_eq!(usize_u16(65_537), 1);
        assert_eq!(usize_u32(0xffff_ffff), u32::MAX);
        assert_eq!(f32_u8(256.), 255);
        assert_eq!(f32_u8(-1.), 0);
        assert_eq!(f32_i32(-3.99), -3);
    }

    #[test]
    fn byte_samples_saturate_instead_of_wrapping() {
        assert_eq!(f64_u8(-1.), 0);
        assert_eq!(f64_u8(255.99), 255);
        assert_eq!(f64_u8(256.), 255);
        assert_eq!(f64_u8(f64::NAN), 0);
    }
}
