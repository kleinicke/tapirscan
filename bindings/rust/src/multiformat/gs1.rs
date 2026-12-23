//! The structure of GS1 element strings (GS1 General Specifications, section 3
//! and the table of element strings with predefined length), shared by the
//! `DataBar` Expanded and composite readers and the content parser of the public
//! API.

/// Length of the application identifier at the start of `text`, from its first
/// two digits, or `None` when `text` does not start with a whole identifier.
#[must_use]
pub fn ai_length(text: &[u8]) -> Option<usize> {
    let length = match prefix(text)? {
        0..=4 | 10..=22 | 30 | 37 | 90..=99 => 2,
        23..=25 | 40..=42 | 71 => 3,
        31..=36 | 39 | 43 | 70 | 72 | 80..=82 => 4,
        _ => return None,
    };
    text.get(..length)?
        .iter()
        .all(u8::is_ascii_digit)
        .then_some(length)
}

/// Data length of the identifier `ai` when it is predefined, so that no GS
/// follows its element; `None` for variable length.
#[must_use]
pub fn predefined_length(ai: &[u8]) -> Option<usize> {
    Some(match prefix(ai)? {
        0 => 18,
        1..=3 => 14,
        4 => 16,
        11..=19 | 31..=36 => 6,
        20 => 2,
        41 => 13,
        _ => return None,
    })
}

/// What the `DataBar` Expanded reader knows about one element string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Element {
    /// Digits of the application identifier.
    pub(crate) identifier: usize,
    /// The exact data length, or `None` when it varies.
    pub(crate) fixed: Option<usize>,
    /// The longest data.
    pub(crate) maximum: usize,
    /// Whether the data is all digits.
    pub(crate) numeric: bool,
}

/// The element string starting `rest`, for the application identifiers the
/// `DataBar` Expanded reader accepts; `None` for any other start.
pub(crate) fn element(rest: &[u8]) -> Option<Element> {
    let identifier = ai_length(rest)?;
    // Four-digit identifiers are listed by their first three digits.
    let key = rest[..identifier.min(3)]
        .iter()
        .fold(0_u16, |key, &digit| key * 10 + u16::from(digit - b'0'));
    // (exact length or 0 when it varies, longest data, digits only)
    let (fixed, maximum, numeric) = match (identifier, key) {
        (2, 0..=3 | 11..=13 | 15..=17 | 20) | (3, 410..=417) | (4, 310..=369) => {
            let length = predefined_length(rest)?;
            (length, length, true)
        }
        (2, 10 | 21) | (3, 243 | 254 | 420 | 710..=716) => (0, 20, false),
        (2, 22) => (0, 29, false),
        (2, 30 | 37) => (0, 8, true),
        (2, 90) | (3, 240 | 241 | 250 | 251 | 253 | 400 | 401 | 403) => (0, 30, false),
        (2, 91..=99) => (0, 90, false),
        (3, 235) => (0, 28, false),
        (3, 242) => (0, 6, true),
        (3, 255) => (0, 25, true),
        (3, 402) => (17, 17, true),
        (3, 421) => (0, 12, false),
        (3, 422 | 424 | 426) => (3, 3, true),
        (3, 423 | 425) | (4, 390 | 392) => (0, 15, true),
        (3, 427) => (0, 3, false),
        (4, 391 | 393) => (0, 18, true),
        (4, 394) => (4, 4, true),
        (4, 395) => (6, 6, true),
        (4, 430..=433 | 700..=704 | 723..=725 | 800..=803 | 810 | 811 | 820) => (0, 70, false),
        _ => return None,
    };
    Some(Element {
        identifier,
        fixed: (fixed > 0).then_some(fixed),
        maximum,
        numeric,
    })
}

