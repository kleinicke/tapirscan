//! Reed–Solomon check words over GF(2^m) and over the prime field GF(929).

/// GF(2^m) defined by a primitive polynomial (with the x^m term).
pub(crate) struct Gf {
    exp: Vec<u16>,
    log: Vec<u16>,
    size: usize,
}

impl Gf {
    pub(crate) fn new(bits: u32, poly: u32) -> Self {
        let size = 1usize << bits;
        let mut exp = vec![0u16; size * 2];
        let mut log = vec![0u16; size];
        let mut x = 1u32;
        for (i, e) in exp.iter_mut().enumerate().take(size - 1) {
            *e = u16::try_from(x).unwrap_or(0);
            log[x as usize] = u16::try_from(i).unwrap_or(0);
            x <<= 1;
            if x as usize >= size {
                x ^= poly;
            }
        }
        for i in size - 1..size * 2 {
            exp[i] = exp[i - (size - 1)];
        }
        Self { exp, log, size }
    }

    #[inline]
    pub(crate) fn mul(&self, a: u16, b: u16) -> u16 {
        if a == 0 || b == 0 {
            0
        } else {
            self.exp[usize::from(self.log[usize::from(a)]) + usize::from(self.log[usize::from(b)])]
        }
    }

    pub(crate) fn alpha(&self, power: usize) -> u16 {
        self.exp[power % (self.size - 1)]
    }

    /// Generator polynomial (highest degree first, leading 1 omitted) with
    /// roots alpha^first .. alpha^(first + n - 1).
    pub(crate) fn generator(&self, n: usize, first: usize) -> Vec<u16> {
        let mut g = vec![1u16];
        for i in 0..n {
            let root = self.alpha(first + i);
            let mut next = vec![0u16; g.len() + 1];
            for (j, &c) in g.iter().enumerate() {
                next[j] ^= c;
                next[j + 1] ^= self.mul(c, root);
            }
            g = next;
        }
        g.remove(0);
        g
    }

    /// `n` check words for `data` (highest degree first), as appended to the data.
    pub(crate) fn encode(&self, data: &[u16], n: usize, first: usize) -> Vec<u16> {
        let g = self.generator(n, first);
        let mut rem = vec![0u16; n];
        for &d in data {
            let factor = d ^ rem[0];
            rem.remove(0);
            rem.push(0);
            for (r, &c) in rem.iter_mut().zip(&g) {
                *r ^= self.mul(c, factor);
            }
        }
        rem
    }

    pub(crate) fn encode_u8(&self, data: &[u8], n: usize, first: usize) -> Vec<u8> {
        let data: Vec<u16> = data.iter().map(|&d| u16::from(d)).collect();
        self.encode(&data, n, first)
            .into_iter()
            .map(|v| u8::try_from(v).unwrap_or(0))
            .collect()
    }
}

/// PDF417 error correction: `n` check words over GF(929), generator roots 3^1..3^n.
pub(crate) fn pdf417_ecc(data: &[u16], n: usize) -> Vec<u16> {
    const P: u32 = 929;
    let mut g = vec![1u32];
    let mut root = 1u32;
    for _ in 0..n {
        root = root * 3 % P;
        let mut next = vec![0u32; g.len() + 1];
        for (j, &c) in g.iter().enumerate() {
            next[j] = (next[j] + c) % P;
            next[j + 1] = (next[j + 1] + P - c * root % P) % P;
        }
        g = next;
    }
    // g is monic, highest degree first: g[0] = 1.
    let mut rem = vec![0u32; n];
    for &d in data {
        let factor = (u32::from(d) + rem[0]) % P;
        rem.remove(0);
        rem.push(0);
        for (r, &c) in rem.iter_mut().zip(&g[1..]) {
            *r = (*r + P - factor * c % P) % P;
        }
    }
    rem.into_iter()
        .map(|r| u16::try_from((P - r) % P).unwrap_or(0))
        .collect()
}
