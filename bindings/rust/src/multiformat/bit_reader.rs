//! Bit readers over the corrected data of a symbol: [`BitReader`] for codewords
//! of eight bits, [`Bits`] for streams already split into single bits.

/// Reads a byte stream from the most significant bit on, up to an end position.
#[derive(Clone, Copy)]
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    at: usize,
    end: usize,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self::with_end(data, data.len() * 8)
    }

    /// A reader of the first `bits` bits, for a stream whose last codeword is shorter.
    pub(crate) fn with_end(data: &'a [u8], bits: usize) -> Self {
        Self {
            data,
            at: 0,
            end: bits.min(data.len() * 8),
        }
    }

    /// The number of bits read so far.
    pub(crate) fn position(&self) -> usize {
        self.at
    }

    pub(crate) fn remaining(&self) -> usize {
        self.end - self.at
    }

    /// The value of the next `n` bits, or nothing, and nothing consumed, if fewer are left.
    pub(crate) fn take(&mut self, n: usize) -> Option<usize> {
        if n > self.remaining() {
            return None;
        }
        let mut value = 0;
        for _ in 0..n {
            value = value << 1 | usize::from(self.data[self.at / 8] >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(value)
    }
}

/// Reads single bits, the most significant first.
pub(crate) struct Bits<'a> {
    data: &'a [bool],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [bool]) -> Self {
        Self { data, at: 0 }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.at
    }

    /// The value of the next `n` bits, or nothing if fewer are left.
    pub(crate) fn peek(&self, n: usize) -> Option<usize> {
        let next = self.data.get(self.at..self.at + n)?;
        Some(next.iter().fold(0, |v, &b| (v << 1) | usize::from(b)))
    }

    /// [`Self::peek`] which consumes what it returns.
    pub(crate) fn take(&mut self, n: usize) -> Option<usize> {
        let v = self.peek(n)?;
        self.at += n;
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::{BitReader, Bits};

    #[test]
    fn single_bits_stop_at_the_end() {
        let mut bits = Bits::new(&[true, false, true, true]);
        assert_eq!(bits.peek(3), Some(0b101));
        assert_eq!(bits.take(3), Some(0b101));
        assert_eq!(bits.take(2), None);
        assert_eq!(
            (bits.remaining(), bits.take(1), bits.take(1)),
            (1, Some(1), None)
        );
    }

    #[test]
    fn reads_across_bytes_and_stops_at_its_end() {
        let mut bits = BitReader::with_end(&[0b1010_1100, 0b0101_0000], 12);
        assert_eq!(bits.take(3), Some(0b101));
        assert_eq!(bits.take(7), Some(0b011_0001));
        assert_eq!(bits.take(3), None);
        assert_eq!((bits.position(), bits.remaining()), (10, 2));
        assert_eq!(bits.take(2), Some(0b01));
        assert_eq!(bits.take(1), None);
    }
}
