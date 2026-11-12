/// Growable big-endian bit string.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Bits {
    pub(crate) bits: Vec<bool>,
}

impl Bits {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Append the low `count` bits of `value`, most significant first.
    pub(crate) fn push(&mut self, value: u32, count: usize) {
        for i in (0..count).rev() {
            self.bits.push((value >> i) & 1 == 1);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.bits.len()
    }

    /// Bits packed into `width`-bit words, most significant first; the last
    /// word is padded with zeros.
    pub(crate) fn words(&self, width: usize) -> Vec<u32> {
        self.bits
            .chunks(width)
            .map(|chunk| {
                let mut v = 0u32;
                for i in 0..width {
                    v = (v << 1) | u32::from(chunk.get(i).copied().unwrap_or(false));
                }
                v
            })
            .collect()
    }
}
