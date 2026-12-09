//! Application variants: fixed data rules on top of a base symbology.
//!
//! A variant (ITF-14, HIBC, SSCC-18, UPNQR, ...) prints the same bars or
//! modules as its base format; what it adds is a data structure, a check
//! digit, fixed symbol options or a frame. Readers report the base format and
//! recognise the variant from the content, so [`Symbol::format`] stays the
//! base format and [`Symbol::variant`] records the variant. The rules follow
//! Zint 2.16 (`ITF14`, `DPLEIT`, `DPIDENT`, `LOGMARS`, `VIN`, `UPU_S10`,
//! `HIBC_*`, `DPD`, `NVE18`, `EAN14`, `UPNQR`, `MAILMARK_2D`, `DBAR_OMN`
//! truncated).
//!
//! A variant never changes the text a reader reports for the symbol. Encodings
//! that do, such as Telepen Numeric, Code 32 or PZN, are formats of their own,
//! as in the reader.

use crate::symbol::{BitMatrix, QuietZone, Symbol, SymbolKind};
use crate::{Error, Format, Options, Result, ean, mailmark};

/// Application variant of a base format; see [`Options::variant`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Variant {
    /// ITF-14 (GTIN-14 on ITF): 13 digits plus GS1 check digit, bearer box.
    Itf14,
    /// Deutsche Post Leitcode (ITF): 13 digits plus a 4/9-weighted check digit.
    Leitcode,
    /// Deutsche Post Identcode (ITF): 11 digits plus a 4/9-weighted check digit.
    Identcode,
    /// LOGMARS (Code 39, MIL-STD-1189): at most 30 characters.
    Logmars,
    /// Vehicle Identification Number (Code 39): 17 characters without I, O,
    /// Q; North American VINs (first character 1-5) have their check digit
    /// at position 9 verified.
    Vin,
    /// UPU S10 item identifier (Code 128): 2 letters, 8 digits, check digit,
    /// 2-letter country.
    UpuS10,
    /// Health Industry Bar Code: `+`, the data and a mod-43 check character.
    /// Over Code 39, Code 128, Data Matrix, QR, PDF417, `MicroPDF417`, Aztec.
    Hibc,
    /// DPD parcel label (Code 128): `%` identification tag plus 27
    /// alphanumerics.
    Dpd,
    /// SSCC-18 / NVE-18 (GS1-128): AI (00), 17 digits plus check digit.
    Sscc18,
    /// EAN-14 (GS1-128): AI (01), 13 digits plus check digit.
    Ean14,
    /// Slovenian UPN payment QR: version 15, level M, ECI 4 (ISO 8859-2),
    /// byte mode only.
    UpnQr,
    /// Swiss QR-bill code: UTF-8 text starting `SPC`, level M, at most
    /// version 25 and 997 characters. Build the text with
    /// [`payload`](crate::payload); [`Style::swiss_cross`](crate::Style)
    /// adds the cross.
    SwissQr,
    /// EPC069-12 Girocode: UTF-8 text starting `BCD`, level M, at most
    /// version 13 and 331 bytes. Build the text with [`payload`](crate::payload).
    EpcQr,
    /// Royal Mail Mailmark 2D (Data Matrix 24×24, 32×32 or 16×48).
    Mailmark2D,
    /// `DataBar` truncated: omnidirectional `DataBar` at 13 modules high.
    Truncated,
    /// `DataBar` stacked: the two halves in two rows, 13 modules high.
    Stacked,
    /// `DataBar` stacked omnidirectional: the two halves in two full-height
    /// rows.
    StackedOmni,
    /// Aztec Rune: a number 0-255 in an 11x11 compact core.
    Rune,
}

