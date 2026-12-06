//! GS1 Composite symbols compared with Zint (`zint --dump`), module for
//! module; skipped when `zint` is absent. Also reports whether the Tapirscan
//! reader still reads the linear component of a composite symbol.
use std::process::Command;
use tapirscan_write::{Format, Options, RenderOptions, SymbolKind, Variant, encode, render};
use tapirscan_write_roundtrip::{DIGITS, Rng, read_formats, read_formats_in, zint_for, zint_path};

fn gtin_check(body: &[u8]) -> u8 {
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| u32::from(d - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    b'0' + u8::try_from((10 - sum % 10) % 10).unwrap()
}

/// Zint's rows as bit vectors (hex nibbles; the width is rounded up to 4), or
/// `None` when Zint refuses the input.
fn zint_rows(args: &[String]) -> Option<Vec<Vec<bool>>> {
    let out = Command::new(zint_path().expect("zint"))
        .args(args)
        .arg("--dump")
        .output()
        .expect("zint runs");
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.code().is_some() && message.contains("Error"),
            "zint {args:?} failed ({}): {message}",
            out.status
        );
        return None;
    }
    Some(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                l.split_whitespace()
                    .flat_map(|t| {
                        t.chars().flat_map(|c| {
                            let v = c.to_digit(16).unwrap();
                            (0..4).rev().map(move |i| (v >> i) & 1 == 1)
                        })
                    })
                    .collect()
            })
            .collect(),
    )
}

#[derive(Clone)]
struct Case {
    /// Zint symbology name.
    zint: &'static str,
    format: Format,
    /// Linear data in the form Zint's `--primary` and our `data` share.
    linear: String,
    composite: String,
    mode: Option<u8>,
    /// Our `Options::variant` (stacked `DataBar`) and `columns`.
    omode: Option<Variant>,
    columns: Option<u8>,
}

impl Case {
    fn options(&self) -> Options {
        let mut o = Options::default();
        o.composite = Some(self.composite.clone());
        o.composite_type = self.mode;
        o.variant = self.omode;
        o.columns = self.columns;
        o.gs1 = self.format == Format::Code128;
        o
    }

    fn zint_args(&self) -> Vec<String> {
        let mut a = vec![
            "-b".into(),
            self.zint.into(),
            "--gs1".into(),
            "-d".into(),
            self.composite.replace('(', "[").replace(')', "]"),
            format!(
                "--primary={}",
                self.linear.replace('(', "[").replace(')', "]")
            ),
        ];
        if let Some(m) = self.mode {
            a.push(format!("--mode={m}"));
        }
        if let Some(c) = self.columns {
            a.push(format!("--cols={}", (c / 2).max(2)));
        }
        a
    }
}

fn random_component(rng: &mut Rng, long: bool) -> String {
    const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    const MIXED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-./abcxyz";
    let date = |rng: &mut Rng| {
        format!(
            "{:02}{:02}{:02}",
            rng.range(0, 99),
            rng.range(1, 12),
            rng.range(1, 28)
        )
    };
    let mut s = String::new();
    let parts = if long {
        rng.range(4, 14)
    } else {
        rng.range(1, 3)
    };
    for _ in 0..parts {
        let pick = rng.range(0, 14);
        let piece = match pick {
            0 => format!("(11){}", date(rng)),
            1 => format!("(17){}", date(rng)),
            2 => format!("(15){}", date(rng)),
            3 => format!("(13){}", date(rng)),
            4 => format!("(10){}", rs(rng, ALNUM, 1, if long { 20 } else { 8 })),
            5 => format!("(21){}", rs(rng, ALNUM, 1, 20)),
            6 => format!("(37){}", rs(rng, DIGITS, 1, 8)),
            7 => format!(
                "(310{}){}",
                rng.range(0, 5),
                String::from_utf8(rng.string(DIGITS, 6)).unwrap()
            ),
            8 => format!("(30){}", rs(rng, DIGITS, 1, 8)),
            9 => format!("(90){}", rs(rng, ALNUM, 1, 30)),
            10 => format!("(91){}", rs(rng, MIXED, 1, if long { 60 } else { 12 })),
            11 => format!("(240){}", rs(rng, ALNUM, 1, 30)),
            12 => format!("(400){}", rs(rng, ALNUM, 1, 30)),
            13 => format!("(92){}", rs(rng, MIXED, 1, if long { 90 } else { 10 })),
            _ => format!("(20){}", String::from_utf8(rng.string(DIGITS, 2)).unwrap()),
        };
        // Repeated AIs are rejected by Zint; keep each AI once.
        let ai = &piece[..piece.find(')').unwrap()];
        if !s.contains(&format!("{ai})")) {
            s.push_str(&piece);
        }
    }
    if s.is_empty() {
        s.push_str("(10)ABC");
    }
    s
}

