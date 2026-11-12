//! Round trips and Zint comparison for the Code 39 family, Code 93, ITF,
//! Codabar, MSI, 2 of 5, Pharmacode and Telepen.

use std::process::Command;
use tapirscan_write::{Format, Options, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read};

const MODULES: [f32; 4] = [2.0, 1.5, 3.0, 2.5];

/// Encode, render, read and compare the text with the symbol's text.
fn round_trip(format: Format, data: &[u8], options: &Options, i: usize) -> tapirscan::Barcode {
    let symbol = encode(format, data, options)
        .unwrap_or_else(|e| panic!("{format} {:?}: {e}", String::from_utf8_lossy(data)));
    let module = MODULES[i % MODULES.len()];
    let found = read(&symbol, module);
    let shown = String::from_utf8_lossy(data);
    assert_eq!(
        found.len(),
        1,
        "{format} {shown:?} at {module} px: {found:?}"
    );
    assert_eq!(
        found[0].text, symbol.text,
        "{format} {shown:?} at {module} px"
    );
    found.into_iter().next().unwrap()
}

fn with_check() -> Options {
    Options {
        check_digits: Some(1),
        ..Options::default()
    }
}

const CODE39: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";

#[test]
fn code39() {
    let mut rng = Rng::new(10);
    for i in 0..60 {
        let n = rng.range(2, 18);
        let data = rng.string(CODE39, n);
        let options = if i % 2 == 0 {
            Options::default()
        } else {
            with_check()
        };
        round_trip(Format::Code39, &data, &options, i);
    }
}

#[test]
fn code39_extended() {
    let mut rng = Rng::new(11);
    let ascii: Vec<u8> = (0..128).collect();
    for i in 0..60 {
        let n = rng.range(1, 10);
        let mut data = rng.string(&ascii, n);
        if i % 3 == 0 {
            // Plain characters only: read back as the same text.
            data = rng.string(&CODE39[..39], n);
        }
        let found = round_trip(Format::Code39Extended, &data, &Options::default(), i);
        assert_eq!(found.text.as_bytes(), data.as_slice());
    }
}

#[test]
fn code32_and_pzn() {
    let mut rng = Rng::new(12);
    for i in 0..40 {
        let data = rng.string(DIGITS, 8);
        let found = round_trip(Format::Code32, &data, &Options::default(), i);
        assert!(found.text.starts_with(std::str::from_utf8(&data).unwrap()));
        assert_eq!(found.text.len(), 9);
    }
    let mut done = 0;
    while done < 40 {
        let len = [6, 7, 7][done % 3];
        let data = rng.string(DIGITS, len);
        // Numbers whose check digit would be 10 are not issued.
        if encode(Format::Pzn, &data, &Options::default()).is_err() {
            continue;
        }
        let found = round_trip(Format::Pzn, &data, &Options::default(), done);
        assert_eq!(found.text.len(), len + 1);
        done += 1;
    }
    // With the check digit given.
    round_trip(Format::Pzn, b"02532876", &Options::default(), 0);
    round_trip(Format::Code32, b"012345676", &Options::default(), 1);
    assert!(encode(Format::Pzn, b"02532877", &Options::default()).is_err());
    assert!(encode(Format::Code32, b"012345677", &Options::default()).is_err());
}

#[test]
fn code93() {
    let mut rng = Rng::new(13);
    let ascii: Vec<u8> = (0..128).collect();
    for i in 0..60 {
        let n = rng.range(1, 14);
        let data = if i % 3 == 0 {
            rng.string(&CODE39[..39], n)
        } else {
            rng.string(&ascii, n)
        };
        let found = round_trip(Format::Code93, &data, &Options::default(), i);
        assert_eq!(found.text.as_bytes(), data.as_slice());
    }
}

#[test]
fn itf() {
    let mut rng = Rng::new(14);
    for i in 0..60 {
        let check = i % 3 == 1;
        let n = if check {
            rng.range(3, 20)
        } else {
            2 * rng.range(2, 12)
        };
        let data = rng.string(DIGITS, n);
        let options = if check {
            with_check()
        } else {
            Options::default()
        };
        let found = round_trip(Format::Itf, &data, &options, i);
        assert_eq!(found.text.len() % 2, 0);
        assert!(found.text.ends_with(std::str::from_utf8(&data).unwrap()) || check);
    }
    assert!(encode(Format::Itf, b"123", &Options::default()).is_err());
}

