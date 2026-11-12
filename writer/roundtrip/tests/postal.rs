use std::process::Command;
use tapirscan_write::{Format, FourStateBar, Options, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ALNUM: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const C_CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxy #";

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn check(format: Format, data: &[u8], module: f32) {
    let symbol = encode(format, data, &Options::default())
        .unwrap_or_else(|e| panic!("{format} {}: {e}", String::from_utf8_lossy(data)));
    assert_eq!(symbol.text.as_bytes(), data, "{format} text");
    let found = read(&symbol, module);
    assert_eq!(
        found.len(),
        1,
        "{format} {} at {module}: {} results",
        symbol.text,
        found.len()
    );
    assert_eq!(found[0].text, symbol.text, "{format} at {module}");
}

const MODULES: [f32; 4] = [2.0, 2.5, 3.0, 4.0];

#[test]
fn rm4scc() {
    let mut rng = Rng::new(10);
    for i in 0..120 {
        let len = rng.range(1, 30);
        let data = rng.string(ALNUM, len);
        check(Format::Rm4scc, &data, MODULES[i % 4]);
    }
}

#[test]
fn kix() {
    let mut rng = Rng::new(11);
    for i in 0..120 {
        let mut data = cat(&[
            &rng.string(b"123456789", 1),
            &rng.string(DIGITS, 3),
            &rng.string(UPPER, 2),
        ]);
        let digits = rng.range(1, 5);
        data.extend(rng.string(DIGITS, digits));
        if i % 2 == 1 {
            data.push(b'X');
            let suffix = rng.range(1, 6);
            data.extend(rng.string(ALNUM, suffix));
        }
        check(Format::Kix, &data, MODULES[i % 4]);
    }
}

fn australia_payload(rng: &mut Rng, i: usize) -> Vec<u8> {
    let dpid = rng.string(DIGITS, 8);
    match i % 6 {
        0 => cat(&[b"11", &dpid]),
        1 => cat(&[b"45", &dpid]),
        2 => cat(&[b"87", &dpid]),
        3 => cat(&[b"92", &dpid]),
        4 => {
            let numeric = rng.range(0, 1) == 0;
            let len = rng.range(0, if numeric { 8 } else { 5 });
            let info = rng.string(if numeric { DIGITS } else { C_CHARS }, len);
            cat(&[b"59", &dpid, &info])
        }
        _ => {
            let numeric = rng.range(0, 1) == 0;
            let len = rng.range(0, if numeric { 15 } else { 10 });
            let info = rng.string(if numeric { DIGITS } else { C_CHARS }, len);
            cat(&[b"62", &dpid, &info])
        }
    }
}

#[test]
fn australia_post() {
    let mut rng = Rng::new(12);
    let mut ambiguous = 0;
    for i in 0..180 {
        let data = australia_payload(&mut rng, i);
        let symbol = encode(Format::AustraliaPost, &data, &Options::default()).expect("encode");
        let found = read(&symbol, MODULES[i % 4]);
        assert_eq!(found.len(), 1, "{}", symbol.text);
        if found[0].text != symbol.text {
            // The bars do not say whether customer information is in the N or
            // the C table; the reader prefers digits when the pairs allow it.
            assert!(
                data.len() > 10
                    && !data[10..].iter().all(u8::is_ascii_digit)
                    && found[0].text.as_bytes().starts_with(&data[..10]),
                "{} read as {}",
                symbol.text,
                found[0].text
            );
            ambiguous += 1;
        }
    }
    assert!(ambiguous < 20, "{ambiguous} ambiguous C-table customers");
}

#[test]
fn japan_post() {
    let mut rng = Rng::new(13);
    for i in 0..120 {
        let mut data = rng.string(DIGITS, 7);
        // Address digits, hyphens and letters; a letter costs two characters.
        let mut cost = 7;
        while cost < 20 && rng.range(0, 9) != 0 {
            let c = rng.string(b"0123456789-ABCDEFGHIJKLMNOPQRSTUVWXYZ", 1)[0];
            let c_cost = if c.is_ascii_uppercase() { 2 } else { 1 };
            if cost + c_cost > 20 {
                break;
            }
            cost += c_cost;
            data.push(c);
        }
        check(Format::JapanPost, &data, MODULES[i % 4]);
    }
}

#[test]
fn intelligent_mail() {
    let mut rng = Rng::new(14);
    for i in 0..160 {
        let mut data = rng.string(DIGITS, 20);
        data[1] = b'0' + u8::try_from(rng.range(0, 4)).unwrap();
        let routing = [0, 5, 9, 11][i % 4];
        data.extend(rng.string(DIGITS, routing));
        check(Format::IntelligentMail, &data, MODULES[i % 4]);
    }
    // Extremes.
    let max = cat(&[b"94", &[b'9'; 18], &[b'9'; 11]]);
    check(Format::IntelligentMail, &max, 3.0);
    let zero = cat(&[&[b'0'; 20], &[b'0'; 11]]);
    check(Format::IntelligentMail, &zero, 3.0);
}

fn states(format: Format, data: &[u8]) -> String {
    let symbol = encode(format, data, &Options::default()).expect("encode");
    let SymbolKind::FourState(f) = symbol.kind else {
        panic!("not four-state")
    };
    f.bars
        .iter()
        .map(|b| match b {
            FourStateBar::Full => 'F',
            FourStateBar::Ascender => 'A',
            FourStateBar::Descender => 'D',
            FourStateBar::Tracker => 'T',
        })
        .collect()
}

/// Bar states of `zint --dump`, or `None` without zint.
fn zint(barcode: &str, data: &str) -> Option<String> {
    let out = Command::new("/opt/homebrew/bin/zint")
        .args(["-b", barcode, "-d", data, "--dump"])
        .output()
        .ok()?;
    assert!(out.status.success(), "zint {barcode} {data}");
    let text = String::from_utf8(out.stdout).unwrap();
    let rows: Vec<Vec<bool>> = text
        .lines()
        .map(|l| {
            l.chars()
                .filter_map(|c| c.to_digit(16))
                .flat_map(|v| (0..4).rev().map(move |b| v >> b & 1 == 1))
                .collect()
        })
        .collect();
    assert_eq!(rows.len(), 3);
    Some(
        (0..rows[1].len())
            .step_by(2)
            .filter(|&i| rows[1][i])
            .map(|i| match (rows[0][i], rows[2][i]) {
                (true, true) => 'F',
                (true, false) => 'A',
                (false, true) => 'D',
                _ => 'T',
            })
            .collect(),
    )
}

#[test]
fn matches_zint() {
    if !std::path::Path::new("/opt/homebrew/bin/zint").exists() {
        eprintln!("zint not found, skipping");
        return;
    }
    let mut rng = Rng::new(15);
    let mut compared = 0;
    let mut same = |format: Format, ours: &[u8], name: &str, theirs: &str| {
        let expected = zint(name, theirs).expect("zint");
        assert_eq!(
            states(format, ours),
            expected,
            "{format} {}",
            String::from_utf8_lossy(ours)
        );
        compared += 1;
    };
    for _ in 0..40 {
        let len = rng.range(1, 25);
        let data = rng.string(ALNUM, len);
        let text = String::from_utf8(data.clone()).unwrap();
        same(Format::Rm4scc, &data, "RM4SCC", &text);
        let len = rng.range(1, 18);
        let data = rng.string(ALNUM, len);
        let text = String::from_utf8(data.clone()).unwrap();
        same(Format::Kix, &data, "KIX", &text);
        // Japan Post: Zint also reads hyphens and letters.
        let mut data = rng.string(DIGITS, 7);
        while data.len() < 12 {
            data.extend(rng.string(b"0123456789-ABCDEFGHIJKLMNOPQRSTUVWXYZ", 1));
        }
        let text = String::from_utf8(data.clone()).unwrap();
        same(Format::JapanPost, &data, "JAPANPOST", &text);
        // Intelligent Mail.
        let mut data = rng.string(DIGITS, 20);
        data[1] = b'0' + u8::try_from(rng.range(0, 4)).unwrap();
        let routing = [0, 5, 9, 11][rng.range(0, 3)];
        data.extend(rng.string(DIGITS, routing));
        let mut text = String::from_utf8(data.clone()).unwrap();
        if routing > 0 {
            text.insert(20, '-');
        }
        same(Format::IntelligentMail, &data, "USPS_IMAIL", &text);
        // Australia Post: FCC 11/45/87/92 with a DPID, 59/62 with customer data
        // of the exact size Zint requires (C table for 5 or 10 characters,
        // N table for 8 or 15 digits).
        let dpid = rng.string(DIGITS, 8);
        let dpid_text = String::from_utf8(dpid.clone()).unwrap();
        for (fcc, name) in [
            ("11", "AUSPOST"),
            ("45", "AUSREPLY"),
            ("87", "AUSROUTE"),
            ("92", "AUSREDIRECT"),
        ] {
            same(
                Format::AustraliaPost,
                &cat(&[fcc.as_bytes(), &dpid]),
                name,
                &dpid_text,
            );
        }
        for (fcc, len, alphabet) in [
            ("59", 5, C_CHARS),
            ("59", 8, DIGITS),
            ("62", 10, C_CHARS),
            ("62", 15, DIGITS),
        ] {
            let mut info = rng.string(alphabet, len);
            if alphabet == C_CHARS {
                // Digits only would make Zint use the C table where we use N.
                info[0] = b'A';
            }
            let data = cat(&[fcc.as_bytes(), &dpid, &info]);
            let theirs = String::from_utf8(cat(&[&dpid, &info])).unwrap();
            same(Format::AustraliaPost, &data, "AUSPOST", &theirs);
        }
    }
    assert!(compared > 300);
}

#[test]
fn mailmark_matches_zint() {
    const L: &[u8] = b"ABDEFGHJLNPQRSTUWXYZ";
    if !std::path::Path::new("/opt/homebrew/bin/zint").exists() {
        eprintln!("zint not found, skipping");
        return;
    }
    let mut rng = Rng::new(16);
    let layouts: [&[u8]; 6] = [
        b"ANANLLNL ",
        b"AANNLLNL ",
        b"AANNNLLNL",
        b"AANANLLNL",
        b"ANNLLNL  ",
        b"ANNNLLNL ",
    ];
    for i in 0..300 {
        let long = i % 2 == 1;
        let mut data = cat(&[
            &rng.string(b"01234", 1),
            &rng.string(b"1234", 1),
            &rng.string(b"0123456789ABCDE", 1),
            &rng.string(DIGITS, if long { 6 } else { 2 }),
            &rng.string(DIGITS, 8),
        ]);
        if i % 25 == 0 {
            data.extend(b"XY11     ");
        } else {
            for &c in layouts[i % 6] {
                data.extend(match c {
                    b'A' => rng.string(UPPER, 1),
                    b'L' => rng.string(L, 1),
                    b'N' => rng.string(DIGITS, 1),
                    _ => vec![b' '],
                });
            }
        }
        let text = String::from_utf8(data.clone()).unwrap();
        let ours = states(Format::Mailmark, &data);
        let theirs = zint("MAILMARK_4S", &text).unwrap();
        assert_eq!(ours, theirs, "Mailmark {text:?}");
        assert_eq!(ours.len(), if long { 78 } else { 66 });
    }
}
