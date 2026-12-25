//! The finders and characters of GS1 `DataBar`, drawn as the camera blurs them.
use crate::multiformat::blur::{dot, phi};
use crate::multiformat::databar::{self, Characters};
use crate::multiformat::databar_tables::{EXPANDED_FINDERS, OMNI_FINDERS};
use crate::multiformat::expanded;
use crate::multiformat::numeric::usize_f32;
use std::array::from_fn;
use std::sync::OnceLock;

/// Samples per module of the drawn patterns.
const SUB: usize = 3;
/// Samples of the elements beside a pattern.
const PAD: usize = 2;
/// Widths of the blurs drawn, as standard deviations in modules.
pub(super) const BLURS: [f32; 4] = [0.3, 0.45, 0.6, 0.8];
/// Modules of a finder.
pub(super) const FINDER: usize = 15;

/// Takes the mean out of `row` and returns its length after that.
pub(super) fn centre(row: &mut [f32]) -> f32 {
    let mean = row.iter().sum::<f32>() / usize_f32(row.len());
    for v in row.iter_mut() {
        *v -= mean;
    }
    dot(row, row).sqrt().max(1e-6)
}

/// Every pattern of one kind, drawn at one blur.
struct Level {
    /// The darkness that each module adds at each sample.
    modules: Vec<Vec<f32>>,
    /// The darkness of the elements beside the pattern.
    beside: Vec<f32>,
    /// One over the length of each drawn pattern without its mean.
    norms: Vec<f32>,
    /// The few patterns of a finder as drawn, of length one.
    drawn: Vec<Vec<f32>>,
}

/// The sums of `beside` and every subset of the first `count` of `modules`.
fn subsets(modules: &[Vec<f32>], count: usize, beside: &[f32]) -> Vec<Vec<f32>> {
    let mut sums = vec![beside.to_vec()];
    for module in &modules[..count] {
        for i in 0..sums.len() {
            let more = sums[i].iter().zip(module).map(|(a, b)| a + b);
            sums.push(more.collect());
        }
    }
    sums
}

impl Level {
    /// Draws the patterns `bits` of `units` modules, blurred by `sigma` modules. The first
    /// module after them is `after`.
    fn new(units: usize, bits: &[usize], after: f32, sigma: f32) -> Self {
        let samples = units * SUB + 2 * PAD;
        let module = |from: f32| -> Vec<f32> {
            let place = |i: usize| (usize_f32(i) + 0.5 - usize_f32(PAD)) / usize_f32(SUB) - from;
            (0..samples)
                .map(|i| phi(place(i) / sigma) - phi((place(i) - 1.) / sigma))
                .collect()
        };
        let mut modules: Vec<Vec<f32>> = (0..units).map(|j| module(usize_f32(j))).collect();
        // The element after the next one is as likely dark as not.
        let end = usize_f32(units);
        let around = [(-2., 0.5), (-1., 1.), (end, after), (end + 1., 0.5)];
        let around = around.map(|(from, dark)| (module(from), dark));
        let mut beside: Vec<f32> = (0..samples)
            .map(|i| around.iter().map(|(module, dark)| dark * module[i]).sum())
            .collect();
        for module in modules.iter_mut().chain([&mut beside]) {
            centre(module);
        }
        let low = subsets(&modules, 8, &beside);
        let high = subsets(&modules[8..], units - 8, &vec![0.; samples]);
        let draw = |bits: usize| -> Vec<f32> {
            let halves = low[bits & 255].iter().zip(&high[bits >> 8]);
            halves.map(|(a, b)| a + b).collect()
        };
        let norm = |drawn: &[f32]| 1. / dot(drawn, drawn).sqrt().max(1e-6);
        let few = if bits.len() < 16 { bits } else { &[] };
        let drawn = few.iter().map(|&bits| {
            let drawn = draw(bits);
            let norm = norm(&drawn);
            drawn.iter().map(|v| v * norm).collect()
        });
        Self {
            drawn: drawn.collect(),
            norms: bits.iter().map(|&bits| norm(&draw(bits))).collect(),
            modules,
            beside,
        }
    }
}

/// The patterns of one kind. They start with a space; a bar lies before them.
pub(super) struct Bank {
    pub(super) units: usize,
    pub(super) widths: Vec<[u8; 8]>,
    /// The dark modules, the first in the lowest bit.
    bits: Vec<usize>,
    levels: Vec<Level>,
}

