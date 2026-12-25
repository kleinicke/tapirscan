//! Independent PDF417 row reader, metadata voting and payload compaction.
use crate::Format;
use crate::multiformat::numeric::{f32_usize, usize_f32};
use crate::multiformat::pdf417_tables::CODES;
use crate::multiformat::qr::Payload;
use crate::multiformat::syntax::Syntax;
use crate::multiformat::{
    Detection, StructuredAppend, composite, encoding, linear, pdf_localize, qr_detect, qr_enhance,
    reed_prime, refine_run_offsets, refine_run_offsets_into, refined_edge, regions, run_offsets,
    run_offsets_into, threshold, threshold_into,
};
use std::{collections::BTreeMap, sync::OnceLock};

mod drift;
mod grid;

// PDF417 codewords are 17-bit patterns with a fixed one at the MSB and zero
// at the LSB. Removing those fixed bits leaves a dense 15-bit table index.
pub(crate) fn lookup(pattern: u32) -> Option<(usize, usize)> {
    static TABLE: OnceLock<Vec<u16>> = OnceLock::new();
    if pattern >= (1 << 17) || pattern & 0x1_0000 == 0 || pattern & 1 != 0 {
        return None;
    }
    let table = TABLE.get_or_init(|| {
        let mut table = vec![0; 1 << 15];
        for (cluster, row) in CODES.iter().enumerate() {
            for (value, &pattern) in row.iter().enumerate() {
                assert!(pattern < (1 << 17) && pattern & 0x1_0000 != 0 && pattern & 1 == 0);
                let index = ((pattern & 0xffff) >> 1) as usize;
                let encoded = u16::try_from((cluster << 10) | value)
                    .expect("PDF417 cluster and value fit the packed lookup word")
                    + 1;
                assert_eq!(table[index], 0, "duplicate PDF417 codeword pattern");
                table[index] = encoded;
            }
        }
        table
    });
    let encoded = table[((pattern & 0xffff) >> 1) as usize];
    if encoded == 0 {
        return None;
    }
    let encoded = usize::from(encoded - 1);
    Some((encoded & 0x3ff, encoded >> 10))
}

