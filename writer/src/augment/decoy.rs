//! Barcode-like patches that are not codes: bar runs of random widths, even
//! zebra stripes, random cell grids, nested squares, EAN-13 bars with a wrong
//! check digit, QR-like and Data Matrix-like grids with broken finders, and
//! lines of text. They test that a reader finds nothing there.

use super::filters::Planes;
use super::rng::{Rng, mix};
use crate::render::luma_f;

#[derive(Clone, Copy)]
enum Pattern {
    /// Bars and gaps of random width (like a 1D code without its structure).
    Bars,
    /// Even stripes.
    Zebra,
    /// Random dark and light cells (like a 2D matrix without finders).
    Cells,
    /// Concentric square rings (like a bullseye or finder pattern alone).
    Rings,
    /// EAN-13 bars, guards and parity as they should be, with a wrong check
    /// digit.
    Guarded,
    /// Random cells with three corner squares of evenly alternating rings,
    /// not the 1:1:3:1:1 of a QR finder.
    QrLike,
    /// Random cells inside a solid L, with solid edges where the timing
    /// pattern should alternate.
    MatrixLike,
    /// Lines of letter-like glyphs.
    Text,
}

/// Ink of a letter-like glyph on a 5 x 7 cell grid: two to four strokes
/// (stems, bars, a diagonal) picked by `seed`.
pub(crate) fn glyph(seed: u64, x: usize, y: usize) -> bool {
    let h = mix(seed);
    let strokes = 2 + (h % 3) as u32;
    let mut on = false;
    for i in 0..strokes {
        let pick = (h >> (8 + 4 * i)) & 7;
        on |= match pick {
            0 => x == 0,
            1 => x == 4,
            2 => x == 2,
            3 => y == 0,
            4 => y == 3,
            5 => y == 6,
            6 => x * 3 == (6 - y) * 2,
            _ => x * 3 == y * 2,
        };
    }
    on
}

/// Cells of a text block: `cols` x `rows` glyphs of 5 x 7 with one cell
/// between letters, three between lines and some letters left out as word
/// gaps.
fn text_cells(cols: usize, rows: usize, rng: &mut Rng) -> (Vec<bool>, usize) {
    let (gw, gh) = (cols * 6, rows * 10);
    let mut cells = vec![false; gw * gh];
    for r in 0..rows {
        // Ragged line ends, like set text.
        let len = cols - rng.below(cols / 3 + 1);
        for c in 0..len {
            if rng.chance(0.18) {
                continue;
            }
            let seed = rng.next_u64();
            for y in 0..7 {
                for x in 0..5 {
                    cells[(r * 10 + y) * gw + c * 6 + x] = glyph(seed, x, y);
                }
            }
        }
    }
    (cells, gw)
}

/// EAN-13 module row with guards, a valid parity sequence and a wrong
/// check digit: everything a reader checks before the checksum passes.
fn guarded(rng: &mut Rng) -> Vec<bool> {
    // L-code digits as module patterns; R is L inverted, G is R reversed.
    const L: [u8; 10] = [
        0b000_1101, 0b001_1001, 0b001_0011, 0b011_1101, 0b010_0011, 0b011_0001, 0b010_1111,
        0b011_1011, 0b011_0111, 0b000_1011,
    ];
    // Left-half parity per first digit, G = 1, first left digit highest.
    const PARITY: [u8; 10] = [
        0b00_0000, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001, 0b01_1100, 0b01_0101,
        0b01_0110, 0b01_1010,
    ];
    let bits = |code: u8| (0..7).rev().map(move |i| code >> i & 1 == 1);
    let reverse = |code: u8| (0..7).fold(0u8, |r, i| r << 1 | (code >> i & 1));
    let mut digits: Vec<usize> = (0..12).map(|_| rng.below(10)).collect();
    let sum: usize = digits
        .iter()
        .enumerate()
        .map(|(i, &d)| if i % 2 == 1 { 3 * d } else { d })
        .sum();
    let check = (10 - sum % 10) % 10;
    digits.push((check + 1 + rng.below(9)) % 10);
    let parity = PARITY[digits[0]];
    let mut m: Vec<bool> = vec![false; 9];
    m.extend([true, false, true]);
    for (k, &d) in digits[1..7].iter().enumerate() {
        let code = L[d];
        let g = parity >> (5 - k) & 1 == 1;
        m.extend(bits(if g { reverse(!code & 0x7f) } else { code }));
    }
    m.extend([false, true, false, true, false]);
    for &d in &digits[7..] {
        m.extend(bits(!L[d] & 0x7f));
    }
    m.extend([true, false, true]);
    m.extend([false; 9]);
    m
}

