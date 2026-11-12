//! GS1 `DataBar` round trips through the reader and an exact comparison with
//! Zint's modules.
use std::process::Command;
use tapirscan_write::{Format, Options, SymbolKind, Variant, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read};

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

/// Rows of `0`/`1` characters from `zint --dump`, or `None` without zint.
fn zint_rows(barcode: u32, data: &str, extra: &[String]) -> Option<Vec<String>> {
    if !std::path::Path::new(ZINT).exists() {
        return None;
    }
    let out = Command::new(ZINT)
        .args(["-b", &barcode.to_string(), "-d", data, "--dump"])
        .args(extra)
        .output()
        .ok()?;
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
                        t.chars()
                            .map(|c| format!("{:04b}", c.to_digit(16).unwrap()))
                    })
                    .collect::<String>()
            })
            .collect(),
    )
}

fn bits(m: &[bool]) -> String {
    m.iter().map(|&b| if b { '1' } else { '0' }).collect()
}

/// Rows of a symbol with consecutive identical rows collapsed (Zint lists
/// each symbol row once).
fn symbol_rows(kind: &SymbolKind) -> Vec<String> {
    match kind {
        SymbolKind::Linear(l) => vec![format!("0{}", bits(&l.modules()))],
        SymbolKind::Matrix(m) => {
            let mut rows: Vec<String> = Vec::new();
            for y in 0..m.height {
                let r = bits(&m.modules[y * m.width..(y + 1) * m.width]);
                if rows.last() != Some(&r) {
                    rows.push(r);
                }
            }
            rows
        }
        _ => unreachable!(),
    }
}

fn compare(
    format: Format,
    barcode: u32,
    data: &str,
    zint_data: &str,
    options: &Options,
    extra: &[String],
) {
    let Some(zrows) = zint_rows(barcode, zint_data, extra) else {
        return;
    };
    let symbol = encode(format, data.as_bytes(), options).unwrap_or_else(|e| panic!("{data}: {e}"));
    let mine = symbol_rows(&symbol.kind);
    assert_eq!(mine.len(), zrows.len(), "{data}: row count");
    for (m, z) in mine.iter().zip(&zrows) {
        assert!(
            m.len() <= z.len(),
            "{data}: width {} vs zint {}",
            m.len(),
            z.len()
        );
        assert_eq!(m.as_str(), &z[..m.len()], "{format} {data} {extra:?}");
    }
}

fn gtin13(rng: &mut Rng) -> Vec<u8> {
    rng.string(DIGITS, 13)
}

#[test]
fn zint_omni_family() {
    let mut rng = Rng::new(10);
    for _ in 0..60 {
        let d = String::from_utf8(gtin13(&mut rng)).unwrap();
        compare(Format::DataBar, 29, &d, &d, &Options::default(), &[]);
        for (variant, b) in [(Variant::Stacked, 79), (Variant::StackedOmni, 80)] {
            let o = Options {
                variant: Some(variant),
                ..Options::default()
            };
            compare(Format::DataBar, b, &d, &d, &o, &[]);
        }
    }
}

#[test]
fn zint_limited() {
    let mut rng = Rng::new(11);
    for _ in 0..60 {
        let mut b = gtin13(&mut rng);
        b[0] = b'0' + u8::try_from(rng.range(0, 2)).unwrap();
        let d = String::from_utf8(b).unwrap();
        compare(Format::DataBarLimited, 30, &d, &d, &Options::default(), &[]);
    }
}

/// A GTIN-14 from its 13-digit body.
fn g14(body: &str) -> String {
    let c = gtin_check(body.as_bytes());
    format!("{body}{}", c as char)
}

/// Pairs of (our bracketed form, Zint's square-bracket form).
fn expanded_cases() -> Vec<(String, String)> {
    let g9 = g14("9061414199999");
    let g1 = g14("1061414199999");
    let g98 = g14("9889876543210");
    let raw = [
        format!("(01){g98}(3202)012345(15)991231"),
        format!("(01){g9}(3103)001234"),
        format!("(01){g9}(3103)032767"),
        format!("(01){g9}(3202)001234"),
        format!("(01){g9}(3203)021234"),
        format!("(01){g9}(3103)001234(11)210305"),
        format!("(01){g9}(3203)012345(17)991200"),
        format!("(01){g9}(3922)12345"),
        format!("(01){g9}(3932)97812345"),
        format!("(01){g1}(10)12345678"),
        format!("(01){g1}(10)ABC123(21)xyz"),
        format!("(01){g1}"),
        "(10)ABC123".to_string(),
        "(10)12345678901234567890(21)12345".to_string(),
        "(21)ABCDEFGHIJKLMNOPQRST".to_string(),
        "(10)abc123456a".to_string(),
        "(10)abc1234".to_string(),
        "(10)A1234567B(21)12".to_string(),
        "(10)AB.-/c(11)200101".to_string(),
        "(10)1(21)2(8004)34".to_string(),
        "(10)12345(21)6789".to_string(),
        "(90)1234567890123456789012345678".to_string(),
        format!("(01){g9}(3933)978303"),
    ];
    raw.iter()
        .map(|r| (r.clone(), r.replace('(', "[").replace(')', "]")))
        .collect()
}