#[cfg(test)]
fn sorted_lookup_reference() -> Vec<(u32, usize, usize)> {
    let mut v = Vec::new();
    for (c, row) in CODES.iter().enumerate() {
        for (i, &p) in row.iter().enumerate() {
            v.push((p, i, c));
        }
    }
    v.sort_unstable();
    v
}
fn quantized_symbol(r: &[f32]) -> Option<(usize, usize, f32)> {
    if r.len() < 8 {
        return None;
    }
    let module = r[..8].iter().sum::<f32>() / 17.;
    if module < linear::MIN_MODULE {
        return None;
    }
    let mut widths: [usize; 8] =
        std::array::from_fn(|i| f32_usize((r[i] / module).round().clamp(1., 6.)));
    let total = widths.iter().sum::<usize>();
    if !(15..=19).contains(&total) {
        return None;
    }
    while widths.iter().sum::<usize>() != 17 {
        let add = widths.iter().sum::<usize>() < 17;
        let i = (0..8)
            .filter(|&i| if add { widths[i] < 6 } else { widths[i] > 1 })
            .max_by(|&a, &b| {
                let score = |i: usize| {
                    if add {
                        r[i] / module - usize_f32(widths[i])
                    } else {
                        usize_f32(widths[i]) - r[i] / module
                    }
                };
                score(a).total_cmp(&score(b))
            })?;
        if add {
            widths[i] += 1;
        } else {
            widths[i] -= 1;
        }
    }
    let mut pattern = 0;
    for (i, &count) in widths.iter().enumerate() {
        for _ in 0..count {
            pattern = (pattern << 1) | u32::from(i % 2 == 0);
        }
    }
    let (value, cluster) = lookup(pattern)?;
    let pattern: [u8; 8] = widths.map(|v| (v).to_le_bytes()[0]);
    Some((value, cluster, linear::pattern_error(r, &pattern)))
}
pub(crate) fn symbol(r: &[f32]) -> Option<(usize, usize)> {
    if r.len() < 8 {
        return None;
    }
    let module = r[..8].iter().sum::<f32>() / 17.;
    let mut candidates = [(0, 0, f32::INFINITY); 3];
    let mut count = 0;
    for gain in [0f32, -0.3, 0.3] {
        let adjusted: [f32; 8] =
            std::array::from_fn(|i| r[i] - gain * module * if i % 2 == 0 { 1. } else { -1. });
        if let Some((value, cluster, error)) = quantized_symbol(&adjusted) {
            let error = error + gain.abs() * 0.02;
            if error < 0.23 {
                candidates[count] = (value, cluster, error);
                count += 1;
            }
        }
    }
    let candidates = &mut candidates[..count];
    candidates.sort_by(|a, b| a.2.total_cmp(&b.2));
    let &(value, cluster, error) = candidates.first()?;
    if candidates
        .iter()
        .skip(1)
        .any(|&(v, c, e)| (v, c) != (value, cluster) && e - error < 0.012)
    {
        return None;
    }
    Some((value, cluster))
}
/// Check codewords a decode with erasures must leave unused: spending every
/// check codeword on erasures leaves nothing to confirm the result.
const MIN_SPARE: usize = 2;
/// Most crops in a row that Low, and the other modes, re-read by template matching without
/// success.
const GRID_REREADS: [usize; 2] = [4, 24];
/// Area in pixels below which a localized proposal nothing read is read again from a
/// crop at twice its size.
const SMALL_AREA: f32 = 30_000.;
/// Most lines of an upright crop that are read as rows, about.
const MOST_SCANLINES: usize = 500;
/// Most pixels of a module in the first crop of a proposal.
const CROP_MODULE: f32 = 4.;
#[derive(Clone)]
struct Row {
    left: Option<usize>,
    right: Option<usize>,
    cluster: usize,
    values: Vec<Option<usize>>,
    x0: f32,
    x1: f32,
    y: f32,
}
// Subpixel edges move by at most half a pixel; a run or an eight-run span
// therefore changes by at most one pixel (plus float rounding). The accepted
// start guard's first run is 8 modules with at most 1 module error. Reject only
// integer-run bounds that cannot satisfy that existing check after refinement.
fn possible_start(offsets: &[usize], start: usize) -> bool {
    if start + 8 >= offsets.len() {
        return false;
    }
    let span = usize_f32(offsets[start + 8] - offsets[start]);
    let margin = 2. + span * 1e-6;
    let low_module = (span - margin).max(0.) / 17.;
    let high_module = (span + margin) / 17.;
    let first = usize_f32(offsets[start + 1] - offsets[start]);
    let last = usize_f32(offsets[start + 8] - offsets[start + 7]);
    first + margin >= low_module * 7.
        && first - margin <= high_module * 9.
        && last + margin >= low_module * 2.
        && last - margin <= high_module * 4.
        && (start + 1..start + 7)
            .all(|i| usize_f32(offsets[i + 1] - offsets[i]) - margin <= high_module * 2.)
}
fn accepted_start(offsets: &[usize], start: usize, gray: &[u8], reverse: bool) -> bool {
    if !possible_start(offsets, start) {
        return false;
    }
    let mut previous = refined_edge(offsets[start], gray, reverse);
    let widths: [f32; 8] = std::array::from_fn(|i| {
        let edge = refined_edge(offsets[start + i + 1], gray, reverse);
        let width = edge - previous;
        previous = edge;
        width
    });
    linear::pattern_error(&widths, &[8, 1, 1, 1, 1, 1, 1, 3]) <= 0.18
}
pub(crate) fn left_indicator(gray: &[u8], mode: usize) -> Option<(usize, usize, f32)> {
    let bits = threshold(gray, mode);
    let start = usize::from(!bits[0]);
    let offsets = run_offsets(&bits);
    if !accepted_start(&offsets, start, gray, false) {
        return None;
    }
    let (r, _) = refine_run_offsets(offsets, gray, false);
    if r.len() < start + 16 || linear::pattern_error(&r[start..], &[8, 1, 1, 1, 1, 1, 1, 3]) > 0.18
    {
        return None;
    }
    let (value, cluster) = symbol(&r[start + 8..])?;
    Some((
        value,
        cluster,
        r[start..start + 16].iter().sum::<f32>() / 34.,
    ))
}
fn read_row_reuse(
    bits: &[bool],
    gray: &[u8],
    reversed: bool,
    y: f32,
    offsets: &mut Vec<usize>,
    refined: &mut Vec<f32>,
) -> Vec<Row> {
    run_offsets_into(bits, offsets);
    let first = usize::from(!bits[0]);
    let runs = offsets.len().saturating_sub(1);
    if !(first..runs.saturating_sub(24))
        .step_by(2)
        .any(|start| accepted_start(offsets, start, gray, reversed))
    {
        return Vec::new();
    }
    refine_run_offsets_into(offsets, gray, reversed, refined);
    let r = refined.as_slice();
    let mut out = Vec::new();
    let mut s = usize::from(!bits[0]);
    while s + 25 <= r.len() {
        if linear::pattern_error(&r[s..], &[8, 1, 1, 1, 1, 1, 1, 3]) > 0.18 {
            s += 2;
            continue;
        }
        let left_symbol = symbol(&r[s + 8..]);
        let mut at = s + 16;
        let mut values = Vec::new();
        while at + 9 <= r.len() && values.len() < 32 {
            let val = symbol(&r[at..]);
            if at + 17 <= r.len()
                && linear::pattern_error(&r[at + 8..], &[7, 1, 1, 3, 1, 1, 1, 2, 1]) < 0.18
            {
                if let Some((_, cluster)) = left_symbol.or(val)
                    && !values.is_empty()
                    && left_symbol.is_none_or(|(_, c)| c == cluster)
                    && val.is_none_or(|(_, c)| c == cluster)
                {
                    out.push(Row {
                        left: left_symbol.map(|(v, _)| v),
                        right: val.map(|(v, _)| v),
                        cluster,
                        values: values
                            .iter()
                            .map(|&v: &Option<(usize, usize)>| {
                                v.and_then(|(v, c)| if c == cluster { Some(v) } else { None })
                            })
                            .collect(),
                        x0: usize_f32(offsets[s]),
                        x1: usize_f32(offsets[at + 17]),
                        y,
                    });
                }
                break;
            }
            values.push(val);
            // Compact PDF417 ends after the data cells with a single-module
            // black bar. It has no right row indicator or full stop pattern.
            let module = r[at..at + 8].iter().sum::<f32>() / 17.;
            if r[at + 8] >= module * 0.5
                && r[at + 8] <= module * 1.8
                && (at + 9 == r.len() || r[at + 9] >= module * 1.75)
                && let Some((left, cluster)) = left_symbol
            {
                out.push(Row {
                    left: Some(left),
                    right: None,
                    cluster,
                    values: values
                        .iter()
                        .map(|v| v.and_then(|(value, c)| (c == cluster).then_some(value)))
                        .collect(),
                    x0: usize_f32(offsets[s]),
                    x1: usize_f32(offsets[at + 9]),
                    y,
                });
            }
            at += 8;
        }
        s += 2;
    }
    out
}
fn numeric(values: &[usize]) -> Option<Vec<u8>> {
    let mut decimal = vec![0u8];
    for &v in values {
        let mut carry = v;
        for d in decimal.iter_mut().rev() {
            let x = *d as usize * 900 + carry;
            *d = (x % 10).to_le_bytes()[0];
            carry = x / 10;
        }
        while carry > 0 {
            decimal.insert(0, (carry % 10).to_le_bytes()[0]);
            carry /= 10;
        }
    }
    if decimal.first() != Some(&1) {
        return None;
    }
    Some(decimal[1..].iter().map(|&d| d + b'0').collect())
}
fn text_value(
    v: usize,
    mode: &mut usize,
    shift: &mut Option<usize>,
    out: &mut Vec<u8>,
) -> Option<()> {
    let active = shift.take().unwrap_or(*mode);
    let c = match active {
        0 => match v {
            0..=25 => Some(b'A' + (v).to_le_bytes()[0]),
            26 => Some(b' '),
            27 => {
                *mode = 1;
                None
            }
            28 => {
                *mode = 2;
                None
            }
            29 => {
                *shift = Some(3);
                None
            }
            _ => return None,
        },
        1 => match v {
            0..=25 => Some(b'a' + (v).to_le_bytes()[0]),
            26 => Some(b' '),
            27 => {
                *shift = Some(0);
                None
            }
            28 => {
                *mode = 2;
                None
            }
            29 => {
                *shift = Some(3);
                None
            }
            _ => return None,
        },
        2 => match v {
            0..=24 => Some(b"0123456789&\r\t,:#-.$/+%*=^"[v]),
            25 => {
                *mode = 3;
                None
            }
            26 => Some(b' '),
            27 => {
                *mode = 1;
                None
            }
            28 => {
                *mode = 0;
                None
            }
            29 => {
                *shift = Some(3);
                None
            }
            _ => return None,
        },
        3 => match v {
            0..=28 => Some(b";<>@[\\]_`~!\r\t,:\n-.$/\"|*()?{}'"[v]),
            29 => {
                *mode = 0;
                None
            }
            _ => return None,
        },
        _ => return None,
    };
    if let Some(c) = c {
        out.push(c);
    }
    Some(())
}
#[cfg(test)]
fn payload(code: &[usize]) -> Option<Vec<u8>> {
    Some(parse_payload(code)?.text.into_bytes())
}
/// `MicroPDF417` omits the length descriptor and begins in byte compaction.
pub(crate) fn micro_payload(words: &[usize]) -> Option<Payload> {
    let mut framed = Vec::with_capacity(words.len() + 2);
    framed.push(words.len() + 1);
    framed.extend_from_slice(words);
    parse_payload_mode(&framed, 901)
}
/// A `MicroPDF417` symbol, whose first codeword may say more of the data after it: that they
/// are those of a Code 128 or GS1-128 symbol (903 to 911), of one with a lot or serial number
/// (914, 915) or of a 05 or 06 macro, or that a linear symbol belongs to them (918). Not read
/// are packed GTINs (905) and dates (912), and text without a latch, whose sub-mode is
/// uncertain.
pub(crate) fn micro_symbol(words: &[usize]) -> Option<(Format, Payload)> {
    let (&first, rest) = words.split_first()?;
    let latched = matches!(rest.first(), Some(900 | 901 | 902 | 924));
    let numeric: &[usize] = &[902];
    let (header, mode, trailer) = match first {
        903 | 906 | 908 | 910 | 918 if latched => ("", &[][..], ""),
        904 | 907 | 909 | 911 => ("", numeric, ""),
        914 => ("10", numeric, ""),
        915 => ("21", numeric, ""),
        916 if latched => ("[)>\x1e05\x1d", &[][..], "\x1e\x04"),
        917 if latched => ("[)>\x1e06\x1d", &[][..], "\x1e\x04"),
        _ => return reported(Format::MicroPdf417, micro_payload(words)?),
    };
    let shifted = |text: &str| -> Vec<usize> {
        let bytes = text.bytes().map(usize::from);
        bytes.flat_map(|byte| [913, byte]).collect()
    };
    // Between two fields, 903 is their separator and a latch to upper case.
    let fields: Vec<_> = rest.split(|&word| word == 903).collect();
    let data = fields.join(&[913, 0x1d, 900][..]);
    let words = [&shifted(header), mode, &data, &shifted(trailer)].concat();
    let mut read = micro_payload(&words)?;
    read.syntax = match first {
        903 | 904 | 906 | 907 | 914 | 915 => Syntax::Gs1,
        908 | 909 => Syntax::Application,
        910 | 911 => Syntax::Code128,
        _ => Syntax::Plain,
    };
    Some((Format::MicroPdf417, read))
}
/// The format and payload that a symbol of `format` is reported with. Data after codeword
/// 920 (`Syntax::Gs1`) are a GS1 Composite CC-B or CC-C component, reported with its element string;
/// `None` if its bit stream does not decode.
fn reported(format: Format, mut read: Payload) -> Option<(Format, Payload)> {
    if read.syntax != Syntax::Gs1 {
        return Some((format, read));
    }
    read.text = composite::component_text(&read.bytes)?;
    Some((Format::Gs1Composite, read))
}
/// Macro PDF417 control block after a 928 codeword: five-digit segment index,
/// file id (three digits a codeword), optional tagged fields and the optional
/// last-segment terminator 922. Returns the next codeword position and the
/// sequence position, which is only exposed once the segment count is known
/// (field 1 or a terminator).
fn macro_block(
    code: &[usize],
    mut at: usize,
    end: usize,
) -> Option<(usize, Option<StructuredAppend>)> {
    let digits = numeric(&[*code.get(at)?, *code.get(at + 1)?])?;
    at += 2;
    if digits.len() != 5 || at > end {
        return None;
    }
    let index: usize = std::str::from_utf8(&digits).ok()?.parse().ok()?;
    let begin = at;
    while at < end && code[at] < 900 {
        at += 1;
    }
    let id: Vec<_> = (code[begin..at].iter())
        .map(|v| format!("{v:03}"))
        .collect();
    let mut count = None;
    let mut last = false;
    while at < end {
        match code[at] {
            923 => {
                let tag = *code.get(at + 1)?;
                at += 2;
                let begin = at;
                while at < end && code[at] < 900 {
                    at += 1;
                }
                if tag == 1 {
                    let digits = numeric(code.get(begin..at.min(begin + 15))?)?;
                    count = std::str::from_utf8(&digits).ok()?.parse::<usize>().ok();
                }
            }
            922 => {
                last = true;
                at += 1;
                break;
            }
            _ => break,
        }
    }
    let count = count.or(last.then_some(index + 1));
    Some((
        at,
        count.map(|count| StructuredAppend {
            index: index + 1,
            count,
            id: Some(id.concat()),
            parity: None,
        }),
    ))
}
fn parse_payload(code: &[usize]) -> Option<Payload> {
    parse_payload_mode(code, 900)
}