/// Random cells of an `n` x `n` matrix symbol with broken finders.
fn matrix_like(n: usize, qr: bool, rng: &mut Rng) -> Vec<bool> {
    let mut cells: Vec<bool> = (0..n * n).map(|_| rng.chance(0.5)).collect();
    if qr {
        // Three 7 x 7 squares of one-module rings with a light separator.
        for (ox, oy) in [(0, 0), (n - 8, 0), (0, n - 8)] {
            for y in 0..8isize {
                for x in 0..8isize {
                    // Position in the square, its separator towards the inside.
                    let (lx, ly) = (
                        if ox == 0 { x } else { x - 1 },
                        if oy == 0 { y } else { y - 1 },
                    );
                    let band = (lx - 3).abs().max((ly - 3).abs());
                    cells[(oy + y.unsigned_abs()) * n + ox + x.unsigned_abs()] = band % 2 == 1;
                }
            }
        }
    } else {
        for i in 0..n {
            // The solid L, then solid instead of alternating opposite edges.
            cells[i * n] = true;
            cells[(n - 1) * n + i] = true;
            cells[i] = true;
            cells[i * n + n - 1] = true;
        }
    }
    cells
}

struct Patch {
    centre: (f32, f32),
    size: (f32, f32),
    cos: f32,
    sin: f32,
    unit: f32,
    pattern: Pattern,
    /// Bar edges in units from the left, for `Bars`.
    edges: Vec<f32>,
    /// Dark cells, row by row, `grid_width` per row (one row for bars).
    cells: Vec<bool>,
    grid_width: usize,
    seed: u64,
    dark: [f32; 3],
    light: [f32; 3],
}

impl Patch {
    /// Canvas corners: top-left, top-right, bottom-right, bottom-left.
    fn corners(&self) -> [(f32, f32); 4] {
        let (hw, hh) = (self.size.0 / 2.0, self.size.1 / 2.0);
        [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].map(|(x, y)| {
            (
                self.centre.0 + x * self.cos - y * self.sin,
                self.centre.1 + x * self.sin + y * self.cos,
            )
        })
    }

    /// Color at a canvas point, or `None` outside the patch.
    fn at(&self, p: (f32, f32)) -> Option<[f32; 3]> {
        let (dx, dy) = (p.0 - self.centre.0, p.1 - self.centre.1);
        let u = dx * self.cos + dy * self.sin + self.size.0 / 2.0;
        let v = -dx * self.sin + dy * self.cos + self.size.1 / 2.0;
        if u < 0.0 || v < 0.0 || u >= self.size.0 || v >= self.size.1 {
            return None;
        }
        let (a, b) = (u / self.unit, v / self.unit);
        let dark = match self.pattern {
            Pattern::Bars => self.edges.partition_point(|&e| e <= a) % 2 == 1,
            Pattern::Zebra => (a as usize).is_multiple_of(2),
            Pattern::Cells => mix(self.seed ^ ((a as u64) << 32 | b as u64)) & 1 == 1,
            Pattern::Rings => {
                let (cx, cy) = (self.size.0 / 2.0 / self.unit, self.size.1 / 2.0 / self.unit);
                ((a - cx).abs().max((b - cy).abs()) as usize).is_multiple_of(2)
            }
            Pattern::Guarded => self.cells[a as usize],
            Pattern::QrLike | Pattern::MatrixLike | Pattern::Text => {
                // A light margin of two units around the grid.
                let (x, y) = (a - 2.0, b - 2.0);
                x >= 0.0
                    && y >= 0.0
                    && (x as usize) < self.grid_width
                    && self
                        .cells
                        .get(y as usize * self.grid_width + x as usize)
                        .copied()
                        .unwrap_or(false)
            }
        };
        Some(if dark { self.dark } else { self.light })
    }
}