fn digits(rng: &mut Rng, n: usize) -> String {
    String::from_utf8(rng.string(DIGITS, n)).unwrap()
}

fn with_check(body: &str) -> String {
    let c = gtin_check(body.as_bytes());
    format!("{body}{}", char::from(c))
}

fn random_case(rng: &mut Rng, kind: usize, long: bool) -> Case {
    let composite = random_component(rng, long);
    let mode = [None, Some(1), Some(2)][rng.range(0, 2)];
    let base = |zint, format, linear| Case {
        zint,
        format,
        linear,
        composite: composite.clone(),
        mode,
        omode: None,
        columns: None,
    };
    let gtin14 = with_check(&format!("0{}", digits(rng, 12)));
    match kind {
        0 => base("EAN13_CC", Format::Ean13, digits(rng, 12)),
        1 => base("UPCA_CC", Format::Upca, digits(rng, 11)),
        2 => base("EAN8_CC", Format::Ean8, digits(rng, 7)),
        3 => base("UPCE_CC", Format::Upce, format!("0{}", digits(rng, 6))),
        4 => base("DBAR_OMN_CC", Format::DataBar, digits(rng, 13)),
        5 => base(
            "DBAR_LTD_CC",
            Format::DataBarLimited,
            format!("{}{}", rng.range(0, 1), digits(rng, 12)),
        ),
        6 => {
            let lin = format!(
                "(01){gtin14}(3103){}{}",
                digits(rng, 6),
                if rng.range(0, 1) == 0 {
                    format!("(10){}", rs(rng, b"ABC123", 1, 10))
                } else {
                    String::new()
                }
            );
            base("DBAR_EXP_CC", Format::DataBarExpanded, lin)
        }
        7 => {
            let mut c = base("DBAR_STK_CC", Format::DataBar, digits(rng, 13));
            c.omode = Some(Variant::Stacked);
            c
        }
        8 => {
            let mut c = base("DBAR_OMNSTK_CC", Format::DataBar, digits(rng, 13));
            c.omode = Some(Variant::StackedOmni);
            c
        }
        9 => {
            let lin = format!("(01){gtin14}(3103){}", digits(rng, 6));
            let mut c = base("DBAR_EXPSTK_CC", Format::DataBarExpanded, lin);
            c.columns = Some([4, 6, 8, 10][rng.range(0, 3)]);
            c
        }
        _ => {
            let n = rng.range(0, 3);
            let mut parts = vec![format!("(01){gtin14}")];
            for _ in 0..n {
                parts.push(match rng.range(0, 2) {
                    0 => format!("(10){}", rs(rng, b"ABCDEF0123456789", 1, 20)),
                    1 => format!(
                        "(15){:02}{:02}{:02}",
                        rng.range(0, 99),
                        rng.range(1, 12),
                        rng.range(1, 28)
                    ),
                    _ => format!("(3103){}", digits(rng, 6)),
                });
            }
            let lin = parts.concat();
            // Drop repeats of an AI by rebuilding with a single instance each.
            let mut seen = Vec::new();
            let mut clean = String::new();
            for part in lin.split('(').skip(1) {
                let ai = part.split(')').next().unwrap().to_string();
                if !seen.contains(&ai) {
                    seen.push(ai);
                    clean.push('(');
                    clean.push_str(part);
                }
            }
            let mut c = base("GS1_128_CC", Format::Code128, clean);
            if mode == Some(3) {
                c.mode = Some(3);
            }
            c
        }
    }
}

fn first_diff(a: &[Vec<bool>], b: &[Vec<bool>]) -> String {
    for (r, (x, y)) in a.iter().zip(b).enumerate() {
        if !row_same(x, y) {
            let c = x.iter().zip(y).position(|(p, q)| p != q);
            return format!("row {r}, module {c:?}, widths {} vs {}", x.len(), y.len());
        }
    }
    format!("rows {} vs {}", a.len(), b.len())
}