#[expect(
    clippy::too_many_lines,
    reason = "PDF417 compaction modes share a payload cursor, ECI and macro state in one sequential dispatcher."
)]
fn parse_payload_mode(code: &[usize], initial_mode: usize) -> Option<Payload> {
    let length = *code.first()?;
    if length < 2 || length > code.len() {
        return None;
    }
    let mut at = 1;
    let mut out = Vec::new();
    let mut mode = 0;
    let mut shift = None;
    let mut eci = None;
    let mut segment_start = 0;
    let mut text = String::new();
    let mut compaction = initial_mode;
    let mut reader_initialization = false;
    let mut component = false;
    let mut structured_append = None;
    while at < length {
        let mut c = code[at];
        at += 1;
        // An ECI boundary changes character interpretation, not the active
        // compaction mode. Continue byte/numeric segments after that boundary.
        if c < 900 && compaction != 900 {
            at -= 1;
            c = compaction;
        }
        match c {
            0..=899 => {
                text_value(c / 30, &mut mode, &mut shift, &mut out)?;
                text_value(c % 30, &mut mode, &mut shift, &mut out)?;
            }
            900 => {
                compaction = 900;
                mode = 0;
                shift = None;
            }
            913 => {
                // A pending punctuation shift can be the text padding before
                // a byte shift. The byte consumes it; it must not affect the
                // next text-compacted character.
                shift = None;
                let b = *code.get(at)?;
                if b > 255 {
                    return None;
                }
                out.push((b).to_le_bytes()[0]);
                at += 1;
            }
            901 | 924 => {
                compaction = c;
                let begin = at;
                while at < length && code[at] < 900 {
                    at += 1;
                }
                let values = &code[begin..at];
                // A byte-latch run whose length is a multiple of five is read
                // as raw bytes unless a value above 255 proves it is a group.
                let groups = if c == 901
                    && !(!values.is_empty()
                        && values.len().is_multiple_of(5)
                        && values[values.len() - 5..].iter().any(|&v| v > 255))
                {
                    values.len().saturating_sub(1) / 5
                } else {
                    values.len() / 5
                };
                for block in values[..groups * 5].as_chunks::<5>().0 {
                    let mut value = 0u64;
                    for &v in block {
                        value = value * 900 + v as u64;
                    }
                    if value >= 1u64 << 48 {
                        return None;
                    }
                    for i in (0..6).rev() {
                        out.push((value >> (i * 8)).to_le_bytes()[0]);
                    }
                }
                if c == 924 && !values.len().is_multiple_of(5) {
                    return None;
                }
                for &v in &values[groups * 5..] {
                    if v > 255 {
                        return None;
                    }
                    out.push((v).to_le_bytes()[0]);
                }
            }
            902 => {
                compaction = 902;
                while at < length && code[at] < 900 {
                    let start = at;
                    while at < length && at - start < 15 && code[at] < 900 {
                        at += 1;
                    }
                    out.extend(numeric(&code[start..at])?);
                }
            }
            925..=927 => {
                // Unknown character sets matter only when bytes follow them.
                if out.len() > segment_start {
                    text.push_str(&encoding::decode_segment(&out[segment_start..], eci)?);
                }
                segment_start = out.len();
                let first = *code.get(at)?;
                let (number, next) = match c {
                    927 => (first, at + 1),
                    926 => (900 + first * 900 + *code.get(at + 1)?, at + 2),
                    _ => (810_900 + first, at + 1),
                };
                (eci, at) = (Some(number), next);
            }
            928 => {
                let (next, sequence) = macro_block(code, at, length)?;
                at = next;
                structured_append = sequence;
            }
            921 if at == 2 => reader_initialization = true,
            composite::COMPONENT_MARKER if at == 2 => component = true,
            _ => return None,
        }
    }
    if out.is_empty() {
        return None;
    }
    if out.len() > segment_start {
        text.push_str(&encoding::decode_segment(&out[segment_start..], eci)?);
    }
    Some(Payload {
        bytes: out,
        text,
        reader_initialization,
        structured_append,
        syntax: if component {
            Syntax::Gs1
        } else {
            Syntax::Plain
        },
        ..Payload::default()
    })
}
/// The rows, the data columns and the check codewords most indicators agree on.
fn group_metadata(rows: &[Row]) -> Option<(usize, usize, usize)> {
    let mut votes = [[0; 31]; 3];
    for r in rows {
        // The right indicators are those of the left side, two clusters on.
        let sides = [(r.left, r.cluster), (r.right, r.cluster + 2)];
        for (indicator, cluster) in sides {
            if let Some(indicator) = indicator {
                let kind = cluster % 3;
                votes[kind][indicator % 30 + usize::from(kind == 2)] += 1;
            }
        }
    }
    let best = |kind: usize| {
        let (value, votes) = votes[kind].iter().enumerate().max_by_key(|(_, n)| **n)?;
        (*votes > 0).then_some(value)
    };
    metadata(best(0)?, best(1)?, best(2)?)
}
/// The rows, the data columns and the check codewords of a symbol, from what its indicators
/// tell of the row count and the correction level.
pub(crate) fn metadata(upper: usize, lower: usize, cols: usize) -> Option<(usize, usize, usize)> {
    let count = upper * 3 + lower % 3 + 1;
    let level = lower / 3;
    if !(3..=90).contains(&count) || !(1..=30).contains(&cols) || level > 8 || count * cols > 928 {
        return None;
    }
    let ecc = 1usize << (level + 1);
    if ecc >= count * cols {
        return None;
    }
    Some((count, cols, ecc))
}
fn decode_group(rows: &[Row]) -> Option<Payload> {
    let (count, cols, ecc) = group_metadata(rows)?;
    let mut cells = vec![BTreeMap::<usize, usize>::new(); count * cols];
    for r in rows {
        let Some(index) = row_index(r).filter(|&index| index < count && r.values.len() == cols)
        else {
            continue;
        };
        for (i, v) in r.values.iter().enumerate() {
            if let Some(v) = v {
                *cells[index * cols + i].entry(*v).or_default() += 1;
            }
        }
    }
    let mut erasures = Vec::new();
    let mut code: Vec<usize> = cells
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if let Some((&v, _)) = c.iter().max_by_key(|(_, n)| *n) {
                v
            } else {
                erasures.push(i);
                0
            }
        })
        .collect();
    let corrected = reed_prime::correct(&mut code, ecc, &erasures)?;
    let (errors, erased) = (corrected.saturating_sub(erasures.len()), erasures.len());
    if erased > 0 && 2 * errors + erased + MIN_SPARE.min(ecc) > ecc {
        return None;
    }
    if code[0] != count * cols - ecc {
        return None;
    }
    Some(Payload {
        corrected,
        ..parse_payload(&code)?
    })
}
/// The row of a symbol that a line shows by its indicators, which must agree.
fn row_index(row: &Row) -> Option<usize> {
    let indicator = row.left.or(row.right)?;
    let agree = row.right.is_none_or(|right| right / 30 == indicator / 30);
    agree.then_some(indicator / 30 * 3 + row.cluster)
}

