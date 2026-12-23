//! ECI character-set conversion only; `encoding_rs` supplies text codecs, not
//! barcode decoding, localization, bit parsing or error correction.
use crate::multiformat::encoding_tables;
pub fn decode(bytes: &[u8], eci: Option<usize>) -> Option<String> {
    let encoding = match eci {
        Some(0 | 2) => {
            return bytes
                .iter()
                .map(|&b| {
                    char::from_u32(if b < 128 {
                        u32::from(b)
                    } else {
                        u32::from(encoding_tables::CP437[b as usize - 128])
                    })
                })
                .collect();
        }
        Some(1 | 3 | 899) => return Some(bytes.iter().map(|&b| b as char).collect()),
        Some(4) => encoding_rs::ISO_8859_2,
        Some(5) => encoding_rs::ISO_8859_3,
        Some(6) => encoding_rs::ISO_8859_4,
        Some(7) => encoding_rs::ISO_8859_5,
        Some(8) => encoding_rs::ISO_8859_6,
        Some(9) => encoding_rs::ISO_8859_7,
        Some(10) => encoding_rs::ISO_8859_8,
        Some(11) => encoding_rs::WINDOWS_1254,
        Some(12) => encoding_rs::ISO_8859_10,
        Some(13) => encoding_rs::WINDOWS_874,
        Some(15) => encoding_rs::ISO_8859_13,
        Some(16) => encoding_rs::ISO_8859_14,
        Some(17) => encoding_rs::ISO_8859_15,
        Some(18) => encoding_rs::ISO_8859_16,
        Some(20) => encoding_rs::SHIFT_JIS,
        Some(21) => encoding_rs::WINDOWS_1250,
        Some(22) => encoding_rs::WINDOWS_1251,
        Some(23) => encoding_rs::WINDOWS_1252,
        Some(24) => encoding_rs::WINDOWS_1256,
        Some(25) => encoding_rs::UTF_16BE,
        Some(26) => return String::from_utf8(bytes.to_vec()).ok(),
        Some(27 | 170) => {
            return bytes
                .iter()
                .all(u8::is_ascii)
                .then(|| bytes.iter().map(|&b| b as char).collect());
        }
        Some(28) => encoding_rs::BIG5,
        Some(29 | 31) => encoding_rs::GBK,
        Some(30) => encoding_rs::EUC_KR,
        Some(32) => encoding_rs::GB18030,
        Some(33) => encoding_rs::UTF_16LE,
        Some(34 | 35) => {
            if !bytes.len().is_multiple_of(4) {
                return None;
            }
            return bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&b| {
                    char::from_u32(if eci == Some(34) {
                        u32::from_be_bytes(b)
                    } else {
                        u32::from_le_bytes(b)
                    })
                })
                .collect();
        }
        None => {
            if let Ok(text) = std::str::from_utf8(bytes) {
                return Some(text.into());
            }
            let (text, errors) = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes);
            if !errors && looks_japanese(bytes) {
                return Some(text.into_owned());
            }
            return Some(unmarked(bytes));
        }
        _ => return None,
    };
    // ISO 8859-9/11 use their Windows superset codec above, but retain the
    // ISO C1 controls instead of Windows punctuation in 0x80..0x9f.
    if matches!(eci, Some(11 | 13)) {
        let mut text = String::new();
        for &b in bytes {
            if (0x80..=0x9f).contains(&b) {
                text.push(b as char);
            } else {
                let one = [b];
                let (part, _, errors) = encoding.decode(&one);
                if errors {
                    return None;
                }
                text.push_str(&part);
            }
        }
        return Some(text);
    }
    let (text, _, errors) = encoding.decode(bytes);
    (!errors).then(|| text.into_owned())
}

/// Text of a segment without an ECI, in the formats whose default is ISO 8859-1.
pub fn decode_segment(bytes: &[u8], eci: Option<usize>) -> Option<String> {
    match eci {
        Some(_) => decode(bytes, eci),
        None => Some(unmarked(bytes)),
    }
}