fn ours(case: &Case) -> Result<(Vec<Vec<bool>>, String), tapirscan_write::Error> {
    let s = encode(case.format, case.linear.as_bytes(), &case.options())?;
    let SymbolKind::Matrix(m) = &s.kind else {
        panic!("composite must be a matrix");
    };
    let rows = (0..m.height)
        .map(|y| (0..m.width).map(|x| m.get(x, y)).collect())
        .collect();
    Ok((rows, s.text))
}

/// Rows equal up to the nibble padding Zint's dump adds.
fn row_same(x: &[bool], y: &[bool]) -> bool {
    let n = x.len().min(y.len());
    x[..n] == y[..n]
        && x[n..].iter().all(|&v| !v)
        && y[n..].iter().all(|&v| !v)
        && x.len().abs_diff(y.len()) <= 3
}

/// Rows with runs of repeated rows merged: ours repeats rows to Zint's
/// drawn heights, the dump lists each once.
fn collapse(rows: &[Vec<bool>]) -> Vec<&Vec<bool>> {
    let mut out: Vec<&Vec<bool>> = Vec::new();
    for r in rows {
        if out.last().is_none_or(|l| !row_same(l, r)) {
            out.push(r);
        }
    }
    out
}

fn same(a: &[Vec<bool>], b: &[Vec<bool>]) -> bool {
    let (a, b) = (collapse(a), collapse(b));
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| row_same(x, y))
}

#[test]
fn matches_zint() {
    if zint_for("matches_zint").is_none() {
        return;
    }
    let mut rng = Rng::new(0xC0_4905);
    let mut compared = 0;
    let mut zint_refused = 0;
    let mut failures = Vec::new();
    let mut per_kind = [0_usize; 11];
    let mut modes = [0_usize; 4];
    let mut refused_kind = [0_usize; 11];
    let mut lenient = 0;
    for n in 0..440 {
        let kind = n % 11;
        let long = (n / 11) % 3 == 2;
        let mut case = random_case(&mut rng, kind, long);
        if kind == 10 && n % 2 == 0 {
            case.mode = Some(3);
        }
        let Some(theirs) = zint_rows(&case.zint_args()) else {
            // Zint rejects it: we must not produce a symbol either, unless it
            // is a Zint-side validation we do not replicate (counted).
            zint_refused += 1;
            refused_kind[kind] += 1;
            if ours(&case).is_ok() {
                lenient += 1;
                if std::env::var("COMPOSITE_DEBUG").is_ok() {
                    eprintln!("lenient: {:?}", case.zint_args());
                }
            }
            continue;
        };
        match ours(&case) {
            Ok((rows, _)) => {
                if same(&rows, &theirs) {
                    compared += 1;
                    per_kind[kind] += 1;
                    modes[usize::from(case.mode.unwrap_or(0))] += 1;
                } else {
                    if std::env::var("COMPOSITE_DEBUG").is_ok() {
                        let f = |r: &Vec<bool>| {
                            r.iter()
                                .map(|&b| if b { '1' } else { '0' })
                                .collect::<String>()
                        };
                        for (a, b) in rows.iter().zip(&theirs) {
                            if !row_same(a, b) {
                                eprintln!("ours   {}\ntheirs {}", f(a), f(b));
                            }
                        }
                    }
                    failures.push(format!(
                        "{} {:?} / {} mode {:?}: {}",
                        case.zint,
                        case.linear,
                        case.composite,
                        case.mode,
                        first_diff(&rows, &theirs)
                    ));
                }
            }
            Err(e) => failures.push(format!(
                "{} {:?} / {} mode {:?}: ours failed: {e}",
                case.zint, case.linear, case.composite, case.mode
            )),
        }
    }
    eprintln!(
        "composite: {compared} identical, {zint_refused} refused by zint {refused_kind:?} ({lenient} of them we encode anyway), per kind {per_kind:?}, by requested mode {modes:?}"
    );
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The cases are deterministic: Zint 2.16 refuses 37 of the 440, and we
    // refuse those too.
    assert_eq!(lenient, 0, "symbols for input that Zint refuses");
    assert!(compared >= 400, "too few comparisons: {compared}");
}