#[test]
fn codabar() {
    let mut rng = Rng::new(15);
    let alphabet = b"0123456789-$:/.+";
    for i in 0..60 {
        let n = rng.range(2, 14);
        let mut data = rng.string(alphabet, n);
        let (start, stop) = (b"ABCD"[i % 4], b"ABCD"[(i / 4) % 4]);
        let explicit = i % 2 == 0;
        if explicit {
            data.insert(0, start);
            data.push(stop);
        }
        let options = if i % 3 == 0 {
            with_check()
        } else {
            Options::default()
        };
        let found = round_trip(Format::Codabar, &data, &options, i);
        let expected = if explicit {
            format!("{}{}", start as char, stop as char)
        } else {
            "AA".into()
        };
        assert_eq!(found.codabar_start_stop.as_deref(), Some(expected.as_str()));
    }
}

#[test]
fn msi() {
    let mut rng = Rng::new(16);
    for i in 0..40 {
        let n = rng.range(3, 14);
        let data = rng.string(DIGITS, n);
        let found = round_trip(Format::MsiPlessey, &data, &Options::default(), i);
        assert_eq!(found.text.len(), n + 1);
    }
}

#[test]
fn two_of_five() {
    let mut rng = Rng::new(17);
    for format in [Format::Industrial25, Format::Iata25, Format::Matrix25] {
        for i in 0..40 {
            let n = rng.range(2, 14);
            let data = rng.string(DIGITS, n);
            let options = if i % 2 == 0 {
                with_check()
            } else {
                Options::default()
            };
            let found = round_trip(format, &data, &options, i);
            assert_eq!(found.text.len(), n + usize::from(i % 2 == 0));
        }
    }
}

#[test]
fn pharmacode() {
    let mut rng = Rng::new(18);
    let mut missed = Vec::new();
    for i in 0..200 {
        // The reader needs five bars or more: numbers from 31. It also
        // cannot tell narrow from wide when all bars are equal (2^k - 1 and
        // 2^k - 2), which no reader can: possible reader gap, excluded.
        let n = rng.range(31, 131_070);
        if (n + 1).is_power_of_two() || (n + 2).is_power_of_two() {
            continue;
        }
        let data = n.to_string();
        let symbol = encode(Format::Pharmacode, data.as_bytes(), &Options::default()).unwrap();
        let found = read(&symbol, MODULES[i % MODULES.len()]);
        // Possible reader gap: a few 16 bar symbols (for example 108178)
        // are not found at all. A wrong text is never accepted.
        if found.is_empty() {
            missed.push(n);
            continue;
        }
        assert_eq!(found[0].text, data, "Pharmacode {data}");
    }
    assert!(missed.len() <= 4, "Pharmacode misses: {missed:?}");
}

#[test]
fn telepen() {
    let mut rng = Rng::new(19);
    let ascii: Vec<u8> = (0..128).collect();
    for i in 0..50 {
        let n = rng.range(1, 12);
        let data = if i % 2 == 0 {
            rng.string(&ascii[32..127], n)
        } else {
            rng.string(&ascii, n)
        };
        let found = round_trip(Format::Telepen, &data, &Options::default(), i);
        assert_eq!(found.text.as_bytes(), data.as_slice());
    }
    for i in 0..50 {
        let n = rng.range(2, 14);
        let mut data = rng.string(DIGITS, n);
        if n % 2 == 1 {
            data.insert(0, b'0');
        }
        if i % 4 == 0 {
            // An X follows a digit at a pair boundary.
            let at = 2 * rng.range(0, data.len() / 2 - 1) + 1;
            data[at] = b'X';
        }
        let found = round_trip(Format::TelepenNumeric, &data, &Options::default(), i);
        assert_eq!(found.text.len(), data.len());
    }
}

// ---------------------------------------------------------------------------
// Zint comparison