/// UTF-8, which many encoders write without an ECI, else Western European.
/// Text is read as Windows-1252, which differs from ISO 8859-1 only in
/// replacing control codes by punctuation such as `€` and `’`. Binary data
/// keeps one character per byte value.
fn unmarked(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.into();
    }
    if bytes
        .iter()
        .any(|&b| b < 32 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x1d | 0x1e | 0x04))
    {
        return bytes.iter().map(|&b| char::from(b)).collect();
    }
    encoding_rs::WINDOWS_1252
        .decode_without_bom_handling(bytes)
        .0
        .into_owned()
}

/// Whether valid Shift JIS is more likely than Windows-1252, in which `Straße`,
/// `été` and `It’s` are valid Shift JIS too. Japanese text has two two-byte
/// characters in a row, one of them led by 0x81..=0x9F, or three half-width
/// kana in a row.
fn looks_japanese(bytes: &[u8]) -> bool {
    let (mut kana, mut pairs, mut low_lead) = (0, 0, false);
    let mut rest = bytes.iter();
    while let Some(&b) = rest.next() {
        if matches!(b, 0x81..=0x9f | 0xe0..=0xfc) {
            rest.next();
            kana = 0;
            pairs += 1;
            low_lead |= b <= 0x9f;
            if pairs >= 2 && low_lead {
                return true;
            }
        } else {
            (pairs, low_lead) = (0, false);
            kana = if matches!(b, 0xa1..=0xdf) {
                kana + 1
            } else {
                0
            };
            if kana == 3 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn unmarked_bytes_are_utf8_shift_jis_or_latin1() {
        let text = |bytes: &[u8]| super::decode(bytes, None).unwrap();
        assert_eq!(text("Straße".as_bytes()), "Straße");
        // ISO 8859-1 which is also valid Shift JIS.
        assert_eq!(text(b"Stra\xdfe"), "Straße");
        assert_eq!(text(b"\xe9t\xe9"), "été");
        assert_eq!(text(b"20 \xb0C"), "20 °C");
        assert_eq!(text(b"Z\xfcrich"), "Zürich");
        assert_eq!(text(b"It\x92s 5\x80"), "It’s 5€");
        assert_eq!(text(b"l\x92\xe9t\xe9"), "l’été");
        assert_eq!(text(b"\x00\x80\xff"), "\0\u{80}ÿ");
        // Shift JIS: kanji, hiragana and half-width katakana.
        assert_eq!(text(b"\x93\xfa\x96{"), "日本");
        assert_eq!(text(b"ID: \x82\xa0\x82\xa2"), "ID: あい");
        assert_eq!(text(b"\xc3\xbd\xc4 1"), "ﾃｽﾄ 1");
    }

    #[test]
    fn byte_order_marks_are_data() {
        let utf16 = super::decode_segment(b"\xff\xfeAB", None).unwrap();
        assert_eq!(utf16, "ÿþAB");
        let utf8 = super::decode_segment(b"\xef\xbb\xbfZ\xfcrich", None).unwrap();
        assert_eq!(utf8, "ï»¿Zürich");
    }

    #[test]
    fn unmarked_segments_are_utf8_or_western() {
        let text = |bytes: &[u8]| super::decode_segment(bytes, None).unwrap();
        assert_eq!(text("Straße".as_bytes()), "Straße");
        assert_eq!(text(b"Stra\xdfe"), "Straße");
        // No Shift JIS guess.
        assert_eq!(text(b"\x93\xfa\x96{"), "“ú–{");
        // A declared character set is not second-guessed.
        assert_eq!(
            super::decode_segment("ß".as_bytes(), Some(3)).as_deref(),
            Some("Ã\u{9f}")
        );
    }

    #[test]
    fn explicit_cp437_preserves_controls_and_maps_upper_bytes() {
        for eci in [0, 2] {
            assert_eq!(
                super::decode(&[0, 0x7f, 0x80, 0xe1, 0xff], Some(eci)).as_deref(),
                Some("\0\u{7f}Çß\u{a0}")
            );
        }
        assert_eq!(super::decode(&[0xe1], Some(3)).as_deref(), Some("á"));
        assert!(super::decode(&[0xe1], Some(900)).is_none());
    }
}
