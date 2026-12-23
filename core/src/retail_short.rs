//! Additional layouts over existing primary run evidence. No image search,
//! expected text, checksum repair, resampling, or threshold sweep.
// Preserve validated arithmetic and observation layout. Coordinates are bounded
// by image/profile limits; digit and pixel casts follow explicit clamps.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::needless_range_loop,
    clippy::trivially_copy_pass_by_ref
)]
use super::{Position, Reads};
use crate::SHORT_RETAIL;
use crate::short_widths::decode_widths;
use barcode_multiformat::formats::{EAN8, UPCE};

#[derive(Clone, Debug)]
pub struct ShortRead {
    pub digits: [u8; 8],
    pub format: u64,
    pub left: f64,
    pub right: f64,
    pub cost: f32,
    pub gap: f32,
    pub recovery: bool,
}
#[derive(Default, Debug)]
pub struct ShortReads {
    pub symbols: Vec<ShortRead>,
    pub starts: usize,
    pub quiet_windows: usize,
    pub digit_calls: usize,
    pub conflicts: Vec<(f64, f64)>,
    pub truncated: bool,
}
fn overlap(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.1 && b.0 < a.1
}
pub(crate) fn insert(out: &mut ShortReads, read: ShortRead, max_symbols: usize) {
    let interval = (read.left, read.right);
    if out.conflicts.iter().any(|&v| overlap(v, interval)) {
        return;
    }
    if let Some(i) = out
        .symbols
        .iter()
        .position(|r| overlap((r.left, r.right), interval))
    {
        let old = &out.symbols[i];
        if old.format != read.format || old.digits != read.digits {
            let rejected = (old.left.min(read.left), old.right.max(read.right));
            out.symbols
                .retain(|r| !overlap((r.left, r.right), rejected));
            out.conflicts.push(rejected);
        } else if read.cost < old.cost {
            out.symbols[i] = read;
        }
    } else if out.symbols.len() < max_symbols {
        out.symbols.push(read);
    } else {
        out.truncated = true;
    }
}
pub(crate) fn decode_runs<T: Position>(
    runs: &[(T, T, bool)],
    mask: u64,
    max_symbols: usize,
    primary: &Reads,
    out: &mut ShortReads,
) {
    if fully_covered(runs, primary) {
        return;
    }
    decode_indices(runs, 1..runs.len(), mask, max_symbols, primary, out);
}
pub(super) fn fully_covered<T: Position>(runs: &[(T, T, bool)], primary: &Reads) -> bool {
    if primary.symbols.is_empty() {
        return false;
    }
    let Some(first) = runs.iter().find(|r| r.2) else {
        return true;
    };
    let last = runs.iter().rev().find(|r| r.2).unwrap();
    // The existing policy already rejects any short interpretation overlapping
    // a primary read. If all observed ink lies inside one such interval, no
    // additional disjoint read can survive. This is exact policy reuse.
    primary
        .symbols
        .iter()
        .any(|r| r.left <= first.0.value() - 0.5 && r.right >= last.1.value() - 0.5)
}
pub(super) fn decode_selected_runs<T: Position>(
    runs: &[(T, T, bool)],
    starts: &[usize],
    mask: u64,
    max_symbols: usize,
    primary: &Reads,
    out: &mut ShortReads,
) {
    decode_indices(
        runs,
        starts.iter().copied(),
        mask,
        max_symbols,
        primary,
        out,
    );
}
fn decode_indices<T: Position>(
    runs: &[(T, T, bool)],
    indices: impl Iterator<Item = usize>,
    mask: u64,
    max_symbols: usize,
    primary: &Reads,
    out: &mut ShortReads,
) {
    for start in indices {
        if !runs[start].2 {
            continue;
        }
        out.starts += 1;
        if start + 33 >= runs.len() {
            continue;
        }
        // Necessary consequences of existing acceptance gates, with slack for
        // float rounding. Not a heuristic transition-count rejection.
        let quiet = runs[start - 1].1.value() - runs[start - 1].0.value();
        if quiet < 1.5 {
            continue;
        }
        let guard_max = (0..3)
            .map(|i| runs[start + i].1.value() - runs[start + i].0.value())
            .fold(0f64, f64::max);
        if quiet < 1.2 * guard_max {
            continue;
        }
        for (format, count, modules) in [(EAN8, 43, 67.), (UPCE, 33, 51.)] {
            if mask & format == 0 || start + count >= runs.len() {
                continue;
            }
            let end = start + count;
            let left = runs[start].0.value();
            let right = runs[end - 1].1.value();
            let module = (right - left) / modules;
            // Actual exterior white runs on both ends; no crop-edge exception.
            if module < 0.8
                || runs[start - 1].1.value() - runs[start - 1].0.value()
                    < (if format == EAN8 { 2. } else { 4. }) * module
                || runs[end].1.value() - runs[end].0.value()
                    < (if format == EAN8 { 2. } else { 4. }) * module
            {
                continue;
            }
            // Keep the primary's rejection evidence as well as its successes.
            if primary
                .symbols
                .iter()
                .any(|r| overlap((r.left, r.right), (left, right)))
                || primary
                    .rejected_intervals
                    .iter()
                    .any(|&r| overlap(r, (left, right)))
            {
                continue;
            }
            out.quiet_windows += 1;
            let mut widths = [0.; 43];
            for i in 0..count {
                widths[i] = (runs[start + i].1.value() - runs[start + i].0.value()) as f32;
            }
            for reverse in [false, true] {
                if reverse {
                    widths[..count].reverse();
                }
                if let Some((digits, cost, gap)) =
                    decode_widths(&widths[..count], format, &mut out.digit_calls)
                {
                    if format == UPCE && !confirms_upce(&widths[..count], &digits) {
                        continue;
                    }
                    insert(
                        out,
                        ShortRead {
                            digits,
                            format,
                            left: left - 0.5,
                            right: right - 0.5,
                            cost,
                            gap,
                            recovery: false,
                        },
                        max_symbols,
                    );
                }
            }
        }
    }
}