/// The characters of a bracketed or raw element string, without separators.
fn bare(text: &str) -> String {
    text.replace(['(', ')', '[', ']', '\u{1d}'], "")
}

/// The element string a read of `case` reports, without separators.
fn expected(case: &Case) -> String {
    let linear = bare(&case.linear);
    let gtin = |body: &str| format!("01{body:0>13}{}", char::from(gtin_check(body.as_bytes())));
    let linear = match case.format {
        Format::Ean13 | Format::Upca | Format::Ean8 | Format::DataBar | Format::DataBarLimited => {
            gtin(&linear)
        }
        // Number system 0 and six digits of the zero-suppressed form.
        Format::Upce => gtin(&upce_body(&linear)),
        _ => linear,
    };
    linear + &bare(&case.composite)
}

/// The eleven UPC-A digits of a UPC-E body of seven digits.
fn upce_body(digits: &str) -> String {
    let d = &digits[1..];
    let body = match d.as_bytes()[5] {
        b'0'..=b'2' => format!("{}{}0000{}", &d[..2], &d[5..], &d[2..5]),
        b'3' => format!("{}00000{}", &d[..3], &d[3..5]),
        b'4' => format!("{}00000{}", &d[..4], &d[4..5]),
        _ => format!("{}0000{}", &d[..5], &d[5..]),
    };
    format!("{}{body}", &digits[..1])
}

/// `image` turned clockwise by `quarters` quarter turns.
fn turned(image: &tapirscan_write::Image, quarters: usize) -> tapirscan_write::Image {
    let (mut data, mut w, mut h) = (image.data.clone(), image.width, image.height);
    for _ in 0..quarters {
        data = (0..w * h)
            .map(|i| data[(h - 1 - i % h) * w + i / h])
            .collect();
        (w, h) = (h, w);
    }
    tapirscan_write::Image {
        data,
        width: w,
        height: h,
        ..image.clone()
    }
}

/// Every linear type with a component reads from a rendered image as one
/// composite, in all four orientations.
#[test]
fn reader_reads_composites() {
    let mut rng = Rng::new(0xC0_4906);
    let mut tried = [0_usize; 11];
    let mut ok = [0_usize; 11];
    let mut wrong = Vec::new();
    for n in 0..66 {
        let kind = n % 11;
        let case = random_case(&mut rng, kind, false);
        let Ok(symbol) = encode(case.format, case.linear.as_bytes(), &case.options()) else {
            continue;
        };
        let image = render::gray(&symbol, &{
            let mut o = RenderOptions::default();
            o.module_size = Some(4.0);
            o
        })
        .expect("renders");
        for quarters in 0..4 {
            tried[kind] += 1;
            let found = read_formats(
                &turned(&image, quarters),
                tapirscan::Format::Gs1Composite.into(),
            );
            let texts: Vec<_> = found.iter().map(|b| bare(&b.text)).collect();
            if texts == [expected(&case)] {
                ok[kind] += 1;
            } else {
                if !texts.is_empty() {
                    wrong.push((kind, quarters, expected(&case), texts.clone()));
                }
                eprintln!(
                    "missed kind {kind} turn {quarters}: {:?} / {:?} mode {:?}: {texts:?}",
                    case.linear, case.composite, case.mode
                );
            }
        }
    }
    eprintln!(
        "composite reader: {ok:?} of {tried:?} (by kind: EAN13, UPCA, EAN8, UPCE, OMN, LTD, EXP, STK, OMNSTK, EXPSTK, GS1-128)"
    );
    assert!(wrong.is_empty(), "wrong reads: {wrong:#?}");
    assert_eq!(ok, tried, "composites missed");
}