impl Variant {
    /// Every variant.
    pub const ALL: &'static [Self] = &[
        Self::Itf14,
        Self::Leitcode,
        Self::Identcode,
        Self::Logmars,
        Self::Vin,
        Self::UpuS10,
        Self::Hibc,
        Self::Dpd,
        Self::Sscc18,
        Self::Ean14,
        Self::UpnQr,
        Self::SwissQr,
        Self::EpcQr,
        Self::Mailmark2D,
        Self::Truncated,
        Self::Stacked,
        Self::StackedOmni,
        Self::Rune,
    ];

    /// Name used by the bindings (`variant=ITF14`, `{ variant: "HIBC" }`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Itf14 => "ITF14",
            Self::Leitcode => "Leitcode",
            Self::Identcode => "Identcode",
            Self::Logmars => "LOGMARS",
            Self::Vin => "VIN",
            Self::UpuS10 => "UPUS10",
            Self::Hibc => "HIBC",
            Self::Dpd => "DPD",
            Self::Sscc18 => "SSCC18",
            Self::Ean14 => "EAN14",
            Self::UpnQr => "UPNQR",
            Self::SwissQr => "SwissQR",
            Self::EpcQr => "EPCQR",
            Self::Mailmark2D => "Mailmark2D",
            Self::Truncated => "Truncated",
            Self::Stacked => "Stacked",
            Self::StackedOmni => "StackedOmni",
            Self::Rune => "Rune",
        }
    }

    /// Look up a name, ignoring case, `-`, `_` and spaces as
    /// [`Format::from_name`] does; `NVE18` is accepted for SSCC-18.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .collect();
        if key.eq_ignore_ascii_case("NVE18") {
            return Some(Self::Sscc18);
        }
        Self::ALL
            .iter()
            .copied()
            .find(|v| v.name().eq_ignore_ascii_case(&key))
    }

    /// Base formats the variant applies to.
    #[must_use]
    pub fn formats(self) -> &'static [Format] {
        match self {
            Self::Itf14 | Self::Leitcode | Self::Identcode => &[Format::Itf],
            Self::Logmars | Self::Vin => &[Format::Code39],
            Self::UpuS10 | Self::Dpd | Self::Sscc18 | Self::Ean14 => &[Format::Code128],
            Self::Hibc => &[
                Format::Code39,
                Format::Code128,
                Format::DataMatrix,
                Format::QrCode,
                Format::Pdf417,
                Format::MicroPdf417,
                Format::Aztec,
            ],
            Self::UpnQr | Self::SwissQr | Self::EpcQr => &[Format::QrCode],
            Self::Mailmark2D => &[Format::DataMatrix],
            Self::Truncated | Self::Stacked | Self::StackedOmni => &[Format::DataBar],
            Self::Rune => &[Format::Aztec],
        }
    }
}

impl std::fmt::Display for Variant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Variant {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Self::from_name(s).ok_or_else(|| Error::InvalidOption(format!("unknown variant {s}")))
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::InvalidData(message.into()))
}

/// Digits of `data` left-padded with zeros to `len`, as values 0-9. A
/// `len + 1`-digit input carries its check digit, which `check` verifies.
fn padded(data: &[u8], len: usize, what: &str) -> Result<(Vec<u8>, Option<u8>)> {
    if data.len() > len + 1 || !data.iter().all(u8::is_ascii_digit) {
        return invalid(format!(
            "{what}: up to {len} digits (or {} with check digit)",
            len + 1
        ));
    }
    let mut d: Vec<u8> = data.iter().map(|c| c - b'0').collect();
    let given = (d.len() == len + 1).then(|| d.pop()).flatten();
    let mut out = vec![0; len - d.len()];
    out.extend(d);
    Ok((out, given))
}

fn with_check(d: &[u8], given: Option<u8>, check: u8, what: &str) -> Result<String> {
    if given.is_some_and(|g| g != check) {
        return invalid(format!("{what}: check digit should be {check}"));
    }
    Ok(d.iter()
        .chain([&check])
        .map(|v| char::from(b'0' + v))
        .collect())
}

/// Deutsche Post check digit: weights 4 and 9 alternating from the right.
fn deutsche_post(d: &[u8]) -> u8 {
    let sum: u32 = d
        .iter()
        .rev()
        .zip([4u32, 9].iter().cycle())
        .map(|(&v, &w)| u32::from(v) * w)
        .sum();
    u8::try_from((10 - sum % 10) % 10).unwrap_or(0)
}

fn hibc(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() > 110 {
        return invalid("HIBC: at most 110 characters");
    }
    let up = data.to_ascii_uppercase();
    let mut sum = 41;
    for &c in &up {
        let Some(p) = crate::code39::ALPHABET.iter().position(|&s| s == c) else {
            return invalid("HIBC: letters, digits, space and -.$/+% only");
        };
        sum += p;
    }
    let mut out = vec![b'+'];
    out.extend(&up);
    out.push(crate::code39::ALPHABET[sum % 43]);
    Ok(out)
}

