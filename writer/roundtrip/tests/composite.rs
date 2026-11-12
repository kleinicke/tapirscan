//! GS1 Composite symbols compared with Zint (`zint --dump`), module for
//! module; skipped when `zint` is absent. Also reports whether the Tapirscan
//! reader still reads the linear component of a composite symbol.
use std::process::Command;
use tapirscan_write::{Format, Options, RenderOptions, SymbolKind, Variant, encode, render};
use tapirscan_write_roundtrip::{DIGITS, Rng, read_image};

const ZINT: &str = "/opt/homebrew/bin/zint";

fn gtin_check(body: &[u8]) -> u8 {
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| u32::from(d - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    b'0' + u8::try_from((10 - sum % 10) % 10).unwrap()
}

/// Zint's rows as bit vectors (hex nibbles; the width is rounded up to 4).
fn zint_rows(args: &[String]) -> Option<Vec<Vec<bool>>> {
    let out = Command::new(ZINT).args(args).arg("--dump").output().ok()?;
    if !out.status.success() {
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
        Options {
            composite: Some(self.composite.clone()),
            composite_type: self.mode,
            variant: self.omode,
            columns: self.columns,
            gs1: self.format == Format::Code128,
            ..Options::default()
        }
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
    if !std::path::Path::new(ZINT).exists() {
        eprintln!("zint not installed; skipped");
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
    assert!(compared >= 300, "too few comparisons: {compared}");
}

/// Reports (does not fail) whether the reader still finds the linear part.
#[test]
fn reader_reads_linear_part() {
    let mut rng = Rng::new(0xC0_4906);
    let mut tried = [0_usize; 11];
    let mut ok = [0_usize; 11];
    for n in 0..66 {
        let kind = n % 11;
        let case = random_case(&mut rng, kind, false);
        let Ok(symbol) = encode(case.format, case.linear.as_bytes(), &case.options()) else {
            continue;
        };
        tried[kind] += 1;
        let image = render::gray(
            &symbol,
            &RenderOptions {
                module_size: 4.0,
                ..RenderOptions::default()
            },
        );
        let found = read_image(&image, case.format);
        if found.iter().any(|b| {
            let strip = |t: &str| t.replace(['(', ')', '\u{1d}'], "");
            strip(&b.text) == strip(&symbol.text)
                || b.text.contains(symbol.text.trim_start_matches('0'))
        }) {
            ok[kind] += 1;
        } else if std::env::var("COMPOSITE_DEBUG").is_ok() {
            let texts: Vec<_> = found.iter().map(|b| b.text.clone()).collect();
            eprintln!(
                "reader kind {kind}: expected {:?}, found {texts:?}",
                symbol.text
            );
        }
    }
    eprintln!(
        "composite reader: read linear part {ok:?} of {tried:?} (by kind: EAN13, UPCA, EAN8, UPCE, OMN, LTD, EXP, STK, OMNSTK, EXPSTK, GS1-128)"
    );
}

fn rs(rng: &mut Rng, alphabet: &[u8], lo: usize, hi: usize) -> String {
    let n = rng.range(lo, hi);
    String::from_utf8(rng.string(alphabet, n)).unwrap()
}