/// A composite result names the format of its linear symbol and where the
/// linear element string ends in its text, in Medium mode as in High.
#[test]
fn composite_results_name_their_linear_part() {
    let mut rng = Rng::new(0xC0_4907);
    let mut missed = Vec::new();
    for kind in 0..11 {
        let case = random_case(&mut rng, kind, false);
        let symbol = encode(case.format, case.linear.as_bytes(), &case.options())
            .unwrap_or_else(|e| panic!("{}: {e}", case.zint));
        let image = render::gray(&symbol, &{
            let mut o = RenderOptions::default();
            o.module_size = Some(4.0);
            o
        })
        .expect("renders");
        let linear_format = match case.format {
            Format::Ean13 => tapirscan::Format::Ean13,
            Format::Upca => tapirscan::Format::Upca,
            Format::Ean8 => tapirscan::Format::Ean8,
            Format::Upce => tapirscan::Format::Upce,
            Format::DataBar => tapirscan::Format::DataBar,
            Format::DataBarLimited => tapirscan::Format::DataBarLimited,
            Format::DataBarExpanded => tapirscan::Format::DataBarExpanded,
            _ => tapirscan::Format::Code128,
        };
        for mode in [tapirscan::Mode::Medium, tapirscan::Mode::High] {
            let found = read_formats_in(&image, tapirscan::Format::Gs1Composite.into(), mode);
            let [barcode] = found.as_slice() else {
                missed.push((case.zint, mode, found.len()));
                continue;
            };
            let composite = barcode.composite.expect("composite parts");
            assert_eq!(composite.linear_format, linear_format, "{}", case.zint);
            let (linear, component) = barcode.text.split_at(composite.linear_length);
            assert_eq!(bare(linear) + &bare(component), expected(&case));
            assert_eq!(
                bare(component),
                bare(&case.composite),
                "{} {mode:?}",
                case.zint
            );
        }
    }
    assert!(missed.is_empty(), "missed: {missed:?}");
}

/// A component which starts with an AI 90 value the encoder compacts: up to
/// three digits and a letter, a tail from one of the three encodations, and
/// often a following field whose AI may be left out.
/// White canvas holding `parts` one below the other, or side by side.
fn sheet(parts: &[tapirscan_write::Image], beside: bool) -> tapirscan_write::Image {
    let along = |p: &tapirscan_write::Image| if beside { p.width } else { p.height };
    let across = |p: &tapirscan_write::Image| if beside { p.height } else { p.width };
    let length: usize = parts.iter().map(along).sum();
    let breadth = parts.iter().map(across).max().unwrap_or(0);
    let (width, height) = if beside {
        (length, breadth)
    } else {
        (breadth, length)
    };
    let mut data = vec![255; width * height];
    let mut start = 0;
    for part in parts {
        let (x, y) = if beside { (start, 0) } else { (0, start) };
        for (row, line) in part.data.chunks(part.width).enumerate() {
            data[(y + row) * width + x..][..part.width].copy_from_slice(line);
        }
        start += along(part);
    }
    tapirscan_write::Image {
        data,
        width,
        height,
        ..parts[0].clone()
    }
}

