//! Compare module matrices with Zint (`zint --dump`); skipped when `zint` is absent.

use std::path::PathBuf;
use std::process::Command;
use tapirscan_write::{Format, Options, SymbolKind, encode};
use tapirscan_write_roundtrip::zint_path;

fn zint_available() -> bool {
    zint_path().is_some()
}

/// Zint's module rows (one per stacked row) for `data`.
fn zint_rows(
    symbology: &str,
    data: &[u8],
    args: &[String],
    width: usize,
) -> Option<Vec<Vec<bool>>> {
    let file: PathBuf = tapirscan_write_roundtrip::temp_file("pdf417");
    std::fs::write(&file, data).ok()?;
    let out = Command::new(zint_path()?)
        .args(["-b", symbology, "--binary", "--dump", "-i"])
        .arg(&file)
        .args(args)
        .output()
        .ok()?;
    let _ = std::fs::remove_file(&file);
    if !out.status.success() {
        return None;
    }
    let rows = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| {
            let mut bits = Vec::new();
            for pair in line.split_whitespace() {
                let byte = u8::from_str_radix(pair, 16).unwrap();
                bits.extend((0..8).rev().map(|i| (byte >> i) & 1 == 1));
            }
            bits.truncate(width);
            bits
        })
        .collect();
    Some(rows)
}

/// Our rows, one per stacked row.
fn our_rows(format: Format, data: &[u8], options: &Options, row_height: usize) -> Vec<Vec<bool>> {
    let symbol = encode(format, data, options).unwrap();
    let SymbolKind::Matrix(m) = &symbol.kind else {
        panic!()
    };
    (0..m.height / row_height)
        .map(|r| (0..m.width).map(|x| m.get(x, r * row_height)).collect())
        .collect()
}

fn width_of(format: Format, data: &[u8], options: &Options) -> usize {
    let SymbolKind::Matrix(m) = encode(format, data, options).unwrap().kind else {
        panic!()
    };
    m.width
}

fn first_difference(ours: &[Vec<bool>], theirs: &[Vec<bool>]) -> String {
    ours.iter()
        .zip(theirs)
        .enumerate()
        .find(|(_, (a, b))| a != b)
        .map_or_else(String::new, |(r, (a, b))| {
            let x = a.iter().zip(b).position(|(p, q)| p != q).unwrap_or(0);
            format!("  first difference: row {r}, module {x}")
        })
}

struct Case {
    name: &'static str,
    data: Vec<u8>,
    columns: u8,
    ecc: Option<u8>,
    /// Compaction is unambiguous: the matrices must be identical.
    exact: bool,
}

fn cases() -> Vec<Case> {
    let case = |name, data: &[u8], columns, ecc, exact| Case {
        name,
        data: data.to_vec(),
        columns,
        ecc,
        exact,
    };
    vec![
        case(
            "numeric30",
            b"012345678901234567890123456789",
            3,
            Some(2),
            true,
        ),
        case(
            "numeric100",
            &b"31415926535897932384626433832795028841971693993751".repeat(2),
            5,
            Some(4),
            true,
        ),
        case("numeric45", &b"123456789".repeat(5), 4, Some(0), true),
        case(
            "bytes",
            &(0x80..0x98).collect::<Vec<u8>>(),
            4,
            Some(3),
            true,
        ),
        case(
            "bytes6",
            &[0x90, 0x91, 0x92, 0x93, 0x94, 0x95],
            2,
            Some(1),
            true,
        ),
        case("bytes7", &[0xff; 7], 2, Some(2), true),
        case("upper", b"HELLO WORLD PDF", 3, Some(2), true),
        case(
            "upper_only_text",
            b"THE QUICK BROWN FOX JUMPS",
            6,
            Some(5),
            true,
        ),
        case("lower", b"hello world pdf417 writer", 4, Some(2), false),
        case(
            "mixed text",
            b"Hello, World! 1234 (test) #7",
            5,
            Some(3),
            false,
        ),
        case(
            "text+digits",
            b"ORDER 12345678901234567890 SHIPPED",
            5,
            Some(3),
            false,
        ),
        case("text+binary", b"abc\x80\x81\x82\x83def", 3, Some(2), false),
    ]
}