fn vin(data: &[u8]) -> Result<Vec<u8>> {
    let up = data.to_ascii_uppercase();
    if up.len() != 17
        || !up
            .iter()
            .all(|c| c.is_ascii_alphanumeric() && !b"IOQ".contains(c))
    {
        return invalid("VIN: 17 letters (no I, O, Q) and digits");
    }
    if (b'1'..=b'5').contains(&up[0]) {
        const WEIGHT: [u32; 17] = [8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];
        let value = |c: u8| -> u32 {
            u32::from(match c {
                b'0'..=b'9' => c - b'0',
                b'A'..=b'H' => c - b'A' + 1,
                b'J'..=b'R' => c - b'J' + 1,
                _ => c - b'S' + 2,
            })
        };
        let sum: u32 = up.iter().zip(WEIGHT).map(|(&c, w)| value(c) * w).sum();
        let check = match sum % 11 {
            10 => b'X',
            r => b'0' + u8::try_from(r).unwrap_or(0),
        };
        if up[8] != check {
            return invalid(format!(
                "VIN: check digit (position 9) should be {}",
                char::from(check)
            ));
        }
    }
    Ok(up)
}

fn upu_s10(data: &[u8]) -> Result<Vec<u8>> {
    let mut s = data.to_ascii_uppercase();
    let given = match s.len() {
        12 => None,
        13 => Some(s.remove(10)),
        _ => return invalid("UPU S10: 12 or 13 characters"),
    };
    if !s[..2].iter().all(u8::is_ascii_uppercase)
        || !s[2..10].iter().all(u8::is_ascii_digit)
        || !s[10..].iter().all(u8::is_ascii_uppercase)
        || given.is_some_and(|g| !g.is_ascii_digit())
    {
        return invalid("UPU S10: 2 letters, 8 (or 9) digits, 2 letters");
    }
    let sum: u32 = s[2..10]
        .iter()
        .zip([8u32, 6, 4, 2, 3, 5, 9, 7])
        .map(|(&c, w)| u32::from(c - b'0') * w)
        .sum();
    let check = match 11 - sum % 11 {
        10 => 0,
        11 => 5,
        c => c,
    };
    let check = b'0' + u8::try_from(check).unwrap_or(0);
    if given.is_some_and(|g| g != check) {
        return invalid(format!(
            "UPU S10: check digit should be {}",
            char::from(check)
        ));
    }
    s.insert(10, check);
    Ok(s)
}

fn dpd(data: &[u8]) -> Result<Vec<u8>> {
    let mut s = match data.len() {
        27 => [b"%".as_slice(), data].concat(),
        28 => data.to_vec(),
        _ => return invalid("DPD: 27 characters (or 28 with identification tag)"),
    };
    s[1..].make_ascii_uppercase();
    if !(0x20..0x7f).contains(&s[0]) || !s[1..].iter().all(u8::is_ascii_alphanumeric) {
        return invalid("DPD: printable tag, then 27 letters and digits");
    }
    Ok(s)
}

const LATIN2: [u16; 96] = [
    0x00A0, 0x0104, 0x02D8, 0x0141, 0x00A4, 0x013D, 0x015A, 0x00A7, 0x00A8, 0x0160, 0x015E, 0x0164,
    0x0179, 0x00AD, 0x017D, 0x017B, 0x00B0, 0x0105, 0x02DB, 0x0142, 0x00B4, 0x013E, 0x015B, 0x02C7,
    0x00B8, 0x0161, 0x015F, 0x0165, 0x017A, 0x02DD, 0x017E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102,
    0x00C4, 0x0139, 0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E,
    0x0110, 0x0143, 0x0147, 0x00D3, 0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170,
    0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1, 0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7,
    0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F, 0x0111, 0x0144, 0x0148, 0x00F3,
    0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD, 0x0163, 0x02D9,
];

/// The ISO 8859-2 byte of `c`, if it has one.
pub(crate) fn latin2_byte(c: char) -> Option<u8> {
    let u = u32::from(c);
    if u < 0xA0 {
        u8::try_from(u).ok()
    } else {
        LATIN2
            .iter()
            .position(|&l| u32::from(l) == u)
            .and_then(|p| u8::try_from(p + 0xA0).ok())
    }
}

