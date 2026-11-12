use std::process::Command;
use tapirscan_write::{Format, Options, StructuredAppend, SymbolKind, Variant, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ ";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz ";
const PUNCT: &[u8] = b"!\"#$%&'()*+,-./:;<=>?[]{}\r";
const MIXED: &[u8] =
    b"@\\^_`|~\x7f\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x1b\x1c\x1d\x1e\x1f";

fn payload(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < len {
        let run = rng.range(1, 12).min(len - out.len());
        let set: &[u8] = match rng.range(0, 6) {
            0 => UPPER,
            1 => LOWER,
            2 => DIGITS,
            3 => PUNCT,
            4 => MIXED,
            5 => b". , : \r\n",
            _ => &[],
        };
        if set.is_empty() {
            out.extend(rng.bytes(run));
        } else {
            out.extend(rng.string(set, run));
        }
    }
    out
}

fn got(b: &tapirscan::Barcode) -> Vec<u8> {
    b.payload_bytes
        .clone()
        .unwrap_or_else(|| b.text.bytes().collect())
}

fn check(data: &[u8], options: &Options, module: f32) -> tapirscan::Barcode {
    let symbol = encode(Format::Aztec, data, options)
        .unwrap_or_else(|e| panic!("{options:?} {data:?}: {e}"));
    let found = read(&symbol, module);
    assert!(
        !found.is_empty(),
        "nothing read for {options:?} len {} at {module}px (size {})",
        data.len(),
        modules(&symbol)
    );
    let b = found[0].clone();
    assert_eq!(got(&b), data, "{options:?}");
    b
}

fn modules(symbol: &tapirscan_write::Symbol) -> usize {
    let SymbolKind::Matrix(m) = &symbol.kind else {
        panic!("matrix expected")
    };
    m.width
}

fn size_of(data: &[u8], options: &Options) -> usize {
    modules(&encode(Format::Aztec, data, options).unwrap())
}

/// Largest payload of random mixed data that still fits `layers` layers.
fn fill(rng: &mut Rng, options: &Options, hi: usize) -> Vec<u8> {
    let mut best = payload(rng, 1);
    let (mut lo, mut hi) = (1usize, hi);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let d = payload(rng, mid);
        if encode(Format::Aztec, &d, options).is_ok() {
            best = d;
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    best
}

#[test]
fn every_layer_count_near_capacity() {
    let mut rng = Rng::new(11);
    for compact in [true, false] {
        for layers in 1..=if compact { 4u8 } else { 32 } {
            let o = Options {
                compact: Some(compact),
                layers: Some(layers),
                ..Options::default()
            };
            let cap = [20, 40, 80, 200, 400, 900, 2400, 4000][(layers as usize / 4).min(7)] * 2;
            let d = fill(&mut rng, &o, cap);
            let module = [2.0, 2.5, 3.0][layers as usize % 3];
            check(&d, &o, module);
            // A short payload in the same symbol size.
            check(&payload(&mut rng, 3), &o, module);
        }
    }
}

#[test]
fn automatic_sizes_and_ecc() {
    let mut rng = Rng::new(12);
    for i in 0..60 {
        let len = [1, 2, 5, 12, 30, 70, 150][i % 7];
        let d = payload(&mut rng, len);
        let o = Options {
            ecc: Some([0, 10, 23, 36, 50, 70][i % 6]),
            ..Options::default()
        };
        check(&d, &o, [2.0, 2.5, 3.0][i % 3]);
    }
    // Compact or full forced without a size.
    for compact in [true, false] {
        let o = Options {
            compact: Some(compact),
            ..Options::default()
        };
        check(b"HELLO WORLD 12345", &o, 3.0);
    }
    // Higher ecc is a larger or equal symbol.
    let d = payload(&mut rng, 40);
    let low = size_of(
        &d,
        &Options {
            ecc: Some(10),
            ..Options::default()
        },
    );
    let high = size_of(
        &d,
        &Options {
            ecc: Some(60),
            ..Options::default()
        },
    );
    assert!(high >= low);
}

#[test]
fn character_classes() {
    let all: Vec<u8> = (0..=255).collect();
    check(&all, &Options::default(), 2.5);
    for set in [UPPER, LOWER, DIGITS, PUNCT, MIXED, b". , : \r\n"] {
        let mut rng = Rng::new(13);
        for len in [1, 7, 60] {
            let d = rng.string(set, len);
            check(&d, &Options::default(), 3.0);
        }
    }
    check(b"Hello, World. 12: AB\r\nxyz", &Options::default(), 2.0);
    check(&[0], &Options::default(), 3.0);
    check(&vec![b'9'; 300], &Options::default(), 2.0);
    check(&[0xff; 70], &Options::default(), 2.0);
    check(&[0x00; 40], &Options::default(), 2.0);
}

#[test]
fn random_payloads() {
    let mut rng = Rng::new(14);
    for i in 0..70 {
        let len = rng.range(1, if i % 10 == 0 { 600 } else { 80 });
        let d = payload(&mut rng, len);
        check(&d, &Options::default(), [2.0, 2.5, 3.0, 4.0][i % 4]);
    }
}

#[test]
fn eci_and_gs1() {
    for eci in [3, 4, 20, 26, 27, 899, 12345, 999_999] {
        let o = Options {
            eci: Some(eci),
            ..Options::default()
        };
        // Reader decodes the text with the announced character set only for
        // known ECIs: compare bytes where the reader keeps them.
        let symbol = encode(Format::Aztec, b"AB 12 cd", &o).unwrap();
        let found = read(&symbol, 3.0);
        // The reader has no character set for the last two (it returns nothing).
        if eci < 1000 {
            assert_eq!(found[0].text, "AB 12 cd", "eci {eci}");
        }
    }
    let o = Options {
        gs1: true,
        ..Options::default()
    };
    let b = check(
        b"\x1d",
        &Options {
            gs1: false,
            ..Options::default()
        },
        3.0,
    );
    drop(b);
    let symbol = encode(
        Format::Aztec,
        b"(01)09501101530003(10)AB12(17)250101(21)XYZ(10)Q",
        &o,
    )
    .unwrap();
    let found = read(&symbol, 2.5);
    assert_eq!(found[0].gs1, Some(true));
    assert_eq!(
        found[0].payload_bytes.clone().unwrap(),
        b"010950110153000310AB12\x1d1725010121XYZ\x1d10Q"
    );
}

#[test]
fn structured_append() {
    for (i, (index, count, id)) in [(1, 2, 0), (2, 2, 0), (3, 5, 17), (26, 26, 65535), (1, 9, 1)]
        .into_iter()
        .enumerate()
    {
        let o = Options {
            structured_append: Some(StructuredAppend { index, count, id }),
            ..Options::default()
        };
        let d = format!("part {i} 123456");
        let symbol = encode(Format::Aztec, d.as_bytes(), &o).unwrap();
        let found = read(&symbol, 3.0);
        let sa = found[0]
            .structured_append
            .clone()
            .expect("structured append");
        assert_eq!(
            (sa.index, sa.count),
            (usize::from(index), usize::from(count))
        );
        assert_eq!(sa.id, (id != 0).then(|| id.to_string()));
        assert_eq!(found[0].text, d);
    }
}

#[test]
fn reader_init() {
    let mut rng = Rng::new(15);
    for (compact, layers) in [
        (true, 1u8),
        (false, 1),
        (false, 5),
        (false, 15),
        (false, 22),
    ] {
        let o = Options {
            reader_init: true,
            compact: Some(compact),
            layers: Some(layers),
            ..Options::default()
        };
        let d = if layers == 1 {
            payload(&mut rng, 6)
        } else {
            payload(&mut rng, 10 * usize::from(layers))
        };
        let b = check(&d, &o, 3.0);
        assert_eq!(b.reader_initialization, Some(true), "{o:?}");
    }
    let b = check(b"plain", &Options::default(), 3.0);
    assert_ne!(b.reader_initialization, Some(true));
    // Automatic size skips layers that cannot flag.
    let o = Options {
        reader_init: true,
        ..Options::default()
    };
    let b = check(&payload(&mut rng, 60), &o, 3.0);
    assert_eq!(b.reader_initialization, Some(true));
}

#[test]
fn option_errors() {
    let bad = |o: Options| encode(Format::Aztec, b"x", &o).is_err();
    assert!(bad(Options {
        layers: Some(33),
        ..Options::default()
    }));
    assert!(bad(Options {
        layers: Some(5),
        compact: Some(true),
        ..Options::default()
    }));
    assert!(bad(Options {
        layers: Some(0),
        ..Options::default()
    }));
    assert!(bad(Options {
        structured_append: Some(StructuredAppend {
            index: 3,
            count: 2,
            id: 0,
        }),
        ..Options::default()
    }));
    assert!(encode(Format::Aztec, &vec![b'a'; 5000], &Options::default()).is_err());
    assert!(encode(Format::Aztec, b"", &Options::default()).is_err());
}

#[test]
fn runes() {
    for v in 0..=255u32 {
        let o = Options {
            variant: Some(Variant::Rune),
            ..Options::default()
        };
        let d = v.to_string();
        let symbol = encode(Format::Aztec, d.as_bytes(), &o).unwrap();
        assert_eq!(modules(&symbol), 11);
        let found = read(&symbol, [3.0, 2.0, 2.5][v as usize % 3]);
        assert!(!found.is_empty(), "rune {v}");
        assert_eq!(found[0].text, format!("{v:03}"), "rune {v}");
    }
    let o = Options {
        variant: Some(Variant::Rune),
        ..Options::default()
    };
    assert!(encode(Format::Aztec, b"256", &o).is_err());
    assert!(encode(Format::Aztec, b"a", &o).is_err());
}

// ---- Zint cross-check ----

fn zint(args: &[&str], data: &str) -> Option<Vec<String>> {
    let out = Command::new("/opt/homebrew/bin/zint")
        .args(["--dump", "-d", data])
        .args(args)
        .output()
        .ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().replace(' ', ""))
            .collect()
    })
}

