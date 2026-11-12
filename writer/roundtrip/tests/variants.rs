//! Application variants ([`Variant`]) against Zint 2.16, plus reader round
//! trips for the 2D ones (the reader reports the base format).

use std::process::Command;
use tapirscan_write::{Format, Linear, Options, Symbol, SymbolKind, Variant, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read};

const ZINT: &str = "/opt/homebrew/bin/zint";
const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const HIBC: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";

fn have_zint() -> bool {
    let ok = std::path::Path::new(ZINT).exists();
    if !ok {
        eprintln!("zint not found, skipping");
    }
    ok
}

/// Rows of `zint --dump`, trailing light modules removed.
fn zint(args: &[&str], data: &str) -> Vec<Vec<bool>> {
    let out = Command::new(ZINT)
        .args(["--notext", "--noquietzones", "--dump"])
        .args(args)
        .args(["-d", data])
        .output()
        .unwrap();
    assert!(out.status.success(), "zint {args:?} {data}: {out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| {
            l.chars()
                .filter_map(|c| c.to_digit(16))
                .flat_map(|v| (0..4).rev().map(move |b| v >> b & 1 == 1))
                .collect()
        })
        .collect()
}

/// Rows of a matrix symbol, or the single row of a linear one.
fn rows(symbol: &Symbol) -> Vec<Vec<bool>> {
    match &symbol.kind {
        SymbolKind::Linear(l) => vec![l.modules()],
        SymbolKind::Matrix(m) => (0..m.height)
            .map(|y| (0..m.width).map(|x| m.get(x, y)).collect())
            .collect(),
        _ => panic!("unexpected kind"),
    }
}

fn trim(rows: Vec<Vec<bool>>) -> Vec<Vec<bool>> {
    rows.into_iter()
        .map(|mut r| {
            while r.last() == Some(&false) {
                r.pop();
            }
            r
        })
        .collect()
}

/// Encode with `variant` and compare with Zint's `-b barcode`. Linear
/// symbols compare their one row (Zint dumps one row per bar row).
fn same(format: Format, variant: Variant, data: &str, options: &Options, args: &[&str]) -> Symbol {
    let o = Options {
        variant: Some(variant),
        ..options.clone()
    };
    let symbol = encode(format, data.as_bytes(), &o)
        .unwrap_or_else(|e| panic!("{variant} over {format} {data:?}: {e}"));
    let ours = trim(rows(&symbol));
    let mut theirs = trim(zint(args, data));
    if matches!(symbol.kind, SymbolKind::Linear(_)) {
        theirs.truncate(1);
        // Zint's DataBar row starts with its one-module left guard space.
        if theirs[0].first() == Some(&false) {
            theirs[0].remove(0);
        }
    }
    assert_eq!(
        ours, theirs,
        "{variant} over {format} {data:?} vs zint {args:?}"
    );
    assert_eq!(symbol.variant, Some(variant));
    symbol
}

/// Bar and space widths of one dumped row.
fn widths(row: &[bool]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut last = !row[0];
    for &m in row {
        if m == last {
            *out.last_mut().unwrap() += 1;
        } else {
            out.push(1);
            last = m;
        }
    }
    out
}

/// Like [`same`] for linear symbols whose encodation or wide:narrow ratio
/// may differ from Zint's while staying valid: both symbols must read back
/// to the same text.
fn same_text(format: Format, variant: Variant, data: &str, args: &[&str]) -> Symbol {
    let o = Options {
        variant: Some(variant),
        ..Options::default()
    };
    let symbol = encode(format, data.as_bytes(), &o)
        .unwrap_or_else(|e| panic!("{variant} over {format} {data:?}: {e}"));
    let SymbolKind::Linear(l) = &symbol.kind else {
        panic!("linear expected")
    };
    let mut theirs = symbol.clone();
    theirs.kind = SymbolKind::Linear(Linear {
        widths: widths(&trim(zint(args, data))[0]),
        height: l.height,
    });
    let texts = |s: &Symbol| read(s, 3.0).into_iter().map(|b| b.text).collect::<Vec<_>>();
    let (a, b) = (texts(&symbol), texts(&theirs));
    assert!(
        !a.is_empty() && a == b,
        "{variant} over {format} {data:?}: ours {a:?}, zint {b:?}"
    );
    assert_eq!(a[0], symbol.text);
    symbol
}