#[test]
fn zint_expanded() {
    for (mine, zint) in expanded_cases() {
        compare(
            Format::DataBarExpanded,
            31,
            &mine,
            &zint,
            &Options::default(),
            &[],
        );
    }
}

#[test]
fn zint_expanded_stacked() {
    let mut bad = Vec::new();
    for (mine, zint) in expanded_cases() {
        for blocks in 1..=6u8 {
            let o = Options {
                columns: Some(blocks * 2),
                ..Options::default()
            };
            let extra = [format!("--cols={blocks}")];
            let r = std::panic::catch_unwind(|| {
                compare(Format::DataBarExpanded, 81, &mine, &zint, &o, &extra);
            });
            if r.is_err() {
                bad.push(format!("{mine} cols={blocks}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Encode, render, read and require exactly one barcode with the symbol's text.
fn round_trip(format: Format, data: &str, options: &Options, module: f32) {
    let symbol = encode(format, data.as_bytes(), options).unwrap_or_else(|e| panic!("{data}: {e}"));
    let found = read(&symbol, module);
    assert_eq!(
        found.len(),
        1,
        "{format} {data} {options:?} at {module}: {found:?}"
    );
    assert_eq!(
        found[0].text, symbol.text,
        "{format} {data} {options:?} at {module}"
    );
    assert_eq!(found[0].gs1, Some(true), "{format} {data}: gs1 flag");
}

const MODULES: [f32; 4] = [1.5, 2.0, 2.5, 3.0];

fn random_gtin(rng: &mut Rng, lead: Option<u8>) -> String {
    let mut b = gtin13(rng);
    if let Some(l) = lead {
        b[0] = b'0' + l;
    }
    let c = gtin_check(&b);
    b.push(c);
    String::from_utf8(b).unwrap()
}

#[test]
fn round_trip_omni_family() {
    let mut rng = Rng::new(20);
    for i in 0..48 {
        let g = random_gtin(&mut rng, None);
        let g13 = &g[..13];
        let module = MODULES[i % 4];
        for (variant, body) in [
            (None, g13),
            (Some(Variant::Stacked), g13),
            (Some(Variant::StackedOmni), g.as_str()),
            (None, g.as_str()),
        ] {
            let options = Options {
                variant,
                ..Options::default()
            };
            // The check digit is also accepted in the data.
            let data = format!("({}){}", "01", body);
            round_trip(Format::DataBar, &data, &options, module);
        }
    }
}

#[test]
fn round_trip_limited() {
    let mut rng = Rng::new(21);
    for i in 0..48 {
        let g = random_gtin(&mut rng, Some(u8::from(i % 2 == 1)));
        round_trip(
            Format::DataBarLimited,
            &g,
            &Options::default(),
            MODULES[i % 4],
        );
        round_trip(
            Format::DataBarLimited,
            &g[..13],
            &Options::default(),
            MODULES[(i + 1) % 4],
        );
    }
}

/// A random GS1 string using one Expanded encodation method per group.
fn random_expanded(rng: &mut Rng, kind: usize) -> String {
    let gtin = |rng: &mut Rng, lead: u8| random_gtin(rng, Some(lead));
    let alnum = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let text = |rng: &mut Rng, max: usize| {
        let n = rng.range(1, max);
        String::from_utf8(rng.string(alnum, n)).unwrap()
    };
    let digits = |rng: &mut Rng, max: usize| {
        let n = rng.range(1, max);
        String::from_utf8(rng.string(DIGITS, n)).unwrap()
    };
    match kind % 9 {
        0 => format!("(01){}", gtin(rng, 9)),
        1 => format!(
            "(01){}(3103){}",
            gtin(rng, 9),
            format_args!("{:06}", rng.range(0, 32767))
        ),
        2 => format!(
            "(01){}(3202){}(15){}",
            gtin(rng, 9),
            format_args!("{:06}", rng.range(0, 99999)),
            "991231"
        ),
        3 => format!("(01){}(3922){}", gtin(rng, 9), digits(rng, 9)),
        4 => format!("(01){}(3933){}{}", gtin(rng, 9), "978", digits(rng, 6)),
        5 => format!("(01){}(10){}", gtin(rng, 1), digits(rng, 12)),
        6 => format!(
            "(01){}(10){}(21){}",
            gtin(rng, 1),
            text(rng, 10),
            text(rng, 8)
        ),
        7 => format!("(10){}", text(rng, 20)),
        _ => format!(
            "(21){}(10){}(11){}",
            text(rng, 10),
            digits(rng, 9),
            "200101"
        ),
    }
}

#[test]
fn round_trip_expanded_linear() {
    let mut rng = Rng::new(22);
    for i in 0..90 {
        let data = random_expanded(&mut rng, i);
        round_trip(
            Format::DataBarExpanded,
            &data,
            &Options::default(),
            MODULES[i % 4],
        );
    }
}

#[test]
fn round_trip_expanded_stacked() {
    let mut rng = Rng::new(23);
    for i in 0..90 {
        let data = random_expanded(&mut rng, i);
        let columns = [2, 4, 6, 8][i % 4];
        let options = Options {
            columns: Some(columns),
            ..Options::default()
        };
        round_trip(
            Format::DataBarExpanded,
            &data,
            &options,
            MODULES[(i / 4) % 4],
        );
    }
}
