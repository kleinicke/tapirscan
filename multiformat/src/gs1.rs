//! The structure of GS1 element strings (GS1 General Specifications, section 3
//! and the table of element strings with predefined length), shared by the
//! composite reader and the content parser of the public API.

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