fn rejects(format: Format, variant: Variant, data: &str) {
    let o = Options {
        variant: Some(variant),
        ..Options::default()
    };
    assert!(
        encode(format, data.as_bytes(), &o).is_err(),
        "{variant} accepted {data:?}"
    );
}

fn str(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

#[test]
fn itf_variants() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(70);
    let none = Options {
        bearer: Some(0),
        ..Options::default()
    };
    for _ in 0..100 {
        let len = rng.range(1, 13);
        let d = str(&rng.string(DIGITS, len));
        let s = same(Format::Itf, Variant::Itf14, &d, &none, &["-b", "ITF14"]);
        assert_eq!(s.text.len(), 14);
        // GS1 AI forms are accepted.
        let full = format!("{d:0>13}");
        let with_ai = encode(
            Format::Itf,
            format!("(01){full}{}", &s.text[13..]).as_bytes(),
            &Options {
                variant: Some(Variant::Itf14),
                ..none.clone()
            },
        )
        .unwrap();
        assert_eq!(with_ai.text, s.text);
        let len = rng.range(1, 13);
        same(
            Format::Itf,
            Variant::Leitcode,
            &str(&rng.string(DIGITS, len)),
            &none,
            &["-b", "DPLEIT"],
        );
        let len = rng.range(1, 11);
        same(
            Format::Itf,
            Variant::Identcode,
            &str(&rng.string(DIGITS, len)),
            &none,
            &["-b", "DPIDENT"],
        );
    }
    rejects(Format::Itf, Variant::Itf14, "12345678901232");
    rejects(Format::Itf, Variant::Leitcode, "12345678901234");
    rejects(Format::Code128, Variant::Itf14, "123");

    // Default bearer box: 5 modules, quiet zones of 10 inside (Zint's SVG
    // for "1234567890123" is 165 x 60 with the bars at y 5..55).
    let s = encode(
        Format::Itf,
        b"1234567890123",
        &Options {
            variant: Some(Variant::Itf14),
            ..Options::default()
        },
    )
    .unwrap();
    let SymbolKind::Matrix(m) = &s.kind else {
        panic!("box is a matrix")
    };
    assert_eq!((m.width, m.height), (165, 60));
    let bars = trim(zint(&["-b", "ITF14"], "1234567890123"));
    for y in 0..60 {
        for x in 0..165 {
            let frame = !(5..55).contains(&y) || !(5..160).contains(&x);
            let bar = !frame && (15..150).contains(&x) && bars[0].get(x - 15) == Some(&true);
            assert_eq!(m.get(x, y), frame || bar, "box at {x},{y}");
        }
    }
}

#[test]
fn code39_variants() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(71);
    let check = Options {
        check_digits: Some(1),
        ..Options::default()
    };
    for i in 0..100 {
        let len = rng.range(1, 30);
        let d = str(&rng.string(HIBC, len));
        if i % 2 == 0 {
            same(
                Format::Code39,
                Variant::Logmars,
                &d,
                &Options::default(),
                &["-b", "LOGMARS"],
            );
        } else {
            same(
                Format::Code39,
                Variant::Logmars,
                &d,
                &check,
                &["-b", "LOGMARS", "--vers=1"],
            );
        }
        let len = rng.range(1, 60);
        let d = str(&rng.string(HIBC, len));
        same(
            Format::Code39,
            Variant::Hibc,
            &d,
            &Options::default(),
            &["-b", "HIBC_39"],
        );
        // VINs outside North America carry no check digit.
        let mut vin = rng.string(b"0123456789ABCDEFGHJKLMNPRSTUVWXYZ", 17);
        vin[0] = rng.string(b"6789JKLSWZ", 1)[0];
        same_text(Format::Code39, Variant::Vin, &str(&vin), &["-b", "VIN"]);
    }
    same_text(
        Format::Code39,
        Variant::Vin,
        "1M8GDM9AXKP042788",
        &["-b", "VIN"],
    );
    rejects(Format::Code39, Variant::Vin, "1M8GDM9A1KP042788");
    rejects(Format::Code39, Variant::Vin, "1M8GDM9AXKP04278O");
    rejects(Format::Code39, Variant::Logmars, &"A".repeat(31));
}

