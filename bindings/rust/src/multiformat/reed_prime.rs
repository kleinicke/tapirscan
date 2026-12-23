//! Project-owned error/erasure correction over the prime fields of PDF417
//! (929) and `DotCode` (113). Both use the generator 3 and check words whose
//! roots start at its first power.
fn add<const P: usize>(a: usize, b: usize) -> usize {
    (a + b) % P
}
fn sub<const P: usize>(a: usize, b: usize) -> usize {
    (a + P - b) % P
}
fn mul<const P: usize>(a: usize, b: usize) -> usize {
    a * b % P
}
fn pow<const P: usize>(mut x: usize, mut n: usize) -> usize {
    let mut out = 1;
    while n > 0 {
        if n & 1 != 0 {
            out = mul::<P>(out, x);
        }
        x = mul::<P>(x, x);
        n >>= 1;
    }
    out
}
fn div<const P: usize>(a: usize, b: usize) -> usize {
    mul::<P>(a, pow::<P>(b, P - 2))
}
fn exp<const P: usize>(n: usize) -> usize {
    pow::<P>(3, n % (P - 1))
}
fn eval<const P: usize>(p: &[usize], x: usize) -> usize {
    p.iter().fold(0, |a, &b| add::<P>(mul::<P>(a, x), b))
}
/// Correct a PDF417 code word in place from `ecc` check words; returns the
/// number of corrected positions.
pub fn correct(code: &mut [usize], ecc: usize, erasures: &[usize]) -> Option<usize> {
    correct_in::<929>(code, ecc, erasures)
}
/// [`correct`] for the `DotCode` field.
pub fn correct_dots(code: &mut [usize], ecc: usize, erasures: &[usize]) -> Option<usize> {
    correct_in::<113>(code, ecc, erasures)
}
#[expect(
    clippy::too_many_lines,
    reason = "The Reed-Solomon correction transaction validates locator roots and magnitudes before committing corrections to the caller buffer."
)]
fn correct_in<const P: usize>(code: &mut [usize], ecc: usize, erasures: &[usize]) -> Option<usize> {
    if code.len() > P - 1
        || ecc >= code.len()
        || erasures.len() > ecc
        || code.iter().any(|&n| n >= P)
    {
        return None;
    }
    let synd: Vec<_> = (1..=ecc).map(|i| eval::<P>(code, exp::<P>(i))).collect();
    if synd.iter().all(|&x| x == 0) {
        return Some(0);
    }
    let mut reduced = synd.clone();
    for &i in erasures {
        if i >= code.len() {
            return None;
        }
        let x = exp::<P>(code.len() - 1 - i);
        for j in 0..reduced.len() - 1 {
            reduced[j] = sub::<P>(reduced[j + 1], mul::<P>(x, reduced[j]));
        }
        reduced.pop();
    }
    let nsynd = reduced.len();
    let mut c = vec![0; nsynd + 1];
    c[0] = 1;
    let mut b = c.clone();
    let mut degree = 0;
    let mut shift = 1;
    let mut previous = 1;
    for n in 0..nsynd {
        let mut discrepancy = reduced[n];
        for i in 1..=degree {
            discrepancy = add::<P>(discrepancy, mul::<P>(c[i], reduced[n - i]));
        }
        if discrepancy == 0 {
            shift += 1;
            continue;
        }
        let old = c.clone();
        let factor = div::<P>(discrepancy, previous);
        for j in 0..=nsynd - shift {
            c[j + shift] = sub::<P>(c[j + shift], mul::<P>(factor, b[j]));
        }
        if 2 * degree <= n {
            degree = n + 1 - degree;
            b = old;
            previous = discrepancy;
            shift = 1;
        } else {
            shift += 1;
        }
    }
    if degree * 2 + erasures.len() > ecc {
        return None;
    }
    let mut locations: Vec<usize> = (0..code.len())
        .filter(|&i| {
            let x = exp::<P>(P - 1 - (code.len() - 1 - i) % (P - 1));
            c[..=degree]
                .iter()
                .rev()
                .fold(0, |a, &b| add::<P>(mul::<P>(a, x), b))
                == 0
        })
        .collect();
    if locations.len() != degree {
        return None;
    }
    locations.extend_from_slice(erasures);
    locations.sort_unstable();
    locations.dedup();
    let n = locations.len();
    if n == 0 || n > ecc {
        return None;
    }
    // Forney magnitudes: S starts at alpha^1, so no additional field
    // power is required. Polynomial coefficients here are ascending.
    let mut locator = vec![1];
    for &i in &locations {
        let x = exp::<P>(code.len() - 1 - i);
        let mut next = vec![0; locator.len() + 1];
        for (j, &v) in locator.iter().enumerate() {
            next[j] = add::<P>(next[j], v);
            next[j + 1] = sub::<P>(next[j + 1], mul::<P>(v, x));
        }
        locator = next;
    }
    let mut omega = vec![0; n];
    for j in 0..n {
        for k in 0..=j {
            omega[j] = add::<P>(omega[j], mul::<P>(locator[k], synd[j - k]));
        }
    }
    let derivative: Vec<_> = locator
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, &v)| mul::<P>(i, v))
        .collect();
    for &i in &locations {
        let z = exp::<P>(P - 1 - (code.len() - 1 - i) % (P - 1));
        let denominator = derivative
            .iter()
            .rev()
            .fold(0, |a, &b| add::<P>(mul::<P>(a, z), b));
        if denominator == 0 {
            return None;
        }
        let numerator = omega
            .iter()
            .rev()
            .fold(0, |a, &b| add::<P>(mul::<P>(a, z), b));
        code[i] = add::<P>(code[i], div::<P>(numerator, denominator));
    }
    if (1..=ecc).any(|i| eval::<P>(code, exp::<P>(i)) != 0) {
        return None;
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encode(data: &[usize], ecc: usize) -> Vec<usize> {
        let mut generator = vec![1];
        for i in 1..=ecc {
            let mut next = vec![0; generator.len() + 1];
            for (j, &v) in generator.iter().enumerate() {
                next[j] = add::<929>(next[j], v);
                next[j + 1] = sub::<929>(next[j + 1], mul::<929>(v, exp::<929>(i)));
            }
            generator = next;
        }
        let mut work = data.to_vec();
        work.resize(data.len() + ecc, 0);
        for i in 0..data.len() {
            let factor = work[i];
            for j in 0..generator.len() {
                work[i + j] = sub::<929>(work[i + j], mul::<929>(factor, generator[j]));
            }
        }
        let mut out = data.to_vec();
        out.extend(work[data.len()..].iter().map(|&v| sub::<929>(0, v)));
        out
    }
    #[test]
    fn restores_errors_and_erasures_to_capacity() {
        for ecc in [2, 4, 8, 16, 32] {
            let data: Vec<_> = (0..50).map(|i| (i * 73 + 19) % 929).collect();
            let original = encode(&data, ecc);
            assert!((1..=ecc).all(|i| eval::<929>(&original, exp::<929>(i)) == 0));
            for erased in 0..=ecc {
                let errors = (ecc - erased) / 2;
                let mut damaged = original.clone();
                let positions: Vec<_> = (0..erased).map(|i| i * 2).collect();
                for &i in &positions {
                    damaged[i] = 0;
                }
                for i in 0..errors {
                    let at = damaged.len() - 1 - i;
                    damaged[at] = add::<929>(damaged[at], i + 57);
                }
                assert!(
                    correct(&mut damaged, ecc, &positions).is_some(),
                    "ecc={ecc}, erasures={erased}"
                );
                assert_eq!(damaged, original);
            }
        }
    }
}