/// From where to where the rows of a decoded group reach, with those that no line shows.
fn symbol_height(group: &[Row]) -> Option<(f32, f32)> {
    let (count, ..) = group_metadata(group)?;
    let rows = group
        .iter()
        .filter_map(|row| Some((row_index(row)?, row.y)));
    let points = rows.filter(|row| row.0 < count);
    let fit = pdf_localize::fit_line(points.map(|(i, y)| [y, usize_f32(i)]));
    let at = |row: f32| fit.intercept + fit.slope * row;
    let ends = (at(-0.5), at(usize_f32(count) - 0.5));
    Some((ends.0.min(ends.1), ends.0.max(ends.1)))
}

/// Reads the rows of an upright crop, from right to left if `mirrored`.
fn read_rows(gray: &[u8], width: usize, height: usize, mirrored: bool) -> Vec<Detection> {
    let mut results: Vec<Detection> = Vec::new();
    for threshold in 0..2 {
        let mut groups: Vec<Vec<Row>> = Vec::new();
        let mut previous: &[u8] = &[];
        let mut bits = Vec::new();
        let mut run_offsets = Vec::new();
        let mut refined_runs = Vec::new();
        for y in (0..height).step_by((height / MOST_SCANLINES).max(1)) {
            let row = &gray[y * width..][..width];
            // A constant line cannot contain a start guard.
            if row.iter().all(|&value| value == row[0]) {
                continue;
            }
            if previous != row {
                threshold_into(row, threshold, &mut bits);
                if mirrored {
                    bits.reverse();
                }
                previous = row;
            }
            for mut r in read_row_reuse(
                &bits,
                row,
                mirrored,
                usize_f32(y),
                &mut run_offsets,
                &mut refined_runs,
            ) {
                if mirrored {
                    let x0 = usize_f32(width) - r.x1;
                    r.x1 = usize_f32(width) - r.x0;
                    r.x0 = x0;
                }
                let span = r.x1 - r.x0;
                if let Some(g) = groups.iter_mut().find(|g| {
                    let p = &g[g.len() - 1];
                    p.values.len() == r.values.len()
                        && (p.x0 - r.x0).abs() < span * 0.15
                        && (p.x1 - r.x1).abs() < span * 0.15
                        && r.y - p.y < span * 0.2
                }) {
                    g.push(r);
                } else {
                    groups.push(vec![r]);
                }
            }
        }
        for group in groups.iter().filter(|group| group.len() >= 3) {
            let read = decode_group(group).and_then(|read| reported(Format::Pdf417, read));
            let Some((format, read)) = read else {
                continue;
            };
            let x0 = group.iter().map(|r| r.x0).fold(f32::INFINITY, f32::min);
            let x1 = group.iter().map(|r| r.x1).fold(f32::NEG_INFINITY, f32::max);
            let (y0, y1) = (group[0].y, group[group.len() - 1].y);
            let (y0, y1) = symbol_height(group).map_or((y0, y1), |(a, b)| (a.min(y0), b.max(y1)));
            if results.iter().any(|r| {
                let [x, y] = r.polygon[0];
                r.text == read.text && (x - x0).hypot(y - y0) < (x1 - x0) * 0.3
            }) {
                continue;
            }
            let polygon = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
            results.push(Detection::from_payload(format, read, polygon, group.len()));
        }
    }
    results
}

/// Whether a quadrilateral reaches within a few pixels of the image border.
fn touches_border(polygon: &[[f32; 2]; 4], w: usize, h: usize) -> bool {
    let margin = 8.;
    polygon.iter().any(|p| {
        p[0] < margin
            || p[1] < margin
            || p[0] > usize_f32(w) - margin
            || p[1] > usize_f32(h) - margin
    })
}
/// Reads symbols at any angle in upright crops laid out along their guards, with the retry
/// limits of a scanner `mode` (0 Low, 1 Medium). A frame that localizes a symbol but reads
/// none is read again after sharpening.
pub fn detect(
    gray: &[u8],
    w: usize,
    h: usize,
    regions: &mut regions::Regions,
    mode: usize,
) -> (Vec<Detection>, bool) {
    let localized = |regions: &regions::Regions| {
        regions
            .candidates
            .iter()
            .filter(|region| region.format == Format::Pdf417)
            .count()
    };
    let before = localized(regions);
    let most = GRID_REREADS[mode.min(1)];
    let mut unread = Unread::new(most);
    let (results, limited) = detect_plain(gray, w, h, regions, &mut unread);
    // Blur in which the guards are still found but that merges the narrow runs of
    // every codeword: read the frame again after sharpening. Its regions stay those of
    // the plain pass.
    if results.is_empty() && localized(regions) > before && w * h <= qr_detect::SHARPEN_MAX_PIXELS {
        let sharp = qr_enhance::sharpen(gray, w, h);
        let (sharp_results, sharp_limited) =
            detect_plain(&sharp, w, h, &mut regions::Regions::default(), &mut unread);
        return (sharp_results, limited || sharp_limited);
    }
    (results, limited)
}

/// What is known of the localized symbols that stay unread.
struct Unread {
    /// Crops that may still be read by template matching.
    left: usize,
    /// How many again after a read.
    most: usize,
    /// Symbols of which the image shows too few codewords, whatever crop they are read from.
    incomplete: Vec<[[f32; 2]; 4]>,
}

impl Unread {
    fn new(most: usize) -> Self {
        Self {
            left: most,
            most,
            incomplete: Vec::new(),
        }
    }

    /// Whether a place shows a symbol that no crop of it can complete.
    fn given_up(&self, place: &[[f32; 2]; 4]) -> bool {
        let mut incomplete = self.incomplete.iter();
        incomplete.any(|symbol| regions::region_coverage(place, symbol) > 0.5)
    }
}