#[test]
fn code128_variants() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(72);
    let o = Options::default();
    for _ in 0..100 {
        let mut s10 = rng.string(UPPER, 2);
        s10.extend(rng.string(DIGITS, 8));
        s10.extend(rng.string(UPPER, 2));
        let s = same_text(
            Format::Code128,
            Variant::UpuS10,
            &str(&s10),
            &["-b", "UPUS10"],
        );
        assert_eq!(s.text.len(), 13);
        let with_check = s.text.clone();
        same_text(
            Format::Code128,
            Variant::UpuS10,
            &with_check,
            &["-b", "UPUS10"],
        );

        let d = str(&rng.string(ALNUM, 27));
        same_text(Format::Code128, Variant::Dpd, &d, &["-b", "DPD"]);
        let d = format!(
            "{}{}",
            char::from(rng.string(b"%!#&A9", 1)[0]),
            str(&rng.string(ALNUM, 27))
        );
        same_text(Format::Code128, Variant::Dpd, &d, &["-b", "DPD"]);

        let len = rng.range(1, 17);
        let d = str(&rng.string(DIGITS, len));
        same(Format::Code128, Variant::Sscc18, &d, &o, &["-b", "NVE18"]);
        let len = rng.range(1, 13);
        let d = str(&rng.string(DIGITS, len));
        same(Format::Code128, Variant::Ean14, &d, &o, &["-b", "EAN14"]);

        let len = rng.range(1, 60);
        let d = str(&rng.string(HIBC, len));
        same_text(Format::Code128, Variant::Hibc, &d, &["-b", "HIBC_128"]);
    }
    same(
        Format::Code128,
        Variant::Sscc18,
        "(00)123456789012345675",
        &o,
        &["-b", "NVE18"],
    );
    same(
        Format::Code128,
        Variant::Ean14,
        "0112345678901231",
        &o,
        &["-b", "EAN14"],
    );
    rejects(Format::Code128, Variant::Ean14, "12345678901234");
    rejects(Format::Code128, Variant::UpuS10, "EE876543219GB");
    rejects(Format::Code128, Variant::Dpd, "123");
}

#[test]
fn databar_truncated() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(73);
    for _ in 0..50 {
        let d = str(&rng.string(DIGITS, 13));
        let s = same(
            Format::DataBar,
            Variant::Truncated,
            &d,
            &Options::default(),
            &["-b", "DBAR_OMN"],
        );
        assert_eq!(s.height(), 13.0);
    }
}

/// Matrix comparisons for the 2D variants. Encodation choices may differ
/// from Zint's while staying valid, so each mismatch is also read back.
fn matrix_case(
    format: Format,
    variant: Variant,
    data: &str,
    options: &Options,
    args: &[&str],
    expect: &str,
) -> bool {
    let o = Options {
        variant: Some(variant),
        ..options.clone()
    };
    let symbol = encode(format, data.as_bytes(), &o)
        .unwrap_or_else(|e| panic!("{variant} over {format} {data:?}: {e}"));
    let read = read(&symbol, 4.0);
    assert!(
        read.iter().any(|b| b.text == expect),
        "{variant} over {format} {data:?} not read back: {:?}",
        read.iter().map(|b| b.text.clone()).collect::<Vec<_>>()
    );
    trim(rows(&symbol)) == trim(zint(args, data))
}

#[test]
fn hibc_2d() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(74);
    let o = Options::default();
    let mut differ = Vec::new();
    for (format, name) in [
        (Format::DataMatrix, "HIBC_DM"),
        (Format::QrCode, "HIBC_QR"),
        (Format::Pdf417, "HIBC_PDF"),
        (Format::MicroPdf417, "HIBC_MICPDF"),
        (Format::Aztec, "HIBC_AZTEC"),
    ] {
        for _ in 0..30 {
            let len = rng.range(1, 60);
            let d = str(&rng.string(HIBC, len));
            let symbol = encode(
                format,
                d.as_bytes(),
                &Options {
                    variant: Some(Variant::Hibc),
                    ..o.clone()
                },
            )
            .unwrap();
            if !matrix_case(format, Variant::Hibc, &d, &o, &["-b", name], &symbol.text) {
                differ.push(format!("{name} {d}"));
            }
        }
    }
    eprintln!(
        "HIBC 2D symbols differing from Zint (still read back): {}",
        differ.len()
    );
    for d in &differ {
        eprintln!("  {d}");
    }
}