/// UTF-8 text as ISO 8859-2 bytes; bytes that are not UTF-8 are taken as
/// ISO 8859-2 already. Returns the bytes and the text a reader shows.
fn latin2(data: &[u8]) -> Result<(Vec<u8>, String)> {
    let Ok(text) = std::str::from_utf8(data) else {
        let text = data
            .iter()
            .map(|&b| match b {
                0..0xA0 => char::from(b),
                _ => char::from_u32(u32::from(LATIN2[usize::from(b - 0xA0)])).unwrap_or('?'),
            })
            .collect();
        return Ok((data.to_vec(), text));
    };
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let Some(b) = latin2_byte(c) else {
            return invalid(format!("UPNQR: {c} is not in ISO 8859-2"));
        };
        out.push(b);
    }
    Ok((out, text.to_owned()))
}

/// Mailmark 2D sizes (rows, columns, data capacity), in order of preference.
const MAILMARK_2D_SIZES: [(u8, u8, usize); 3] = [(24, 24, 51), (16, 48, 70), (32, 32, 90)];

/// Mailmark 2D: prefix `JGB `, pad the return postcode and reserved field,
/// validate the fixed fields; returns the data and the Data Matrix size.
fn mailmark_2d(data: &[u8], options: &Options) -> Result<(Vec<u8>, (u8, u8))> {
    if !(28..=90).contains(&data.len()) {
        return invalid("Mailmark 2D: 28 to 90 characters");
    }
    let mut s = if data.len() >= 4 && data[..3].eq_ignore_ascii_case(b"JGB") && data[3] == b' ' {
        data.to_vec()
    } else if data.len() > 86 {
        return invalid("Mailmark 2D: at most 86 characters without the JGB prefix");
    } else {
        [b"JGB ".as_slice(), data].concat()
    };
    if s.len() < 32 {
        return invalid("Mailmark 2D: at least 32 characters with the JGB prefix");
    }
    if s.len() < 45 {
        s.resize(45, b' ');
    }
    s[..39].make_ascii_uppercase();
    let f = &s[..45];
    if !f
        .iter()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b' ')
    {
        return invalid("Mailmark 2D: letters, digits and spaces in the first 45 characters");
    }
    let blank = |r: &[u8]| r.iter().all(|&c| c == b' ');
    let ok = f[4] != b' '
        && f[5] == b'1'
        && f[6] != b' '
        && f[7..22].iter().all(u8::is_ascii_digit)
        && (blank(&f[22..31]) || mailmark::valid_2d_postcode(destination(&f[22..31])))
        && (b'0'..=b'6').contains(&f[31])
        && (blank(&f[32..39]) || mailmark::valid_2d_postcode(&return_postcode(&f[32..39])))
        && blank(&f[39..45]);
    if !ok {
        return invalid(
            "Mailmark 2D: information type, version 1, class, 7-digit supply chain ID, \
             8-digit item ID, postcode + DPS, service type 0-6, return postcode, 6 reserved spaces",
        );
    }
    let allowed: Vec<_> = MAILMARK_2D_SIZES
        .iter()
        .filter(|&&(r, c, _)| {
            options.rows.is_none_or(|v| v == r)
                && options.columns.is_none_or(|v| v == c)
                && match options.shape {
                    crate::Shape::Auto => true,
                    crate::Shape::Square => r == c,
                    crate::Shape::Rectangular => r != c,
                }
        })
        .collect();
    if allowed.is_empty() {
        return Err(Error::InvalidOption(
            "Mailmark 2D sizes are 24x24, 16x48 and 32x32".into(),
        ));
    }
    let Some(&&(rows, columns, _)) = allowed.iter().find(|&&&(_, _, max)| s.len() <= max) else {
        return Err(Error::DataTooLong);
    };
    Ok((s, (rows, columns)))
}

/// The destination postcode as Zint checks it: an outward code of 2-4
/// characters alone, else all 9 characters.
fn destination(p: &[u8]) -> &[u8] {
    let end = p.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    if (2..=4).contains(&end) { &p[..end] } else { p }
}