/// Read a localized proposal from an upright crop at `scale` times its size: laid out along
/// its rows, if they slope, or as it was localized; by template matching too, if `rereads`
/// allow, but for only one crop that shows row indicators. The rows run from right to left if
/// `reversed`.
fn read_proposal(
    gray: &[u8],
    (w, h): (usize, usize),
    polygon: [[f32; 2]; 4],
    scale: f32,
    reversed: bool,
    mut rereads: Option<&mut Unread>,
) -> Option<Vec<Detection>> {
    let ways = [reversed, touches_border(&polygon, w, h)];
    let crop = pdf_localize::rectify(gray, w, h, polygon, scale)?;
    let level = drift::measure(&crop.0, crop.1, crop.2).and_then(|drift| {
        // The right edge of the crop moves with the rows.
        let [left_top, top, bottom, left_bottom] = polygon;
        let share = drift / usize_f32(crop.2);
        let moved = |corner: [f32; 2]| [0, 1].map(|i| corner[i] + (bottom[i] - top[i]) * share);
        let level = [left_top, moved(top), moved(bottom), left_bottom];
        pdf_localize::rectify(gray, w, h, level, scale)
    });
    let allowed = rereads.as_ref().map(|unread| unread.left);
    for (pixels, width, height, mut t) in level.into_iter().chain([crop]) {
        let mut found = read_rows(&pixels, width, height, reversed);
        if found.is_empty()
            && let Some(rereads) = &mut rereads
            && Some(rereads.left) == allowed
        {
            let mut read = |pixels: &[u8], size: (usize, usize), t: &[f32; 8]| {
                let shown = |[x, y]: [f32; 2]| {
                    let place = qr_detect::map(t, x, y);
                    let inside = |i: usize, side: usize| (0. ..usize_f32(side)).contains(&place[i]);
                    inside(0, w) && inside(1, h)
                };
                grid::read(pixels, size, ways, shown, &mut rereads.left)
            };
            let mut result = read(&pixels, (width, height), &t);
            if let Some(Err(grid::Partial::CutOff(outline))) = result {
                let outline = outline.map(|[x, y]| qr_detect::map(&t, x, y));
                result = pdf_localize::rectify(gray, w, h, outline, scale).and_then(
                    |(pixels, width, height, placed)| {
                        t = placed;
                        read(&pixels, (width, height), &t)
                    },
                );
            }
            match result {
                Some(Ok(read)) => {
                    found = vec![read];
                    // More symbols of a sheet are worth the same effort.
                    rereads.left = rereads.most;
                }
                Some(Err(grid::Partial::Incomplete(outline))) => {
                    let outline = outline.map(|[x, y]| qr_detect::map(&t, x, y));
                    rereads.incomplete.push(outline);
                    return Some(Vec::new());
                }
                _ => {}
            }
        }
        if !found.is_empty() {
            for read in &mut found {
                read.polygon = read.polygon.map(|p| qr_detect::map(&t, p[0], p[1]));
            }
            return Some(found);
        }
    }
    Some(Vec::new())
}

/// One read of the symbols that their guards localize in `gray`.
fn detect_plain(
    gray: &[u8],
    w: usize,
    h: usize,
    regions: &mut regions::Regions,
    unread: &mut Unread,
) -> (Vec<Detection>, bool) {
    let mut results: Vec<Detection> = Vec::new();
    let (proposals, mut limited) = pdf_localize::proposals(gray, w, h);
    unread.left = unread.most;
    for pdf_localize::Proposal {
        quad: polygon,
        support,
        module,
        reversed,
    } in proposals
    {
        // The crop of a larger proposal can span several symbols of a sheet: only a read
        // of about the proposal's size covers it.
        let area = regions::area(&polygon).abs();
        if results.iter().any(|d| {
            regions::overlap(&d.polygon, &polygon) > 0.7
                && regions::area(&d.polygon).abs() <= area * 2.
        }) {
            continue;
        }
        regions.add(Format::Pdf417, polygon, 1., support);
        if unread.given_up(&polygon) {
            continue;
        }
        // Wide modules read as well from fewer pixels.
        let scale = (CROP_MODULE / module).min(1.);
        let scales: &[f32] = if area < SMALL_AREA {
            &[1., 2.]
        } else {
            &[scale]
        };
        let mut found = Vec::new();
        for &scale in scales {
            // The templates need the larger crop.
            let again = (Some(&scale) == scales.last()).then_some(&mut *unread);
            let reads = read_proposal(gray, (w, h), polygon, scale, reversed, again);
            limited |= reads.is_none();
            found = reads.unwrap_or_default();
            if !found.is_empty() {
                break;
            }
        }
        for read in found {
            let same = results.iter_mut().find(|d| {
                d.text == read.text && regions::overlap(&d.polygon, &read.polygon) > 0.65
            });
            match same {
                // A read from a crop of several symbols of a sheet can outline its neighbours
                // too; a smaller crop gives the symbol its own outline.
                Some(d) => {
                    if regions::area(&read.polygon).abs() < regions::area(&d.polygon).abs() * 0.5 {
                        d.polygon = read.polygon;
                    }
                }
                None => results.push(read),
            }
        }
    }
    drop_conflicting_corrections(&mut results);
    (results, limited)
}