#[test]
fn upnqr() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(75);
    let letters: Vec<char> = "abcčdefghijklmnoprsštuvzžABCČDEFGHIJKLMNOPRSŠTUVZŽ 0123456789\n.,-"
        .chars()
        .collect();
    for i in 0..40u8 {
        let len = rng.range(1, 380);
        let d: String = (0..len)
            .map(|_| letters[rng.range(0, letters.len() - 1)])
            .collect();
        // Zint's automatic mask choice uses its own penalty rules: force one.
        let mask = i % 8;
        let o = Options {
            mask: Some(mask),
            ..Options::default()
        };
        let s = same(
            Format::QrCode,
            Variant::UpnQr,
            &d,
            &o,
            &["-b", "UPNQR", &format!("--mask={mask}")],
        );
        let SymbolKind::Matrix(m) = &s.kind else {
            unreachable!()
        };
        assert_eq!(m.width, 77);
        let read = read(&s, 4.0);
        assert!(
            read.iter().any(|b| b.text == d),
            "UPNQR {d:?} not read back"
        );
    }
    assert!(
        encode(
            Format::QrCode,
            "€".as_bytes(),
            &Options {
                variant: Some(Variant::UpnQr),
                ..Options::default()
            }
        )
        .is_err()
    );
}

#[test]
fn mailmark_2d() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(76);
    let dest = [
        "SW1A1AA1A",
        "B11AA1A  ",
        "W1J0BH1A ",
        "EC1A1BB9Z",
        "CR04BB1A ",
        "         ",
        "XY11     ",
        "L1       ",
        "SW1A     ",
    ];
    let ret = ["SW1A1AA", "B11AA  ", "       ", "EC1A1BB", "M11AE  "];
    let mut differ = Vec::new();
    for i in 0..60 {
        let mut d = String::new();
        if i % 2 == 0 {
            d.push_str("JGB ");
        }
        d.push(char::from(rng.string(ALNUM, 1)[0]));
        d.push('1');
        d.push(char::from(rng.string(ALNUM, 1)[0]));
        d.push_str(&str(&rng.string(DIGITS, 15)));
        d.push_str(dest[rng.range(0, dest.len() - 1)]);
        d.push(char::from(rng.string(b"0123456", 1)[0]));
        d.push_str(ret[rng.range(0, ret.len() - 1)]);
        let extra = rng.range(0, 45);
        if extra > 0 {
            d.push_str("      ");
            d.push_str(&str(
                &rng.string(b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 ", extra)
            ));
        }
        let symbol = encode(
            Format::DataMatrix,
            d.as_bytes(),
            &Options {
                variant: Some(Variant::Mailmark2D),
                ..Options::default()
            },
        )
        .unwrap_or_else(|e| panic!("{d:?}: {e}"));
        let SymbolKind::Matrix(m) = &symbol.kind else {
            unreachable!()
        };
        let theirs = zint(&["-b", "MAILMARK_2D"], &d);
        assert_eq!(
            (m.width, m.height),
            (theirs[0].len().max(m.width), theirs.len()),
            "{d:?} size"
        );
        if !matrix_case(
            Format::DataMatrix,
            Variant::Mailmark2D,
            &d,
            &Options::default(),
            &["-b", "MAILMARK_2D"],
            &symbol.text,
        ) {
            differ.push(d);
        }
    }
    eprintln!(
        "Mailmark 2D symbols differing from Zint (still read back): {}",
        differ.len()
    );
    rejects(
        Format::DataMatrix,
        Variant::Mailmark2D,
        "JGB 012345678901234567890123",
    );
    rejects(
        Format::DataMatrix,
        Variant::Mailmark2D,
        "021123456712345678SW1A1AA1A1SW1A1AAX",
    );
}