impl Bank {
    fn new(units: usize, patterns: impl Iterator<Item = [u8; 8]>) -> Self {
        let widths: Vec<[u8; 8]> = patterns.collect();
        let bits: Vec<usize> = widths
            .iter()
            .map(|widths| {
                let (mut at, mut bits) = (0, 0);
                for (i, &width) in widths.iter().enumerate() {
                    if i % 2 == 1 {
                        bits |= ((1 << width) - 1) << at;
                    }
                    at += width;
                }
                bits
            })
            .collect();
        // An even number of elements ends with a bar, so that a space follows.
        let after = if widths[0][5] == 0 { 1. } else { 0. };
        let levels = BLURS.map(|sigma| Level::new(units, &bits, after, sigma));
        Self {
            units,
            widths,
            levels: levels.into(),
            bits,
        }
    }

    /// The places of the samples of a pattern that ends at `end`, with modules `module`
    /// wide, negative if it is mirrored.
    pub(super) fn places(&self, end: f32, module: f32) -> impl Iterator<Item = f32> {
        let count = self.units * SUB + 2 * PAD;
        let first = end - module * (usize_f32(count - PAD) - 0.5) / usize_f32(SUB);
        (0..count).map(move |i| first + module / usize_f32(SUB) * usize_f32(i))
    }

    /// The likeness of `seen`, whose mean is out, to a pattern, times the length of `seen`.
    pub(super) fn like(&self, level: usize, pattern: usize, seen: &[f32]) -> f32 {
        let level = &self.levels[level];
        if let Some(drawn) = level.drawn.get(pattern) {
            return dot(drawn, seen);
        }
        let modules = level.modules.iter().enumerate();
        let sum: f32 = modules
            .filter(|(j, _)| self.bits[pattern] >> j & 1 == 1)
            .map(|(_, module)| dot(module, seen))
            .sum();
        (sum + dot(&level.beside, seen)) * level.norms[pattern]
    }

    /// The pattern most like `seen`, whose mean is out, and the likeness of it and of the
    /// next best one.
    pub(super) fn best(&self, level: usize, seen: &[f32], length: f32) -> (usize, f32, f32) {
        let level = &self.levels[level];
        let mut sums = [[0_f32; 512]; 2];
        sums[0][0] = dot(&level.beside, seen);
        for (half, sums) in sums.iter_mut().enumerate() {
            let modules = level.modules[half * 8..].iter();
            for (j, module) in modules.take(if half == 0 { 8 } else { 9 }).enumerate() {
                let v = dot(module, seen);
                let (known, new) = sums.split_at_mut(1 << j);
                for (new, known) in new.iter_mut().zip(known) {
                    *new = *known + v;
                }
            }
        }
        let mut best = [(0, -1_f32), (0, -1.)];
        for (i, (&bits, norm)) in self.bits.iter().zip(&level.norms).enumerate() {
            let like = (sums[0][bits & 255] + sums[1][bits >> 8 & 511]) * norm;
            if like > best[0].1 {
                best = [(i, like), best[0]];
            } else if like > best[1].1 {
                best[1] = (i, like);
            }
        }
        (best[0].0, best[0].1 / length, best[1].1 / length)
    }
}

/// The characters and finders of one symbology.
pub(super) struct Family {
    pub(super) finders: Bank,
    /// The characters before a finder and, if they are others, those after it.
    characters: Vec<Bank>,
}

impl Family {
    fn new(finders: &[[u8; 5]], characters: &[Characters]) -> Self {
        let wide = |p: &[u8; 5]| from_fn(|i| p.get(i).copied().unwrap_or(0));
        let bank = |kind: &Characters| Bank::new(usize::from(kind.units), kind.all());
        Self {
            finders: Bank::new(FINDER, finders.iter().map(wide)),
            characters: characters.iter().map(bank).collect(),
        }
    }
    /// The characters before a finder.
    pub(super) fn outer(&self) -> &Bank {
        &self.characters[0]
    }
    /// The characters after a finder.
    pub(super) fn inner(&self) -> &Bank {
        &self.characters[self.characters.len() - 1]
    }
}

pub(super) fn family(expanded: bool) -> &'static Family {
    static FAMILIES: [OnceLock<Family>; 2] = [OnceLock::new(), OnceLock::new()];
    FAMILIES[usize::from(expanded)].get_or_init(|| {
        if expanded {
            Family::new(
                &EXPANDED_FINDERS,
                std::slice::from_ref(expanded::characters()),
            )
        } else {
            Family::new(&OMNI_FINDERS, databar::characters())
        }
    })
}