// The multi-format linear decoder as a fallback short-retail parser, restricted
// to the already sampled runs. Its observations are weak and need four distinct
// source rows.
pub(crate) fn linear_fallback_runs(
    runs: &[(f64, f64, bool)],
    mask: u64,
    max_symbols: usize,
    primary: &Reads,
    out: &mut ShortReads,
) {
    if runs.is_empty() || fully_covered(runs, primary) {
        return;
    }
    let mut widths: Vec<f32> = runs.iter().map(|r| (r.1 - r.0) as f32).collect();
    for reverse in [false, true] {
        if reverse {
            widths.reverse();
        }
        let dark = if reverse {
            runs.last().unwrap().2
        } else {
            runs[0].2
        };
        for r in barcode_multiformat::linear::decode(&widths, dark, mask & SHORT_RETAIL) {
            if r.error > 0.14 {
                continue;
            }
            let (start, end) = if reverse {
                (runs.len() - r.end, runs.len() - r.start)
            } else {
                (r.start, r.end)
            };
            if r.text.len() != 8 || start >= end || end > runs.len() {
                continue;
            }
            let (left, right) = (runs[start].0 - 0.5, runs[end - 1].1 - 0.5);
            if primary
                .symbols
                .iter()
                .any(|r| overlap((r.left, r.right), (left, right)))
                || primary
                    .rejected_intervals
                    .iter()
                    .any(|&r| overlap(r, (left, right)))
            {
                continue;
            }
            let mut digits = [0; 8];
            for (i, b) in r.text.bytes().enumerate() {
                digits[i] = b - b'0';
            }
            insert(
                out,
                ShortRead {
                    digits,
                    format: if r.format == "EAN8" { EAN8 } else { UPCE },
                    left,
                    right,
                    cost: 0.12,
                    gap: 0.,
                    recovery: true,
                },
                max_symbols,
            );
        }
    }
}
fn confirms_upce(w: &[f32], digits: &[u8; 8]) -> bool {
    let module = w.iter().sum::<f32>() / 51.;
    let mut input = Vec::with_capacity(35);
    input.push(8. * module);
    input.extend_from_slice(w);
    input.push(8. * module);
    // Exterior whites have already passed the shared reader's actual-pixel gate;
    // these padding widths isolate agreement on the symbol's observed runs.
    barcode_multiformat::linear::decode(&input, false, UPCE)
        .iter()
        .any(|r| {
            r.text
                .as_bytes()
                .iter()
                .zip(digits)
                .all(|(a, b)| *a == b'0' + *b)
        })
}
