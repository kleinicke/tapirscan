//! The reader and the writer compile the same symbology tables
//! (`bindings/rust/src/multiformat/*_tables.rs`), so a round trip cannot find a wrong entry
//! in them. Zint is the independent check: these cases reach the entries that
//! the per-format comparisons leave out. (QR, rMQR, the four-state codes and
//! `DataBar` Omnidirectional are covered by their own comparisons.)

use std::collections::BTreeSet;
use std::process::Command;
use tapirscan_write::{Error, Format, Options, Symbol, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, temp_file, zint_for, zint_output, zint_path};

/// Module rows of `zint --dump` for the raw bytes `data`.
fn zint(args: &[&str], data: &[u8]) -> Vec<Vec<bool>> {
    let file = temp_file("shared");
    std::fs::write(&file, data).unwrap();
    let mut command = Command::new(zint_path().expect("zint"));
    command
        .args(["--notext", "--noquietzones", "--dump", "--binary"])
        .args(args)
        .arg("-i")
        .arg(&file);
    let out = zint_output(&mut command);
    let _ = std::fs::remove_file(&file);
    String::from_utf8(out)
        .expect("zint dump")
        .lines()
        .map(|l| {
            l.split_whitespace()
                .flat_map(|h| {
                    let v = u32::from_str_radix(h, 16).unwrap();
                    (0..h.len() * 4).rev().map(move |i| v >> i & 1 == 1)
                })
                .collect()
        })
        .collect()
}

fn trim(row: &[bool]) -> Vec<bool> {
    let first = row.iter().position(|&dark| dark).unwrap_or(0);
    let last = row.iter().rposition(|&dark| dark).unwrap_or(0);
    row[first..=last].to_vec()
}

fn symbol(format: Format, data: &[u8], options: &Options) -> Symbol {
    encode(format, data, options)
        .unwrap_or_else(|e| panic!("{format} {:?}: {e}", String::from_utf8_lossy(data)))
}