/// Several composites on one image each keep their own two parts, including
/// neighbours of the same linear type.
#[test]
fn reader_reads_several_composites() {
    let mut rng = Rng::new(0xC0_5EE7);
    let mut wrong = Vec::new();
    for n in 0..33 {
        let kinds = [n % 11, if n < 11 { n % 11 } else { (n * 5 + 3) % 11 }];
        let mut want = Vec::new();
        let mut parts = Vec::new();
        for kind in kinds {
            // Some random UPC-E numbers have no zero-suppressed form.
            let (case, symbol) = std::iter::repeat_with(|| random_case(&mut rng, kind, false))
                .take(100)
                .find_map(|case| {
                    let symbol = encode(case.format, case.linear.as_bytes(), &case.options());
                    symbol.ok().map(|symbol| (case, symbol))
                })
                .expect("every linear type encodes");
            parts.push(
                render::gray(&symbol, &{
                    let mut o = RenderOptions::default();
                    o.module_size = Some(3.0);
                    o
                })
                .expect("renders"),
            );
            want.push(expected(&case));
        }
        want.sort();
        for beside in [false, true] {
            let image = sheet(&parts, beside);
            for quarters in [0, 1] {
                let found = read_formats(
                    &turned(&image, quarters),
                    tapirscan::Format::Gs1Composite.into(),
                );
                let mut texts: Vec<_> = found.iter().map(|b| bare(&b.text)).collect();
                texts.sort();
                if texts != want {
                    wrong.push((kinds, beside, quarters, want.clone(), texts));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}

fn compacted_ninety(rng: &mut Rng) -> Vec<(&'static str, String)> {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    const MIXED: &[u8] = b"ABCXYZ0123456789-./abcxyz";
    let mut value = match rng.range(0, 3) {
        0 => String::new(),
        1 => rs(rng, b"123456789", 1, 1),
        2 => format!("{}{}", rng.range(1, 9), rs(rng, DIGITS, 1, 1)),
        _ => format!("{}{}", rng.range(1, 9), rs(rng, DIGITS, 2, 2)),
    };
    value += &rs(rng, LETTERS, 1, 1);
    value += &match rng.range(0, 3) {
        0 => String::new(),
        1 => rs(rng, LETTERS, 1, 12),
        2 => rs(rng, DIGITS, 1, 12),
        _ => {
            let set = if rng.range(0, 1) == 0 { ALNUM } else { MIXED };
            rs(rng, set, 1, 12)
        }
    };
    let mut fields = vec![("90", value)];
    match rng.range(0, 3) {
        0 => {}
        1 => fields.push(("21", rs(rng, ALNUM, 1, 10))),
        2 => fields.push(("8004", format!("1234567{}", rs(rng, ALNUM, 1, 8)))),
        _ => fields.push(("10", rs(rng, ALNUM, 1, 8))),
    }
    if fields.len() > 1 && rng.range(0, 2) == 0 {
        fields.push(("91", rs(rng, MIXED, 1, 8)));
    }
    fields
}

/// Compacted AI 90 components read back with their separators, in all three
/// component types.
#[test]
fn reader_reads_compacted_ai90() {
    let with_zint = zint_for("reader_reads_compacted_ai90 (Zint comparison)").is_some();
    let mut compared = 0;
    let mut rng = Rng::new(0xC0_4907);
    let mut read = [0_usize; 3];
    let mut failures = Vec::new();
    for n in 0..360 {
        let fields = compacted_ninety(&mut rng);
        let composite = fields
            .iter()
            .map(|(ai, v)| ["(", ai, ")", v].concat())
            .collect::<String>();
        let element = fields
            .iter()
            .map(|(ai, v)| format!("{ai}{v}"))
            .collect::<Vec<_>>()
            .join("\u{1d}");
        let component = n % 3;
        let body = digits(&mut rng, 12);
        let gtin = with_check(&format!("0{body}"));
        let case = Case {
            zint: if component == 2 {
                "GS1_128_CC"
            } else {
                "EAN13_CC"
            },
            format: if component == 2 {
                Format::Code128
            } else {
                Format::Ean13
            },
            linear: if component == 2 {
                format!("(01){gtin}")
            } else {
                body.clone()
            },
            composite,
            mode: Some([1, 2, 3][component]),
            omode: None,
            columns: None,
        };
        let Ok((rows, _)) = ours(&case) else {
            continue;
        };
        if with_zint && let Some(theirs) = zint_rows(&case.zint_args()) {
            assert!(
                same(&rows, &theirs),
                "differs from Zint: {}",
                case.composite
            );
            compared += 1;
        }
        let symbol = encode(case.format, case.linear.as_bytes(), &case.options()).unwrap();
        let image = render::gray(&symbol, &{
            let mut o = RenderOptions::default();
            o.module_size = Some(4.0);
            o
        })
        .expect("renders");
        let texts: Vec<_> = read_formats(&image, tapirscan::Format::Gs1Composite.into())
            .iter()
            .map(|b| b.text.clone())
            .collect();
        let expected = format!("01{gtin}{element}");
        if texts == [expected.clone()] {
            read[component] += 1;
        } else {
            failures.push(format!("{}: {texts:?} for {expected:?}", case.composite));
        }
    }
    eprintln!(
        "compacted AI 90 read by component type CC-A, CC-B, CC-C: {read:?} ({compared} identical to Zint)"
    );
    assert!(
        !with_zint || compared >= 350,
        "too few comparisons: {compared}"
    );
    assert!(
        failures.is_empty(),
        "{} misreads:\n{}",
        failures.len(),
        failures[..failures.len().min(15)].join("\n")
    );
    assert!(read.iter().all(|&count| count >= 100), "{read:?}");
}

fn rs(rng: &mut Rng, alphabet: &[u8], lo: usize, hi: usize) -> String {
    let n = rng.range(lo, hi);
    String::from_utf8(rng.string(alphabet, n)).unwrap()
}