fn rows(symbol: &tapirscan_write::Symbol) -> Vec<String> {
    let SymbolKind::Matrix(m) = &symbol.kind else {
        panic!("matrix expected")
    };
    // Zint dumps each row as hex, four modules per digit, left-justified.
    (0..m.height)
        .map(|y| {
            (0..m.width.div_ceil(4))
                .map(|i| {
                    let nibble = (0..4).fold(0u32, |v, k| {
                        let x = i * 4 + k;
                        (v << 1) | u32::from(x < m.width && m.get(x, y))
                    });
                    char::from_digit(nibble, 16).unwrap().to_ascii_uppercase()
                })
                .collect()
        })
        .collect()
}

#[test]
fn zint_runes() {
    if zint(&[], "1").is_none() {
        eprintln!("zint missing; skipped");
        return;
    }
    for v in 0..=255u32 {
        let d = v.to_string();
        let z = zint(&["-b", "AZRUNE"], &d).expect("zint");
        let o = Options {
            variant: Some(Variant::Rune),
            ..Options::default()
        };
        let symbol = encode(Format::Aztec, d.as_bytes(), &o).unwrap();
        assert_eq!(rows(&symbol), z, "rune {v}");
    }
}

/// Zint secure levels 1-4 are 10, 23, 36 and 50 percent.
const SECURE: [u8; 4] = [10, 23, 36, 50];