/// Our modules of a linear symbol, which must equal Zint's.
fn linear(format: Format, data: &[u8], options: &Options, args: &[&str]) -> Vec<bool> {
    let SymbolKind::Linear(l) = symbol(format, data, options).kind else {
        panic!("not linear")
    };
    let ours = trim(&l.modules());
    let theirs = trim(&zint(args, data)[0]);
    // Zint draws the Code 39 and Codabar wide elements twice as wide as narrow
    // ones; the writer uses 3:1.
    assert!(
        ours == theirs || ours == widen(&theirs),
        "{format} {:?}\n ours {ours:?}\n zint {theirs:?}",
        String::from_utf8_lossy(data)
    );
    ours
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

#[test]
fn every_character_of_the_linear_tables() {
    if zint_for("every_character_of_the_linear_tables").is_none() {
        return;
    }
    let none = Options::default();
    let alphabet = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
    for chunk in alphabet.chunks(11) {
        linear(Format::Code39, chunk, &none, &["-b", "CODE39"]);
        linear(Format::Code93, chunk, &none, &["-b", "CODE93"]);
    }
    // The four Code 93 shift characters.
    linear(Format::Code93, b"a\x01\x1b!z", &none, &["-b", "CODE93"]);
    linear(Format::Codabar, b"A0123456789B", &none, &["-b", "CODABAR"]);
    linear(Format::Codabar, b"C-$:/.+D", &none, &["-b", "CODABAR"]);
}

#[test]
fn code128_patterns() {
    if zint_for("code128_patterns").is_none() {
        return;
    }
    let mut inputs: Vec<Vec<u8>> = (32..128_u8)
        .filter(|c| !c.is_ascii_digit())
        .collect::<Vec<_>>()
        .chunks(16)
        .map(<[u8]>::to_vec)
        .collect();
    inputs.push(
        (0..100)
            .flat_map(|n| format!("{n:02}").into_bytes())
            .collect(),
    );
    inputs.extend([
        b"\x01\x02ABC".to_vec(),
        b"abc\x01def".to_vec(),
        b"abc\x01\x02\x03def".to_vec(),
        b"\x01\x02abcdef".to_vec(),
        b"ab123456cd".to_vec(),
        b"\x01123456\x02".to_vec(),
        b"123456abc".to_vec(),
        b"123456\x01\x02".to_vec(),
    ]);
    let mut seen = BTreeSet::new();
    for data in &inputs {
        let modules = linear(
            Format::Code128,
            data,
            &Options::default(),
            &["-b", "CODE128"],
        );
        // Every symbol character is eleven modules; the stop has two more.
        seen.extend(modules.as_chunks::<11>().0.iter().map(|c| c.to_vec()));
    }
    // Values 0-105 and the stop, except FNC1, FNC2 and FNC3 (the GS1 and
    // reader initialisation comparisons use FNC1 and FNC3).
    assert!(seen.len() >= 104, "{} patterns", seen.len());
}

#[test]
fn databar_limited_check_characters() {
    if zint_for("databar_limited_check_characters").is_none() {
        return;
    }
    let mut rng = Rng::new(0x5A_4801);
    let mut checks = BTreeSet::new();
    for _ in 0..900 {
        let mut data = rng.string(DIGITS, 13);
        data[0] = b'0' + u8::try_from(rng.range(0, 1)).unwrap();
        let modules = linear(
            Format::DataBarLimited,
            &data,
            &Options::default(),
            &["-b", "DBAR_LTD"],
        );
        // Guard (a light and a dark module; the light one is trimmed), left data
        // character (26), check character (18).
        checks.insert(modules[27..45].to_vec());
    }
    assert_eq!(checks.len(), 89);
}

#[test]
fn databar_expanded_finder_sequences() {
    if zint_for("databar_expanded_finder_sequences").is_none() {
        return;
    }
    let mut widths = BTreeSet::new();
    for length in 1..=80 {
        let text: String = ('A'..='Z').cycle().take(length).collect();
        let ours = format!("(91){text}");
        let encoded = match encode(
            Format::DataBarExpanded,
            ours.as_bytes(),
            &Options::default(),
        ) {
            Ok(symbol) => symbol,
            Err(Error::DataTooLong) => break,
            Err(e) => panic!("{ours}: {e}"),
        };
        let theirs = format!("[91]{text}");
        let SymbolKind::Linear(l) = encoded.kind else {
            panic!("not linear")
        };
        let modules = trim(&l.modules());
        let expected = trim(&zint(&["-b", "DBAR_EXP"], theirs.as_bytes())[0]);
        assert_eq!(modules, expected, "{ours}");
        widths.insert(modules.len());
    }
    // Every symbol length from the shortest up to the longest, 22 characters.
    println!("{} lengths", widths.len());
    assert!(widths.len() >= 17, "{} lengths", widths.len());
}

#[test]
fn han_xin_every_version_and_level() {
    if zint_for("han_xin_every_version_and_level").is_none() {
        return;
    }
    for version in 1..=84_u8 {
        for level in 1..=4_u8 {
            let mask = (version + level) % 4;
            let mut options = Options::default();
            options.version = Some(version);
            options.ecc = Some(level);
            options.mask = Some(mask);
            let SymbolKind::Matrix(m) = symbol(Format::HanXin, b"A1", &options).kind else {
                panic!("not a matrix")
            };
            let theirs = zint(
                &[
                    "-b",
                    "HANXIN",
                    &format!("--vers={version}"),
                    &format!("--secure={level}"),
                    &format!("--mask={mask}"),
                ],
                b"A1",
            );
            assert_eq!(theirs.len(), m.height, "version {version}");
            for (y, row) in theirs.iter().enumerate() {
                for (x, &dark) in row.iter().take(m.width).enumerate() {
                    assert_eq!(
                        m.get(x, y),
                        dark,
                        "version {version} level {level} module ({x},{y})"
                    );
                }
            }
        }
    }
}

#[test]
fn maxicode_code_sets() {
    if zint_for("maxicode_code_sets").is_none() {
        return;
    }
    // One run per code set, so that both sides latch the same way. The control
    // characters (set E) are followed by set A text, because Zint pads in set E
    // where we latch back first; both are valid.
    let runs: [Vec<u8>; 7] = [
        (b'A'..=b'Z').collect(),
        (b'a'..=b'z').collect(),
        (0xC0..=0xDF).collect(),
        (0xE0..=0xFF).collect(),
        (0x00..=0x0C).chain(*b"ABCDEFGH").collect(),
        (0x0E..=0x1A).chain(*b"ABCDEFGH").collect(),
        b"\"#$%&'()*+,-./0123456789:".to_vec(),
    ];
    for data in &runs {
        let mut options = Options::default();
        options.mode = Some(4);
        let SymbolKind::Hexagonal(m) = symbol(Format::MaxiCode, data, &options).kind else {
            panic!("not hexagonal")
        };
        let file = temp_file("shared-maxicode");
        std::fs::write(&file, data).unwrap();
        let mut command = Command::new(zint_path().expect("zint"));
        command
            .args(["-b", "MAXICODE", "--mode=4", "--dump", "--binary", "-i"])
            .arg(&file);
        let out = zint_output(&mut command);
        let _ = std::fs::remove_file(&file);
        // 33 rows of 30 modules in 4 bytes.
        let theirs: Vec<Vec<u8>> = String::from_utf8(out)
            .expect("zint dump")
            .lines()
            .map(|l| {
                l.split_whitespace()
                    .map(|h| u8::from_str_radix(h, 16).unwrap())
                    .collect()
            })
            .collect();
        assert_eq!(theirs.len(), 33);
        for (y, row) in theirs.iter().enumerate() {
            for x in 0..30 {
                let dark = row[x / 8] & (0x80 >> (x % 8)) != 0;
                assert_eq!(m.get(x, y), dark, "{data:02x?} module ({x},{y})");
            }
        }
    }
}