/// The 7-character return postcode with a dummy DPS (`1A`), as Zint checks it.
fn return_postcode(p: &[u8]) -> Vec<u8> {
    let end = p.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
    let mut out = p[..end].to_vec();
    out.extend(b"1A");
    out.resize(9, b' ');
    out
}

/// Draw the ITF symbol inside a bearer box `width` modules wide, with the
/// 10-module quiet zones inside the box (GS1 General Specifications 5.3.3).
pub(crate) fn bearer_box(symbol: &mut Symbol, width: u8) {
    let SymbolKind::Linear(l) = &symbol.kind else {
        return;
    };
    let (b, q) = (usize::from(width), 10);
    let row = l.modules();
    let h = usize::from(l.height);
    let mut m = BitMatrix::new(row.len() + 2 * (b + q), h + 2 * b);
    for y in 0..m.height {
        for x in 0..m.width {
            let frame = y < b || y >= h + b || x < b || x >= m.width - b;
            let bar = !frame && x >= b + q && x < b + q + row.len() && row[x - b - q];
            m.set(x, y, frame || bar);
        }
    }
    symbol.kind = SymbolKind::Matrix(m);
    symbol.quiet_zone = QuietZone::default();
}

/// The base-format payload for `variant`; adjusts `o` (check digit, GS1,
/// fixed sizes).
fn payload(variant: Variant, data: &[u8], options: &Options, o: &mut Options) -> Result<Vec<u8>> {
    Ok(match variant {
        Variant::Itf14 => {
            let data = data
                .strip_prefix(b"(01)")
                .or_else(|| data.strip_prefix(b"[01]"))
                .unwrap_or(data);
            let data = if matches!(data.len(), 15 | 16) && data.starts_with(b"01") {
                &data[2..]
            } else {
                data
            };
            let (d, given) = padded(data, 13, "ITF-14")?;
            with_check(&d, given, ean::check_digit(&d), "ITF-14")?.into_bytes()
        }
        Variant::Leitcode | Variant::Identcode => {
            let len = if variant == Variant::Leitcode { 13 } else { 11 };
            let (d, given) = padded(data, len, variant.name())?;
            with_check(&d, given, deutsche_post(&d), variant.name())?.into_bytes()
        }
        Variant::Logmars => {
            if data.len() > 30 {
                return invalid("LOGMARS: at most 30 characters");
            }
            data.to_ascii_uppercase()
        }
        Variant::Vin => vin(data)?,
        Variant::UpuS10 => upu_s10(data)?,
        Variant::Hibc => hibc(data)?,
        Variant::Dpd => dpd(data)?,
        Variant::Sscc18 | Variant::Ean14 => {
            let (ai, len) = if variant == Variant::Sscc18 {
                (b"00", 17)
            } else {
                (b"01", 13)
            };
            let mut d = data;
            for p in [[b'(', ai[0], ai[1], b')'], [b'[', ai[0], ai[1], b']']] {
                if (d.len() == len + 4 || d.len() == len + 5) && d.starts_with(&p) {
                    d = &d[4..];
                }
            }
            if (d.len() == len + 2 || d.len() == len + 3) && d.starts_with(ai) {
                d = &d[2..];
            }
            let (digits, given) = padded(d, len, variant.name())?;
            let body = with_check(&digits, given, ean::check_digit(&digits), variant.name())?;
            o.gs1 = true;
            format!("({}{}){body}", char::from(ai[0]), char::from(ai[1])).into_bytes()
        }
        Variant::UpnQr | Variant::SwissQr | Variant::EpcQr => {
            unreachable!("the QR payment variants are encoded directly")
        }
        Variant::Mailmark2D => {
            let (s, (rows, columns)) = mailmark_2d(data, options)?;
            (o.rows, o.columns) = (Some(rows), Some(columns));
            s
        }
        Variant::Truncated | Variant::Stacked | Variant::StackedOmni | Variant::Rune => {
            data.to_vec()
        }
    })
}