/// Draw up to `count` patches in free places (away from `placed` boxes and
/// each other) and return their corners; patches that find no room are
/// skipped.
pub(crate) fn draw(
    img: &mut Planes,
    placed: &[(f32, f32, f32, f32)],
    count: usize,
    rng: &mut Rng,
) -> Vec<[(f32, f32); 4]> {
    let (cw, ch) = (img.width as f32, img.height as f32);
    let mut taken = placed.to_vec();
    let mut out = Vec::new();
    for _ in 0..count {
        let pattern = [
            Pattern::Bars,
            Pattern::Zebra,
            Pattern::Cells,
            Pattern::Rings,
            Pattern::Guarded,
            Pattern::QrLike,
            Pattern::MatrixLike,
            Pattern::Text,
        ][rng.below(8)];
        let mut unit = rng.range(1.5, 5.0);
        let extent = cw.min(ch) * rng.range(0.08, 0.25);
        let mut edges = Vec::new();
        let (mut cells, mut grid_width) = (Vec::new(), 0);
        let size = match pattern {
            Pattern::Bars | Pattern::Zebra => (extent, extent * rng.range(0.3, 1.0)),
            Pattern::Cells | Pattern::Rings => (extent, extent),
            Pattern::Guarded => {
                cells = guarded(rng);
                unit = rng.range(1.6, 3.5);
                let w = cells.len() as f32 * unit;
                (w, w * rng.range(0.5, 0.8))
            }
            Pattern::QrLike | Pattern::MatrixLike => {
                let qr = matches!(pattern, Pattern::QrLike);
                let n = if qr {
                    21 + 4 * rng.below(4)
                } else {
                    12 + 2 * rng.below(8)
                };
                cells = matrix_like(n, qr, rng);
                grid_width = n;
                unit = rng.range(1.5, 4.0);
                let side = (n + 4) as f32 * unit;
                (side, side)
            }
            Pattern::Text => {
                let (cols, rows) = (8 + rng.below(25), 1 + rng.below(5));
                (cells, grid_width) = text_cells(cols, rows, rng);
                unit = rng.range(0.6, 1.8);
                let gh = cells.len() / grid_width;
                ((grid_width + 4) as f32 * unit, (gh + 4) as f32 * unit)
            }
        };
        if let Pattern::Bars = pattern {
            let mut x = 0.0;
            while x < size.0 / unit {
                x += rng.range(0.7, 4.0);
                edges.push(x);
            }
        }
        let (sin, cos) = rng.range(0.0, std::f32::consts::TAU).sin_cos();
        let l = rng.range(170.0, 255.0);
        let d = rng.range(0.0, 90.0);
        let tint = |rng: &mut Rng, v: f32| -> [f32; 3] {
            std::array::from_fn(|_| (v + rng.range(-15.0, 15.0)).clamp(0.0, 255.0))
        };
        let (dark, light) = (tint(rng, d), tint(rng, l));
        let mut patch = Patch {
            centre: (0.0, 0.0),
            size,
            cos,
            sin,
            unit,
            pattern,
            edges,
            cells,
            grid_width,
            seed: rng.next_u64(),
            dark,
            light,
        };
        let (bw, bh) = (
            size.0 * cos.abs() + size.1 * sin.abs(),
            size.0 * sin.abs() + size.1 * cos.abs(),
        );
        if bw >= cw || bh >= ch {
            continue;
        }
        // A little air around codes and other patches.
        let pad = 2.0 * unit;
        let spot = (0..200).find_map(|_| {
            let (x, y) = (rng.range(0.0, cw - bw), rng.range(0.0, ch - bh));
            let r = (x - pad, y - pad, x + bw + pad, y + bh + pad);
            taken
                .iter()
                .all(|p| r.2 <= p.0 || r.0 >= p.2 || r.3 <= p.1 || r.1 >= p.3)
                .then_some((x, y))
        });
        let Some((x, y)) = spot else { continue };
        patch.centre = (x + bw / 2.0, y + bh / 2.0);
        taken.push((x, y, x + bw, y + bh));
        paint(img, &patch, (x, y, x + bw, y + bh));
        out.push(patch.corners());
    }
    out
}