/// The number formed by the two leading digits.
fn prefix(text: &[u8]) -> Option<u8> {
    match text {
        [a @ b'0'..=b'9', b @ b'0'..=b'9', ..] => Some((a - b'0') * 10 + (b - b'0')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_whole_application_identifiers() {
        assert_eq!(ai_length(b"0109501101530003"), Some(2));
        assert_eq!(ai_length(b"414950"), Some(3));
        assert_eq!(ai_length(b"3103001234"), Some(4));
        assert_eq!(ai_length(b"31"), None);
        assert_eq!(ai_length(b"31x0"), None);
        assert_eq!(ai_length(b"0"), None);
        assert_eq!(ai_length(b"0509"), None);
        assert_eq!(ai_length(b"6000"), None);
    }

    /// Which starts of an element string the `DataBar` Expanded reader accepts,
    /// over all four-digit starts: (first, last, (identifier length, exact data
    /// length or 0, longest data, digits only)). Every other start is rejected.
    #[test]
    fn pins_the_accepted_element_strings() {
        type Row = (u32, u32, (usize, usize, usize, bool));
        const ACCEPTED: [Row; 46] = [
            (0, 99, (2, 18, 18, true)),
            (100, 399, (2, 14, 14, true)),
            (1000, 1099, (2, 0, 20, false)),
            (1100, 1399, (2, 6, 6, true)),
            (1500, 1799, (2, 6, 6, true)),
            (2000, 2099, (2, 2, 2, true)),
            (2100, 2199, (2, 0, 20, false)),
            (2200, 2299, (2, 0, 29, false)),
            (2350, 2359, (3, 0, 28, false)),
            (2400, 2419, (3, 0, 30, false)),
            (2420, 2429, (3, 0, 6, true)),
            (2430, 2439, (3, 0, 20, false)),
            (2500, 2519, (3, 0, 30, false)),
            (2530, 2539, (3, 0, 30, false)),
            (2540, 2549, (3, 0, 20, false)),
            (2550, 2559, (3, 0, 25, true)),
            (3000, 3099, (2, 0, 8, true)),
            (3100, 3699, (4, 6, 6, true)),
            (3700, 3799, (2, 0, 8, true)),
            (3900, 3909, (4, 0, 15, true)),
            (3910, 3919, (4, 0, 18, true)),
            (3920, 3929, (4, 0, 15, true)),
            (3930, 3939, (4, 0, 18, true)),
            (3940, 3949, (4, 4, 4, true)),
            (3950, 3959, (4, 6, 6, true)),
            (4000, 4019, (3, 0, 30, false)),
            (4020, 4029, (3, 17, 17, true)),
            (4030, 4039, (3, 0, 30, false)),
            (4100, 4179, (3, 13, 13, true)),
            (4200, 4209, (3, 0, 20, false)),
            (4210, 4219, (3, 0, 12, false)),
            (4220, 4229, (3, 3, 3, true)),
            (4230, 4239, (3, 0, 15, true)),
            (4240, 4249, (3, 3, 3, true)),
            (4250, 4259, (3, 0, 15, true)),
            (4260, 4269, (3, 3, 3, true)),
            (4270, 4279, (3, 0, 3, false)),
            (4300, 4339, (4, 0, 70, false)),
            (7000, 7049, (4, 0, 70, false)),
            (7100, 7169, (3, 0, 20, false)),
            (7230, 7259, (4, 0, 70, false)),
            (8000, 8039, (4, 0, 70, false)),
            (8100, 8119, (4, 0, 70, false)),
            (8200, 8209, (4, 0, 70, false)),
            (9000, 9099, (2, 0, 30, false)),
            (9100, 9999, (2, 0, 90, false)),
        ];
        let plain = |text: &str| {
            element(text.as_bytes())
                .map(|e| (e.identifier, e.fixed.unwrap_or(0), e.maximum, e.numeric))
        };
        for start in 0..10_000 {
            let expected = ACCEPTED
                .iter()
                .find(|(first, last, _)| (*first..=*last).contains(&start))
                .map(|row| row.2);
            assert_eq!(plain(&format!("{start:04}")), expected, "{start:04}");
        }
        // Only the identifier's own digits are needed.
        assert_eq!(plain("01"), Some((2, 14, 14, true)));
        assert_eq!(plain("235"), Some((3, 0, 28, false)));
        assert_eq!(plain("3100"), Some((4, 6, 6, true)));
        for short in ["", "1", "31", "310", "40", "8a", "9x", "31a0", "310a"] {
            assert_eq!(plain(short), None, "{short}");
        }
    }

    #[test]
    fn knows_the_predefined_lengths() {
        for (ai, length) in [
            ("00", 18),
            ("01", 14),
            ("03", 14),
            ("04", 16),
            ("17", 6),
            ("20", 2),
            ("3103", 6),
            ("3622", 6),
            ("414", 13),
        ] {
            assert_eq!(predefined_length(ai.as_bytes()), Some(length), "{ai}");
        }
        for ai in ["10", "21", "30", "37", "3900", "420", "90"] {
            assert_eq!(predefined_length(ai.as_bytes()), None, "{ai}");
        }
    }
}