/// Encode `data` as `variant` over `format`; the options are checked. The
/// options passed on keep `variant`, which the `DataBar` and Aztec encoders
/// read for the stacked layouts and the rune.
pub(crate) fn encode(
    variant: Variant,
    format: Format,
    data: &[u8],
    options: &Options,
) -> Result<Symbol> {
    let mut o = Options {
        bearer: None,
        ..options.clone()
    };
    let mut symbol = if variant == Variant::UpnQr {
        let (bytes, text) = latin2(data)?;
        o.version = Some(15);
        o.ecc = Some(1);
        o.eci = Some(4);
        let matrix = crate::qr::upnqr(&bytes, &o)?;
        Symbol::new(format, SymbolKind::Matrix(matrix), text)
    } else if let Some((prefix, max_version)) = match variant {
        Variant::SwissQr => Some(("SPC\n0200\n1\n", 25)),
        Variant::EpcQr => Some(("BCD\n", 13)),
        _ => None,
    } {
        let text = std::str::from_utf8(data)
            .map_err(|_| Error::InvalidData(format!("{variant}: the text is not UTF-8")))?;
        if !text.starts_with(prefix) {
            return invalid(format!(
                "{variant}: the text must start with {:?}; build it with `payload`",
                prefix.replace('\n', "\\n")
            ));
        }
        o.ecc = Some(1);
        let mut symbol = crate::encode_plain(format, data, &o)?;
        let version = symbol.qr_info().map_or(0, |q| usize::from(q.version));
        if version > max_version {
            return Err(Error::DataTooLong);
        }
        if options.swiss_cross && variant == Variant::SwissQr {
            // (`options::check` allows the flag for SwissQR only.)
            // The cross has a fixed size, so it only fits some versions (not
            // every larger one: the Reed-Solomon blocks differ): take the
            // smallest from the natural one up that passes the budget.
            // `version <= max_version` was checked above and the cross fits
            // version 25 (a unit test in `style` keeps that true), so the
            // search always ends.
            let fit = (version..=max_version)
                .find(|&v| crate::style::cross_fits(v))
                .expect("the Swiss cross fits the largest QR-bill version");
            if fit != version {
                o.version = Some(u8::try_from(fit).map_err(|_| Error::DataTooLong)?);
                symbol = crate::encode_plain(format, data, &o)?;
            }
        }
        symbol
    } else {
        let payload = payload(variant, data, options, &mut o)?;
        crate::encode_plain(format, &payload, &o)?
    };
    if let SymbolKind::Linear(l) = &mut symbol.kind {
        match variant {
            Variant::Truncated => l.height = 13,
            Variant::Leitcode | Variant::Identcode => l.height = 72,
            _ => {}
        }
    }
    symbol.variant = Some(variant);
    Ok(symbol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for &v in Variant::ALL {
            assert_eq!(Variant::from_name(v.name()), Some(v));
            assert_eq!(Variant::from_name(&v.name().to_lowercase()), Some(v));
        }
        assert_eq!(Variant::from_name("nve18"), Some(Variant::Sscc18));
        assert_eq!(Variant::from_name("ITF-14"), Some(Variant::Itf14));
        assert_eq!(Variant::from_name("NVE 18"), Some(Variant::Sscc18));
    }

    #[test]
    fn check_digits() {
        assert_eq!(hibc(b"A123BJC5D6E71").unwrap(), b"+A123BJC5D6E71G");
        assert_eq!(upu_s10(b"EE87654321GB").unwrap(), b"EE876543216GB");
        assert_eq!(deutsche_post(&[2, 1, 3, 4, 8, 0, 7, 5, 0, 1, 6, 4, 0]), 1);
        assert!(vin(b"1M8GDM9AXKP042788").is_ok());
        assert!(vin(b"1M8GDM9A1KP042788").is_err());
    }

    #[test]
    fn deutsche_post_takes_its_check_digit() {
        let leit = |d: &[u8]| encode(Variant::Leitcode, Format::Itf, d, &Options::default());
        let (a, b) = (
            leit(b"2134807501640").unwrap(),
            leit(b"21348075016401").unwrap(),
        );
        assert_eq!(a.kind, b.kind);
        assert!(leit(b"21348075016402").is_err());
    }

    #[test]
    fn latin2_text() {
        assert!(latin2("Plačilo €".as_bytes()).is_err());
        let (b, t) = latin2("Plačilo".as_bytes()).unwrap();
        assert_eq!(b, b"Pla\xe8ilo");
        assert_eq!(t, "Plačilo");
    }
}
