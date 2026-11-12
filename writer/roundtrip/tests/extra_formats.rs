//! Code 11, Korea Post, POSTNET, PLANET and DX film edge against Zint. The
//! reader does not read these formats yet, so Zint equality is the check.

use std::fmt::Write as _;
use std::process::Command;
use tapirscan_write::{Format, Options, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng};

const ZINT: &str = "/opt/homebrew/bin/zint";

/// Rows of `zint --dump`.
fn zint(args: &[&str]) -> Vec<Vec<bool>> {
    let out = Command::new(ZINT)
        .args(["--notext", "--noquietzones", "--dump"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "zint {args:?}: {out:?}");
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

fn trim(mut row: Vec<bool>) -> Vec<bool> {
    while row.last() == Some(&false) {
        row.pop();
    }
    row
}

fn have_zint() -> bool {
    let ok = std::path::Path::new(ZINT).exists();
    if !ok {
        eprintln!("zint not found, skipping");
    }
    ok
}

/// Linear symbol modules vs Zint's single row.
fn linear(format: Format, data: &[u8], options: &Options, args: &[&str]) -> String {
    let symbol = encode(format, data, options).unwrap();
    let SymbolKind::Linear(l) = &symbol.kind else {
        panic!("not linear")
    };
    let text = String::from_utf8_lossy(data).into_owned();
    let mut a = args.to_vec();
    a.extend(["-d", &text]);
    let theirs = zint(&a);
    assert_eq!(
        trim(l.modules()),
        trim(theirs[0].clone()),
        "{format} {text}"
    );
    symbol.text
}

#[test]
fn code11() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(40);
    for i in 0..300 {
        let len = rng.range(1, 40);
        let data = rng.string(b"0123456789-", len);
        let checks = [2u8, 1, 0][i % 3];
        let options = Options {
            check_digits: Some(checks),
            ..Options::default()
        };
        // Zint: no version = 2 check digits, 1 = one, 2 = none.
        let mut args = vec!["-b", "CODE11"];
        args.extend([None, Some("--vers=1"), Some("--vers=2")][i % 3]);
        let text = linear(Format::Code11, &data, &options, &args);
        assert_eq!(text.len(), data.len() + usize::from(checks));
    }
}

#[test]
fn korea_post() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(41);
    for _ in 0..200 {
        let len = rng.range(1, 6);
        let data = rng.string(DIGITS, len);
        let text = linear(
            Format::KoreaPost,
            &data,
            &Options::default(),
            &["-b", "KOREAPOST"],
        );
        assert_eq!(text.len(), 7);
    }
}

#[test]
fn postnet_planet() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(42);
    for i in 0..300 {
        let (format, name) = if i % 2 == 0 {
            (Format::Postnet, "POSTNET")
        } else {
            (Format::Planet, "PLANET")
        };
        let len = [5, 9, 11, 13, rng.range(1, 38)][i % 5];
        let data = rng.string(DIGITS, len);
        let symbol = encode(format, &data, &Options::default()).unwrap();
        let SymbolKind::Matrix(m) = &symbol.kind else {
            panic!("not matrix")
        };
        let text = String::from_utf8(data.clone()).unwrap();
        let theirs = zint(&["-b", name, "-d", &text]);
        // Zint: row 0 holds the tall bars' upper part, row 1 every bar.
        let top: Vec<bool> = (0..m.width).map(|x| m.get(x, 0)).collect();
        let bottom: Vec<bool> = (0..m.width).map(|x| m.get(x, m.height - 1)).collect();
        assert_eq!(top, theirs[0][..m.width], "{name} {text}");
        assert_eq!(bottom, theirs[1][..m.width], "{name} {text}");
        assert_eq!(symbol.text.len(), len + 1);
    }
}

#[test]
fn dx_film_edge() {
    if !have_zint() {
        return;
    }
    let mut rng = Rng::new(43);
    let mut inputs: Vec<String> = vec![
        "79-7".into(),
        "1271".into(),
        "012710".into(),
        "79-7/12A".into(),
        "79-7/S".into(),
        "79-7/KA".into(),
        "16/F".into(),
        "2047/63".into(),
    ];
    for i in 0..200 {
        let p1 = rng.range(1, 127);
        let p2 = rng.range(0, 15);
        let mut s = match i % 3 {
            0 => format!("{p1}-{p2}"),
            1 => format!("{:04}", p1 * 16 + p2),
            _ => format!("{}{:04}{}", rng.range(0, 9), p1 * 16 + p2, rng.range(0, 9)),
        };
        if i % 2 == 1 {
            let _ = write!(s, "/{}", rng.range(0, 63));
            if i % 4 == 1 {
                s.push('A');
            }
        }
        if s.len() <= 10 {
            inputs.push(s);
        }
    }
    for s in &inputs {
        let symbol = encode(Format::DxFilmEdge, s.as_bytes(), &Options::default()).unwrap();
        let SymbolKind::Matrix(m) = &symbol.kind else {
            panic!("not matrix")
        };
        let theirs = zint(&["-b", "DXFILMEDGE", "-d", s]);
        for (row, y) in [(0, 0), (1, m.height - 1)] {
            let ours: Vec<bool> = (0..m.width).map(|x| m.get(x, y)).collect();
            assert_eq!(ours, theirs[row][..m.width], "DX {s} row {row}");
            assert!(theirs[row][m.width..].iter().all(|&b| !b), "DX {s} width");
        }
    }
}