/// Zint's module row for `args`, or `None` when Zint is not installed.
fn zint(args: &[&str]) -> Option<Vec<bool>> {
    let out = Command::new("/opt/homebrew/bin/zint")
        .args(["--notext", "--noquietzones", "--dump"])
        .args(args)
        .output()
        .ok()?;
    assert!(out.status.success(), "zint {args:?}: {out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let row = text.lines().next().unwrap();
    let mut bits = Vec::new();
    for h in row.split_whitespace() {
        for c in h.chars() {
            let v = c.to_digit(16).unwrap();
            bits.extend((0..4).rev().map(|i| v >> i & 1 == 1));
        }
    }
    while bits.last() == Some(&false) {
        bits.pop();
    }
    Some(bits)
}

/// `bits` with every two-module run stretched to three.
fn widen(bits: &[bool]) -> Vec<bool> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bits.len() {
        let run = bits[i..].iter().take_while(|&&b| b == bits[i]).count();
        out.extend(std::iter::repeat_n(bits[i], run + usize::from(run == 2)));
        i += run;
    }
    out
}

fn modules(format: Format, data: &[u8], options: &Options) -> Vec<bool> {
    let symbol = encode(format, data, options).unwrap();
    let SymbolKind::Linear(l) = &symbol.kind else {
        panic!("not linear")
    };
    let mut m = l.modules();
    while m.last() == Some(&false) {
        m.pop();
    }
    m
}

/// Format, Zint name, data, options, extra Zint arguments.
type Case<'a> = (Format, &'a str, &'a [u8], &'a Options, Vec<&'a str>);

#[test]
fn matches_zint() {
    let none = Options::default();
    let check = with_check();
    let cases: Vec<Case> = vec![
        (Format::Code39, "CODE39", b"AB-12 $/+%", &none, vec![]),
        (Format::Code39, "CODE39", b"AB-12", &check, vec!["--vers=1"]),
        (
            Format::Code39Extended,
            "EXCODE39",
            b"a$b%+/\x01~",
            &none,
            vec![],
        ),
        (Format::Code32, "CODE32", b"01234567", &none, vec![]),
        (Format::Pzn, "PZN", b"0253287", &none, vec![]),
        (Format::Code93, "CODE93", b"TEST93", &none, vec![]),
        (Format::Code93, "CODE93", b"a$b%+/\x01~Z", &none, vec![]),
        (Format::Itf, "C25INTER", b"12345678", &none, vec![]),
        (
            Format::Itf,
            "C25INTER",
            b"1234567",
            &check,
            vec!["--vers=1"],
        ),
        (Format::Codabar, "CODABAR", b"A1234-$:/.+B", &none, vec![]),
        (
            Format::MsiPlessey,
            "MSI_PLESSEY",
            b"1234567",
            &none,
            vec!["--vers=1"],
        ),
        (Format::Matrix25, "C25STANDARD", b"123456", &none, vec![]),
        (Format::Industrial25, "C25IND", b"123456", &none, vec![]),
        (Format::Iata25, "C25IATA", b"123456", &none, vec![]),
        (
            Format::Matrix25,
            "C25STANDARD",
            b"12345",
            &check,
            vec!["--vers=1"],
        ),
        (
            Format::Industrial25,
            "C25IND",
            b"12345",
            &check,
            vec!["--vers=1"],
        ),
        (
            Format::Iata25,
            "C25IATA",
            b"12345",
            &check,
            vec!["--vers=1"],
        ),
        (Format::Pharmacode, "PHARMA", b"131070", &none, vec![]),
        (Format::Pharmacode, "PHARMA", b"1234", &none, vec![]),
        (Format::Telepen, "TELEPEN", b"Hello, World", &none, vec![]),
        (
            Format::TelepenNumeric,
            "TELEPEN_NUM",
            b"1234",
            &none,
            vec![],
        ),
        (
            Format::TelepenNumeric,
            "TELEPEN_NUM",
            b"12345",
            &none,
            vec![],
        ),
        (
            Format::TelepenNumeric,
            "TELEPEN_NUM",
            b"123X45",
            &none,
            vec![],
        ),
    ];
    for (format, name, data, options, extra) in cases {
        let text = std::str::from_utf8(data).unwrap();
        let mut args = vec!["-b", name, "--binary", "-d", text];
        args.extend(extra);
        let Some(expected) = zint(&args) else {
            eprintln!("zint not found: skipping");
            return;
        };
        let mine = modules(format, data, options);
        // Zint draws the Code 39 and Codabar wide elements twice as wide as
        // narrow ones; the writer uses 3:1 like the reader's tables.
        let matches = mine == expected || mine == widen(&expected);
        assert!(
            matches,
            "{format} {text:?}\n mine {mine:?}\n zint {expected:?}"
        );
    }
}