/// Supersample the patch (3 x 3 per pixel) over its bounding box.
fn paint(img: &mut Planes, patch: &Patch, (x0, y0, x1, y1): (f32, f32, f32, f32)) {
    const N: usize = 3;
    let w = img.width;
    let ch = img.planes.len();
    let step = 1.0 / N as f32;
    for y in (y0.floor() as usize)..(y1.ceil() as usize).min(img.height) {
        for x in (x0.floor() as usize)..(x1.ceil() as usize).min(w) {
            let i = y * w + x;
            let canvas: [f32; 3] = std::array::from_fn(|k| img.planes[k.min(ch - 1)][i]);
            let mut acc = [0.0f32; 3];
            let mut covered = 0u8;
            for sy in 0..N {
                for sx in 0..N {
                    let p = (
                        x as f32 + (sx as f32 + 0.5) * step,
                        y as f32 + (sy as f32 + 0.5) * step,
                    );
                    let c = patch.at(p).inspect(|_| covered += 1).unwrap_or(canvas);
                    for k in 0..3 {
                        acc[k] += c[k];
                    }
                }
            }
            if covered > 0 {
                let inv = 1.0 / (N * N) as f32;
                if let Some(alpha) = &mut img.alpha {
                    // Patches are opaque.
                    alpha[i] += (255.0 - alpha[i]) * f32::from(covered) * inv;
                }
                if ch == 1 {
                    // Gray canvas: luma of the patch color.
                    img.planes[0][i] = luma_f(acc) * inv;
                } else {
                    for (plane, a) in img.planes.iter_mut().zip(&acc) {
                        plane[i] = a * inv;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_bars_fail_only_the_checksum() {
        // The standard tables, to decode with.
        const L: [u8; 10] = [13, 25, 19, 61, 35, 49, 47, 59, 55, 11];
        const PARITY: [u8; 10] = [0, 11, 13, 14, 19, 25, 28, 21, 22, 26];
        let mut rng = Rng::new(7);
        for _ in 0..50 {
            let m = guarded(&mut rng);
            assert_eq!(m.len(), 9 + 95 + 9);
            let code = |at: usize| (0..7).fold(0u8, |c, i| c << 1 | u8::from(m[at + i]));
            assert_eq!(&m[9..12], [true, false, true]);
            assert_eq!(&m[54..59], [false, true, false, true, false]);
            let reverse = |c: u8| (0..7).fold(0u8, |r, i| r << 1 | (c >> i & 1));
            let mut digits = Vec::new();
            let mut parity = 0u8;
            for k in 0..6 {
                let c = code(12 + 7 * k);
                let (d, g) = match L.iter().position(|&v| v == c) {
                    Some(d) => (d, 0),
                    None => (L.iter().position(|&v| reverse(!v & 0x7f) == c).unwrap(), 1),
                };
                digits.push(d);
                parity = parity << 1 | g;
            }
            for k in 0..6 {
                let c = code(59 + 7 * k);
                digits.push(L.iter().position(|&v| !v & 0x7f == c).unwrap());
            }
            let first = PARITY
                .iter()
                .position(|&p| p == parity)
                .expect("valid parity");
            digits.insert(0, first);
            let sum: usize = digits
                .iter()
                .enumerate()
                .map(|(i, &d)| if i % 2 == 1 { 3 * d } else { d })
                .sum();
            assert_ne!(sum % 10, 0, "{digits:?}");
        }
    }
}