#[test]
fn pdf417_against_zint() {
    if !zint_available() {
        eprintln!("zint not found, skipping");
        return;
    }
    let (mut identical, mut structural) = (0, 0);
    for case in cases() {
        let options = Options {
            columns: Some(case.columns),
            ecc: case.ecc,
            ..Options::default()
        };
        let width = width_of(Format::Pdf417, &case.data, &options);
        let args = vec![
            format!("--cols={}", case.columns),
            format!("--secure={}", case.ecc.unwrap()),
        ];
        let theirs = zint_rows("PDF417", &case.data, &args, width).expect("zint");
        let mut ours = our_rows(Format::Pdf417, &case.data, &options, 3);
        // Zint's dump leaves the final module of the 18-module stop pattern
        // clear; the specification (and the reader) have it dark, so the last
        // module is left out of the comparison.
        let mut theirs = theirs;
        for row in ours.iter_mut().chain(theirs.iter_mut()) {
            row.pop();
        }
        if ours == theirs {
            identical += 1;
            continue;
        }
        println!(
            "{}: differs ({} vs {} rows)",
            case.name,
            ours.len(),
            theirs.len()
        );
        println!("{}", first_difference(&ours, &theirs));
        assert!(
            !case.exact,
            "{}: expected identical rows\nours:\n{ours:?}\nzint:\n{theirs:?}",
            case.name
        );
        // Row count and width may differ with the compaction choice; when the
        // size agrees the fixed parts must match: start, stop, row indicators.
        if ours.len() == theirs.len() {
            for (r, (a, b)) in ours.iter().zip(&theirs).enumerate() {
                assert_eq!(a[..17], b[..17], "{} start row {r}", case.name);
                assert_eq!(
                    a[a.len() - 17..],
                    b[b.len() - 17..],
                    "{} stop row {r}",
                    case.name
                );
                assert_eq!(a[17..34], b[17..34], "{} left indicator row {r}", case.name);
                assert_eq!(
                    a[a.len() - 34..a.len() - 17],
                    b[b.len() - 34..b.len() - 17],
                    "{} right indicator row {r}",
                    case.name
                );
            }
            structural += 1;
        }
    }
    println!("identical {identical}, same-size with equal indicators {structural}");
}

#[test]
fn micro_against_zint() {
    if !zint_available() {
        eprintln!("zint not found, skipping");
        return;
    }
    let numeric = b"3141592653589793238462643383279502884197".to_vec();
    let datas: Vec<(&str, Vec<u8>, bool)> = vec![
        // Zint always writes an explicit latch first; we start in the implicit
        // byte mode and for text use the first codeword as a raw byte, so the
        // codewords differ (both are valid) and only the sizes are compared.
        ("bytes5", vec![0x90; 5], false),
        ("bytes", (0x80..0x9a).collect(), false),
        ("numeric", numeric, true),
        ("upper", b"HELLO WORLD".to_vec(), false),
        ("mixed", b"Hello, World! 123".to_vec(), false),
        ("lower", b"hello world".to_vec(), false),
    ];
    let (mut identical, mut total) = (0, 0);
    for (name, data, exact) in datas {
        for columns in 1..=4u8 {
            let options = Options {
                columns: Some(columns),
                ..Options::default()
            };
            if encode(Format::MicroPdf417, &data, &options).is_err() {
                continue;
            }
            let width = width_of(Format::MicroPdf417, &data, &options);
            let args = vec![format!("--cols={columns}")];
            let Some(theirs) = zint_rows("MICROPDF417", &data, &args, width) else {
                continue;
            };
            total += 1;
            let mut ours = our_rows(Format::MicroPdf417, &data, &options, 2);
            let mut theirs = theirs;
            // Zint's dump drops the last modules of the right row indicator
            // (its SVG output has them, matching ours), so the last three
            // modules of every row are left out of the comparison.
            for row in ours.iter_mut().chain(theirs.iter_mut()) {
                row.truncate(row.len() - 3);
            }
            if ours == theirs {
                identical += 1;
            } else {
                println!(
                    "{name} cols {columns}: differs ({} vs {} rows)",
                    ours.len(),
                    theirs.len()
                );
                println!("{}", first_difference(&ours, &theirs));
                assert!(!exact, "{name} cols {columns}: expected identical rows");
                assert_eq!(ours.len(), theirs.len(), "{name} cols {columns}: size");
            }
        }
    }
    println!("micro identical {identical} of {total}");
}