#[test]
fn zint_matrices() {
    if zint(&[], "1").is_none() {
        eprintln!("zint missing; skipped");
        return;
    }
    // Payloads whose high-level encoding is unique (one character class, no
    // shifts to weigh): pure upper case, pure digits, pure lower case. The
    // size is chosen automatically by both; Zint keeps one or two more check
    // words than the minimum in compact 3 and 4 layers, so symbols whose size
    // differs there are skipped (the forced-size test below covers them).
    let mut rng = Rng::new(21);
    let (mut compared, mut skipped) = (0, 0);
    for len in [3usize, 8, 14, 20, 33, 50, 90, 140, 250, 400] {
        for (set, name) in [(UPPER, "upper"), (DIGITS, "digits"), (LOWER, "lower")] {
            let mut d = rng.string(set, len);
            if name != "digits" {
                d.retain(|&c| c != b' ');
                d.push(b'q' - if name == "upper" { 32 } else { 0 });
            }
            let text = String::from_utf8(d.clone()).unwrap();
            for (si, ecc) in SECURE.iter().enumerate() {
                let secure = format!("--secure={}", si + 1);
                let Some(z) = zint(&["-b", "AZTEC", &secure], &text) else {
                    continue;
                };
                let o = Options {
                    ecc: Some(*ecc),
                    ..Options::default()
                };
                let symbol = encode(Format::Aztec, &d, &o).unwrap();
                if modules(&symbol) != z.len() {
                    skipped += 1;
                    assert!(
                        modules(&symbol) < z.len() && z.len() <= 27 + 4,
                        "{name} len {len} secure {}: mine {} zint {}",
                        si + 1,
                        modules(&symbol),
                        z.len()
                    );
                    continue;
                }
                assert_eq!(rows(&symbol), z, "{name} len {len} secure {}", si + 1);
                compared += 1;
            }
        }
    }
    println!("compared {compared}, skipped {skipped}");
    assert!(compared > 80, "compared {compared}");
}