/// Two different payloads decoded at the same place cannot both be right.
/// Low error-correction levels let a damaged row group "correct" into another
/// valid codeword, so the read that needed more corrections is dropped.
fn drop_conflicting_corrections(results: &mut Vec<Detection>) {
    let keep: Vec<bool> = results
        .iter()
        .map(|read| {
            read.error == 0.
                || !results.iter().any(|other| {
                    other.text != read.text
                        && other.error < read.error
                        && regions::overlap(&other.polygon, &read.polygon) > 0.5
                })
        })
        .collect();
    let mut keep = keep.into_iter();
    results.retain(|_| keep.next().unwrap_or(true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiformat::numeric::{f32_u8, f32_usize, usize_f32};
    use crate::multiformat::refined_runs;

    /// `pixels` turned and shrunk into the middle of a light image.
    fn turned(
        (pixels, w, h): &(Vec<u8>, usize, usize),
        shrink: f32,
        degrees: f32,
    ) -> (Vec<u8>, usize, usize) {
        let (width, height) = (320usize, 160usize);
        let (sin, cos) = degrees.to_radians().sin_cos();
        let value = |x: f32, y: f32| {
            let (x, y) = (x - 160., y - 80.);
            let along = (x * cos + y * sin) * shrink + usize_f32(*w) / 2.;
            let across = (y * cos - x * sin) * shrink + usize_f32(*h) / 2.;
            if along < 0. || across < 0. || along >= usize_f32(*w) || across >= usize_f32(*h) {
                return 255.;
            }
            f32::from(pixels[f32_usize(across) * w + f32_usize(along)])
        };
        let out = (0..width * height)
            .map(|at| {
                let (x, y) = (usize_f32(at % width), usize_f32(at / width));
                let sum: f32 = (0..16)
                    .map(|i| {
                        let part = |i: usize| (usize_f32(i) + 0.5) / 4.;
                        value(x + part(i % 4), y + part(i / 4))
                    })
                    .sum();
                f32_u8(sum / 16.)
            })
            .collect();
        (out, width, height)
    }

    #[test]
    fn small_tilted_symbols_without_a_stop_guard_read() {
        let symbol = grid::tests::render(false, 4.8, 1.);
        for degrees in [0., 5., -8.] {
            let (image, w, h) = turned(&symbol, 4., degrees);
            let mut regions = regions::Regions::default();
            let (reads, _) = detect_plain(&image, w, h, &mut regions, &mut Unread::new(4));
            assert_eq!(reads.len(), 1, "{degrees} degrees");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn macro_control_block_reports_the_sequence_position() {
        // Text "AB", then 928, index 00000 (codewords 111 100), file id (17, 53) as in the
        // example of ISO/IEC 15438 H.4, and the last-segment terminator 922.
        let code = [8, 1, 928, 111, 100, 17, 53, 922];
        let parsed = parse_payload(&code).expect("macro block parses");
        assert_eq!(parsed.text, "AB");
        let append = parsed.structured_append.expect("segment count is known");
        assert_eq!((append.index, append.count), (1, 1));
        assert_eq!(append.id.as_deref(), Some("017053"));
        // An id that would be an unfinished shift as text.
        let parsed = parse_payload(&[7, 1, 928, 111, 100, 899, 922]).expect("macro block parses");
        let append = parsed.structured_append.expect("segment count is known");
        assert_eq!(append.id.as_deref(), Some("899"));
    }

    #[test]
    fn macro_block_without_a_known_count_is_not_a_sequence() {
        let parsed = parse_payload(&[6, 1, 928, 111, 100, 1]).expect("macro block parses");
        assert!(parsed.structured_append.is_none());
    }

    #[test]
    fn eci_codeword_before_a_text_run_selects_its_charset() {
        let parsed = parse_payload(&[4, 927, 3, 1]).expect("ECI 3 parses");
        assert_eq!(parsed.text, "AB");
    }

    #[test]
    fn conflicting_reads_keep_the_one_with_fewer_corrections() {
        let read = |text: &str, x: f32, error: f32| {
            let polygon = [[x, 0.], [x + 100., 0.], [x + 100., 40.], [x, 40.]];
            Detection::new(Format::Pdf417, text.into(), polygon, 20, error)
        };
        let mut results = vec![
            read("right", 0., 0.),
            read("miscorrected", 5., 1.),
            read("elsewhere", 300., 2.),
            read("also uncorrected", 3., 0.),
        ];
        drop_conflicting_corrections(&mut results);
        let texts: Vec<_> = results.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["right", "elsewhere", "also uncorrected"]);
    }

    #[test]
    fn dense_lookup_matches_sorted_reference_for_every_pattern() {
        let reference = sorted_lookup_reference();
        for pattern in 0..(1_u32 << 17) {
            let expected = reference
                .binary_search_by_key(&pattern, |entry| entry.0)
                .ok()
                .map(|index| (reference[index].1, reference[index].2));
            assert_eq!(lookup(pattern), expected, "pattern {pattern:#07x}");
        }
        for row in CODES {
            for &pattern in &row {
                assert!(lookup(pattern).is_some());
            }
        }
    }

    #[test]
    fn dense_lookup_rejects_invalid_fixed_bits() {
        assert_eq!(lookup(0), None);
        assert_eq!(lookup(0x1_0001), None);
        assert_eq!(lookup(0xffff), None);
        for row in CODES {
            for &pattern in &row {
                assert_eq!(lookup(pattern | (1 << 20)), None);
            }
        }
    }

    #[test]
    #[expect(
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        reason = "Bounded test generator uses positive module widths and mirrors the integer guard's production casts."
    )]
    fn integer_guard_bounds_preserve_subpixel_accepted_starts() {
        let pattern = [8, 1, 1, 1, 1, 1, 1, 3];
        let mut seed = 48721_u32;
        let mut accepted = 0;
        for module in 1..=8 {
            for case in 0..512 {
                let mut random = || {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    seed
                };
                let mut widths = vec![5];
                widths.extend(
                    pattern.map(|n| (n * module + (random() % 3) as i32 - 1).max(1) as usize),
                );
                widths.push(5);
                let mut bits = Vec::new();
                let mut gray = Vec::new();
                for (i, width) in widths.into_iter().enumerate() {
                    let black = i % 2 == 1;
                    for _ in 0..width {
                        bits.push(black);
                        gray.push(if black {
                            (random() % 80) as u8
                        } else {
                            176 + (random() % 80) as u8
                        });
                    }
                }
                let reverse = case % 2 == 1;
                if reverse {
                    gray.reverse();
                }
                let (refined, offsets) = refined_runs(&bits, &gray, reverse);
                let expected =
                    linear::pattern_error(&refined[1..], &[8, 1, 1, 1, 1, 1, 1, 3]) <= 0.18;
                assert_eq!(accepted_start(&offsets, 1, &gray, reverse), expected);
                if expected {
                    accepted += 1;
                    assert!(possible_start(&offsets, 1));
                }
            }
        }
        assert!(accepted > 1000);
    }
    #[test]
    fn byte_compaction_continues_after_an_eci_boundary() {
        assert_eq!(
            payload(&[8, 901, 65, 927, 3, 66, 67, 900]),
            Some(b"ABC".to_vec())
        );
    }
    #[test]
    fn initialization_is_leading_metadata() {
        let read = parse_payload(&[3, 921, 1]).unwrap();
        assert_eq!(read.text, "AB");
        assert!(read.reader_initialization);
        assert!(parse_payload(&[4, 1, 921, 900]).is_none());
    }
    #[test]
    fn byte_shift_consumes_text_padding_shift() {
        assert_eq!(
            payload(&[5, 29, 913, 29, 13 * 30 + 4]),
            Some(b"A\x1dNE".to_vec())
        );
    }
    #[test]
    fn character_sets_change_at_eci_boundaries() {
        assert_eq!(
            payload(&[9, 927, 7, 913, 0xb0, 927, 3, 913, 0xa3]),
            Some("А£".as_bytes().to_vec())
        );
    }

    #[test]
    fn low_matches_the_codewords_of_a_blurred_symbol_against_gray_levels() {
        let symbol = grid::tests::render(true, 3., 2.);
        let (pixels, width, height) = shown(&symbol, symbol.1 + 60, 60);
        let mut regions = regions::Regions::default();
        let (reads, _) = detect_plain(&pixels, width, height, &mut regions, &mut Unread::new(4));
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn a_blurred_symbol_that_localizes_reads_after_sharpening() {
        let symbol = grid::tests::render(true, 3., 2.8);
        let (pixels, width, height) = shown(&symbol, symbol.1 + 60, 60);
        let mut regions = regions::Regions::default();
        let (reads, _) = detect_plain(&pixels, width, height, &mut regions, &mut Unread::new(4));
        assert!(reads.is_empty());
        let mut regions = regions::Regions::default();
        let (reads, _) = detect(&pixels, width, height, &mut regions, 0);
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn the_start_guard_tells_the_direction_in_which_a_symbol_is_read() {
        let [(mut sharp, w, h), (mut blurred, ..)] = [0.6, 2.].map(|blur| {
            let symbol = grid::tests::render(true, 3., blur);
            shown(&symbol, symbol.1 + 60, 60)
        });
        // As it is, then upside down.
        for reversed in [false, true] {
            let place = pdf_localize::proposals(&sharp, w, h).0.swap_remove(0);
            assert_eq!(place.reversed, reversed);
            // Read by its bars and by template matching.
            for pixels in [&sharp, &blurred] {
                let read = |reversed| {
                    let mut rereads = Unread::new(1);
                    let rereads = Some(&mut rereads);
                    read_proposal(pixels, (w, h), place.quad, 1., reversed, rereads).unwrap()
                };
                assert_eq!(read(reversed)[0].text, grid::tests::TEXT);
                assert!(read(!reversed).is_empty());
            }
            sharp.reverse();
            blurred.reverse();
        }
    }

    #[test]
    fn a_symbol_without_visible_narrow_bars_is_located_by_its_guard_and_reads() {
        let (pixels, width, height) = grid::tests::render(true, 4., 3.);
        let mut regions = regions::Regions::default();
        let (reads, _) = detect_plain(&pixels, width, height, &mut regions, &mut Unread::new(24));
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn grainy_symbols_with_wide_modules_read_from_smaller_crops() {
        for scale in [2, 4] {
            let (symbol, w, h) = grid::tests::render(true, 4., 0.6);
            let (width, height) = (w * scale, h * scale);
            let mut state = 1u32;
            let pixels: Vec<u8> = (0..width * height)
                .map(|i| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let level = symbol[i / width / scale * w + i % width / scale];
                    level.saturating_sub((state >> 26) as u8)
                })
                .collect();
            let mut regions = regions::Regions::default();
            let (reads, _) =
                detect_plain(&pixels, width, height, &mut regions, &mut Unread::new(24));
            assert_eq!(reads.len(), 1, "{scale}");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_symbol_that_fills_the_image_reads_in_both_directions() {
        let (symbol, w, h) = grid::tests::render(true, 3., 0.6);
        let (left, top) = (30, 8);
        let (width, height) = (w - 2 * left, h - 2 * top);
        let at = |x: usize, y: usize| symbol[(y + top) * w + x + left];
        let level: Vec<u8> = (0..width * height)
            .map(|i| at(i % width, i / width))
            .collect();
        let turned: Vec<u8> = (0..width * height)
            .map(|i| at(i / height, height - 1 - i % height))
            .collect();
        for (pixels, width, height) in [(level, width, height), (turned, height, width)] {
            let mut regions = regions::Regions::default();
            let (reads, _) =
                detect_plain(&pixels, width, height, &mut regions, &mut Unread::new(24));
            assert_eq!(reads.len(), 1, "{width} by {height}");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_crop_whose_rows_slope_is_laid_out_along_them() {
        // The rows sink by almost three of their heights over the symbol.
        let (pixels, w, h) = grid::tests::render(true, 3., 1.);
        let mut sloping = vec![255; w * (h + 24)];
        for (i, value) in sloping.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            if let Some(y) = y.checked_sub(x * 24 / w).filter(|&y| y < h) {
                *value = pixels[y * w + x];
            }
        }
        let size = (w, h + 24);
        let [right, bottom] = [w, h].map(usize_f32);
        let polygon = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
        let mut rereads = Unread::new(1);
        let reads = read_proposal(&sloping, size, polygon, 1., false, Some(&mut rereads)).unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
    }

    #[test]
    fn a_symbol_whose_rows_slope_is_matched_in_one_crop() {
        // The rows sink over the symbol, and no codeword is left between the row indicators.
        let (pixels, w, h) = grid::tests::render(true, 3., 1.);
        let mut sloping = vec![255; w * (h + 24)];
        for (i, value) in sloping.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            let codeword = (30 + 34 * 3..w - 30 - 35 * 3).contains(&x);
            if let Some(y) = y.checked_sub(x * 24 / w).filter(|&y| y < h && !codeword) {
                *value = pixels[y * w + x];
            }
        }
        let size = (w, h + 24);
        assert!(drift::measure(&sloping, size.0, size.1).is_some());
        let [right, bottom] = [size.0, size.1].map(usize_f32);
        let polygon = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
        let mut rereads = Unread::new(9);
        let reads = read_proposal(&sloping, size, polygon, 1., false, Some(&mut rereads)).unwrap();
        assert!(reads.is_empty());
        assert_eq!(rereads.left, 8);
    }

    #[test]
    fn a_crop_laid_out_along_other_print_reads_as_it_was_localized() {
        // Stripes below the symbol slope, and its own rows do not.
        // Template matching alone reads the blurred one.
        for blur in [1., 2.] {
            let (mut pixels, w, h) = grid::tests::render(true, 3., blur);
            let below = (0..w * 2 * h).map(|i| (i / w + i % w * 24 / w) / 6 % 2 == 0);
            pixels.extend(below.map(|dark| if dark { 0 } else { 255 }));
            let h = 3 * h;
            let drift = drift::measure(&pixels, w, h).unwrap();
            assert!((drift + 24.).abs() < 3., "{drift}");
            let [right, bottom] = [w, h].map(usize_f32);
            let polygon = [[0., 0.], [right, 0.], [right, bottom], [0., bottom]];
            let mut rereads = Unread::new(2);
            let reads =
                read_proposal(&pixels, (w, h), polygon, 1., false, Some(&mut rereads)).unwrap();
            assert_eq!(reads.len(), 1);
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_row_without_indicators_does_not_hinder_the_others() {
        let mut rows = grid::tests::symbol_rows();
        (rows[4].left, rows[4].right) = (None, None);
        rows.extend(grid::tests::symbol_rows());
        let payload = decode_group(&rows).unwrap();
        assert_eq!(payload.text, grid::tests::TEXT);
    }

    #[test]
    fn the_rows_that_some_lines_show_tell_the_height_of_the_symbol() {
        // Lines on the rows 2 to 5 of 9, and one with indicators that disagree.
        let mut rows = grid::tests::symbol_rows();
        rows.truncate(7);
        rows[6].right = Some(89);
        for row in &mut rows {
            row.y = 100. - 10. * row.y;
        }
        let (top, bottom) = symbol_height(&rows[2..]).unwrap();
        assert!((top - 15.).abs() < 0.1 && (bottom - 105.).abs() < 0.1);
    }

    /// The first `width` columns of a symbol, or more light ones, between `margin` light lines.
    fn shown(
        (pixels, w, _): &(Vec<u8>, usize, usize),
        width: usize,
        margin: usize,
    ) -> (Vec<u8>, usize, usize) {
        let blank = vec![255; margin * width];
        let mut image = blank.clone();
        for line in pixels.chunks(*w) {
            image.extend_from_slice(&line[..width.min(*w)]);
            image.resize(image.len().next_multiple_of(width), 255);
        }
        image.extend_from_slice(&blank);
        let height = image.len() / width;
        (image, width, height)
    }

    #[test]
    fn low_reads_a_symbol_that_the_image_border_cuts() {
        // The right indicator and the stop pattern are missing, or half the stop pattern.
        let symbol = grid::tests::render(true, 3., 0.6);
        for modules in [10 + 17 * 6, 10 + 17 * 7 + 9] {
            let (pixels, w, h) = shown(&symbol, 3 * modules, 60);
            let mut regions = regions::Regions::default();
            let (reads, _) = detect_plain(&pixels, w, h, &mut regions, &mut Unread::new(4));
            assert_eq!(reads.len(), 1, "{modules}");
            assert_eq!(reads[0].text, grid::tests::TEXT);
        }
    }

    #[test]
    fn a_symbol_that_the_image_border_cuts_in_half_is_matched_once() {
        // Ten of 18 rows of four lines, which begin on line 68.
        let symbol = grid::tests::render_wide(true, 2, 3., 1.);
        let (pixels, w, _) = shown(&symbol, symbol.1 + 60, 60);
        let h = 68 + 10 * 4;
        let mut regions = regions::Regions::default();
        let mut unread = Unread::new(24);
        // Once, and not again after sharpening.
        for matched in [1, 0] {
            let (reads, _) = detect_plain(&pixels[..w * h], w, h, &mut regions, &mut unread);
            assert!(reads.is_empty());
            assert_eq!(unread.left, 24 - matched);
        }
        assert_eq!((regions.candidates.len(), unread.incomplete.len()), (1, 1));
    }

    #[test]
    fn a_crop_that_cuts_rows_off_is_laid_out_anew() {
        let symbol = grid::tests::render(true, 3., 1.6);
        let (pixels, w, h) = shown(&symbol, symbol.1, 20);
        let right = usize_f32(w);
        // Seven of nine rows of eight lines, which begin on line 28.
        let polygon = [[0., 28.], [right, 28.], [right, 84.], [0., 84.]];
        let mut rereads = Unread::new(5);
        rereads.left = 2;
        let reads = read_proposal(&pixels, (w, h), polygon, 1., false, Some(&mut rereads)).unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].text, grid::tests::TEXT);
        let [[_, top], _, [_, bottom], _] = reads[0].polygon;
        assert!((top - 28.).abs() < 3. && (bottom - 100.).abs() < 3.);
        // A read allows as many more as before.
        assert_eq!(rereads.left, 5);
    }

    #[test]
    fn a_flat_symbol_between_the_sampled_rows_is_located() {
        // The places of 18 at which `height` lines with every fourth line of a symbol,
        // which falls by `slope`, give no proposal.
        let missed = |module, slope, height| {
            let (symbol, w, _) = grid::tests::render(true, module, 0.6);
            let places = (1200..1218).filter(|top| {
                let mut pixels = vec![255; w * height];
                for (y, line) in symbol.chunks(w).skip(8).take(72).step_by(4).enumerate() {
                    for (x, &pixel) in line.iter().enumerate() {
                        pixels[(top + y + f32_usize(usize_f32(x) * slope)) * w + x] = pixel;
                    }
                }
                pdf_localize::proposals(&pixels, w, height).0.is_empty()
            });
            places.count()
        };
        // Every twelfth line is probed.
        assert_eq!(missed(3., 0., 2400), 0);
        // Every eighteenth line is probed, and few of them cross the whole start pattern.
        let slanted = missed(2., 0.3, 3600);
        assert!(slanted < 18, "{slanted}");
    }

    #[test]
    fn a_stop_guard_that_runs_on_does_not_change_the_height() {
        let (mut pixels, w, h) = grid::tests::render(true, 3., 0.6);
        let line = pixels[8 * w..9 * w].to_vec();
        let stop = w - 30 - 54..w;
        for _ in 0..60 {
            let from = pixels.len();
            pixels.resize(from + w, 255);
            pixels[from..][stop.clone()].copy_from_slice(&line[stop.clone()]);
        }
        // The bars of the stop pattern go on below the symbol.
        for y in h - 8..h {
            pixels[y * w..][stop.clone()].copy_from_slice(&line[stop.clone()]);
        }
        let (found, _) = pdf_localize::proposals(&pixels, w, h + 60);
        let [_, _, [_, bottom], _] = found[0].quad;
        assert!((70. ..95.).contains(&bottom), "{bottom}");
    }

    #[test]
    fn print_below_a_symbol_does_not_pull_its_edge_down() {
        // A Compact symbol with print two lines below its right half.
        let (mut pixels, width, height) = grid::tests::render(false, 3., 0.6);
        pixels.resize(width * (height + 40), 255);
        for line in pixels.chunks_mut(width).skip(82).take(28) {
            for (x, level) in line.iter_mut().enumerate().skip(width / 2) {
                if x / 4 % 3 != 0 {
                    *level = 40;
                }
            }
        }
        let (found, _) = pdf_localize::proposals(&pixels, width, height + 40);
        assert!(found.iter().any(|p| {
            let side = |[x, y]: [f32; 2], [to, below]: [f32; 2]| (x - to).hypot(y - below);
            let (left, right) = (side(p.quad[0], p.quad[3]), side(p.quad[1], p.quad[2]));
            (left / right - 1.).abs() < 0.1 && left < 90.
        }));
    }

    #[test]
    fn rows_that_spread_are_outlined_by_both_edges() {
        // Seen at an angle: the rows leave the start guard askew and spread.
        let (symbol, width, height) = grid::tests::render(true, 3., 0.6);
        let (w, h) = (usize_f32(width), usize_f32(height));
        let tall = height * 3;
        for askew in [-0.2, 0.2] {
            let share = |x: f32| 0.6 + 0.4 * x / w;
            let pixels: Vec<u8> = (0..width * tall)
                .map(|i| {
                    let (x, y) = (usize_f32(i % width), usize_f32(i / width));
                    let middle = h * 1.5 + askew * (x - w / 2.);
                    let row = ((y - middle) / share(x) + h / 2.).round();
                    if (0. ..h).contains(&row) {
                        symbol[f32_usize(row) * width + i % width]
                    } else {
                        255
                    }
                })
                .collect();
            let (found, _) = pdf_localize::proposals(&pixels, width, tall);
            assert!(
                found.iter().any(|p| {
                    let [left, right] = [[0, 3], [1, 2]].map(|[a, b]| {
                        let ([x, y], [to, below]) = (p.quad[a], p.quad[b]);
                        (x - to).hypot(y - below)
                    });
                    (0.5..0.8).contains(&(left / right))
                }),
                "askew by {askew}"
            );
        }
    }

    #[test]
    fn a_stroke_across_a_guard_does_not_cut_the_symbol_short() {
        // A dark stroke covers the start guard and the quiet zone beside it.
        let (mut pixels, width, height) = grid::tests::render(true, 3., 0.6);
        for line in pixels.chunks_mut(width).skip(36).take(12) {
            line[..90].fill(30);
        }
        let (boxes, _) = pdf_localize::proposals(&pixels, width, height);
        let tallest = boxes
            .iter()
            .map(|p| p.quad)
            .map(|q| q[3][1].min(q[2][1]) - q[0][1].max(q[1][1]))
            .fold(0., f32::max);
        assert!(tallest > 66., "{tallest}");
    }

    /// The heights of the level crops of a symbol on `paper` whose start guard touches the
    /// left image border, with 200 lines of `surface` above and below it.
    fn heights_at_the_border(paper: u8, surface: u8) -> Vec<f32> {
        let (symbol, width, height) = grid::tests::render(true, 3., 0.6);
        let (cut, margin) = (29, 200);
        let size = (width - cut + 40, height + 2 * margin);
        let mut pixels = vec![surface; size.0 * size.1];
        for (y, line) in symbol.chunks(width).enumerate() {
            for (to, &level) in pixels[(y + margin) * size.0..].iter_mut().zip(&line[cut..]) {
                *to = level.min(paper);
            }
        }
        let (found, _) = pdf_localize::proposals(&pixels, size.0, size.1);
        found
            .iter()
            .map(|p| p.quad)
            .filter(|q| (q[0][1] - q[1][1]).abs() < 1.)
            .map(|q| q[3][1] - q[0][1])
            .collect()
    }

    #[test]
    fn a_guard_at_the_image_border_ends_with_the_symbol() {
        // White and gray paper, and a white label on a dark table.
        for (paper, surface) in [(255, 255), (150, 150), (255, 40)] {
            let heights = heights_at_the_border(paper, surface);
            assert_ne!(heights.len(), 0);
            for height in heights {
                assert!(
                    (60. ..120.).contains(&height),
                    "{paper} {surface}: {height}"
                );
            }
        }
    }
}

#[cfg(test)]
mod micro_metadata_tests {
    #[test]
    fn reader_initialization_is_metadata_before_text_latch() {
        let payload = super::micro_payload(&[921, 900, 29]).unwrap();
        assert_eq!(payload.text, "A");
        assert_eq!(payload.bytes, b"A");
        assert!(payload.reader_initialization);
        assert!(super::micro_payload(&[900, 29, 921]).is_none());
    }

    #[test]
    fn a_first_codeword_may_state_code_128_data_or_a_macro() {
        let read = |words: &[usize]| {
            let (format, read) = super::micro_symbol(words)?;
            assert_eq!(format, crate::Format::MicroPdf417);
            assert_eq!(read.text.as_bytes(), read.bytes);
            let identifier = read.syntax.identifier(format, &read.text)?;
            Some((read.text, identifier))
        };
        let some = |text: &str, identifier| Some((text.to_owned(), identifier));
        // The digits 1712345 with a 1 before them, in base 900.
        for (first, text, identifier) in [
            (904, "1712345", "]L3"),
            (907, "1712345", "]L3"),
            (909, "1712345", "]L4"),
            (911, "1712345", "]L5"),
            (914, "101712345", "]L3"),
            (915, "211712345", "]L3"),
        ] {
            assert_eq!(
                read(&[first, 14, 413, 645]),
                some(text, identifier),
                "{first}"
            );
        }
        for (first, identifier) in [(903, "]L3"), (906, "]L3"), (908, "]L4"), (910, "]L5")] {
            let fields = read(&[first, 900, 1, 903, 1]);
            assert_eq!(fields, some("AB\u{1d}AB", identifier), "{first}");
        }
        for (first, header) in [(916, "05"), (917, "06")] {
            let framed = format!("[)>\u{1e}{header}\u{1d}AB\u{1e}\u{4}");
            assert_eq!(read(&[first, 900, 1, 900]), some(&framed, "]L2"));
        }
        assert_eq!(read(&[918, 900, 1]), some("AB", "]L2"));
        assert_eq!(read(&[900, 1]), some("AB", "]L2"));
        // Packed fields, and data in an uncertain mode, also after a shift for one byte.
        for first in [903, 906, 908, 910, 916, 917, 918] {
            assert_eq!(read(&[first, 30, 61]), None, "{first}");
            assert_eq!(read(&[first, 913, 65, 61]), None, "{first}");
        }
        for first in [905, 912] {
            assert_eq!(read(&[first, 14, 413, 645]), None, "{first}");
            assert_eq!(read(&[first, 900, 1]), None, "{first}");
        }
    }
}