/// Same forced size and ecc level as Zint's `--vers`: only the data bits can
/// differ, and not for single-class payloads.
#[test]
fn zint_forced_sizes() {
    if zint(&[], "1").is_none() {
        return;
    }
    let mut rng = Rng::new(22);
    let mut compared = 0;
    for version in 1..=36u8 {
        let (compact, layers) = if version <= 4 {
            (true, version)
        } else {
            (false, version - 4)
        };
        let o = Options {
            compact: Some(compact),
            layers: Some(layers),
            ..Options::default()
        };
        for set in [DIGITS, UPPER, LOWER] {
            let cap = usize::from(layers) * if set == DIGITS { 6 } else { 4 };
            for len in [1, cap / 2 + 1, cap] {
                let mut d = rng.string(set, len.max(1));
                if set != DIGITS {
                    d.retain(|&c| c != b' ');
                    d.push(b'A' + u8::from(set == LOWER) * 32);
                }
                let text = String::from_utf8(d.clone()).unwrap();
                let Some(z) = zint(&["-b", "AZTEC", &format!("--vers={version}")], &text) else {
                    continue;
                };
                let Ok(symbol) = encode(Format::Aztec, &d, &o) else {
                    continue;
                };
                assert_eq!(rows(&symbol), z, "version {version} {text}");
                compared += 1;
            }
        }
    }
    println!("compared {compared}");
    assert!(compared > 150);
}

#[test]
fn zint_structure_for_every_size() {
    if zint(&[], "1").is_none() {
        return;
    }
    // Same size forced: the finder, orientation marks, reference grid and
    // mode message are identical; the data area matches when the encoding is.
    for version in 1..=36u8 {
        let (compact, layers) = if version <= 4 {
            (true, version)
        } else {
            (false, version - 4)
        };
        let d = "A".repeat(usize::from(layers) * 2 + 1);
        let z = zint(
            &["-b", "AZTEC", &format!("--vers={version}"), "--secure=1"],
            &d,
        )
        .expect("zint");
        let o = Options {
            compact: Some(compact),
            layers: Some(layers),
            ecc: Some(10),
            ..Options::default()
        };
        let symbol = encode(Format::Aztec, d.as_bytes(), &o).unwrap();
        assert_eq!(rows(&symbol), z, "version {version}");
    }
}
