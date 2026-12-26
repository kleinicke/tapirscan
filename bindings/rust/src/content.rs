//! Structured interpretation of decoded text: GS1 element strings, standard
//! QR payloads (URL, Wi-Fi, contacts, events, messages, locations), payment
//! slips (Swiss QR-bill, EPC/SEPA), HIBC, VINs, AAMVA identity documents and
//! ISBNs.
//!
//! Parsing is separate from scanning: it never changes what the scanner reads,
//! and text that matches no known structure has no content.

use std::ops::Range;

use serde::Serialize;

pub use crate::content_kind::ContentKind;
use crate::multiformat::gs1::{ai_length, predefined_length};

/// One named value. Names repeat where the payload repeats them (several
/// phone numbers of a contact, several GS1 elements with one AI).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Field {
    /// Field name: an application identifier such as `"01"` for GS1, otherwise
    /// a documented camelCase name such as `"ssid"`.
    pub name: String,
    /// Field value, unescaped but otherwise as encoded (dates stay unconverted).
    pub value: String,
}

/// Structured content of a decoded payload, with fields in payload order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Content {
    /// Recognized payload kind.
    pub kind: ContentKind,
    /// Named values in payload order; absent and empty values are omitted.
    pub fields: Vec<Field>,
}

impl Content {
    /// First value of a field.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.value.as_str())
    }

    /// Every value of a field, in payload order.
    pub fn get_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.fields
            .iter()
            .filter(move |field| field.name == name)
            .map(|field| field.value.as_str())
    }

    fn new(kind: ContentKind) -> Self {
        Self {
            kind,
            fields: Vec::new(),
        }
    }

    /// Fixed-width data, each field at its place without the spaces that fill it.
    fn cut<const N: usize>(kind: ContentKind, data: &str, at: [(&str, Range<usize>); N]) -> Self {
        let mut content = Self::new(kind);
        for (name, range) in at {
            content.push(name, data[range].trim_end());
        }
        content
    }

    fn insert(&mut self, at: usize, name: &str, value: impl Into<String>) {
        let value = value.into();
        if !value.is_empty() {
            let name = name.into();
            self.fields.insert(at, Field { name, value });
        }
    }

    fn push(&mut self, name: &str, value: impl Into<String>) {
        self.insert(self.fields.len(), name, value);
    }

    /// Lines in the order of their names.
    fn push_lines(&mut self, names: &[&str], lines: &[&str]) {
        for (name, line) in names.iter().zip(lines) {
            self.push(name, line.trim());
        }
    }

    /// The parameters of a URI's query under the names of their fields.
    fn push_query(&mut self, query: &str, names: &[(&str, &str)]) {
        for (parameter, name) in names {
            let value = query.split('&').find_map(|pair| {
                let (key, value) = pair.split_once('=')?;
                key.eq_ignore_ascii_case(parameter).then_some(value)
            });
            self.push(name, query_decode(value.unwrap_or_default()));
        }
    }

    /// A GS1 element; `None` if its identifier or its data are not valid.
    fn push_element(&mut self, ai: &str, value: &str) -> Option<()> {
        (ai_length(ai.as_bytes()) == Some(ai.len()) && gs1_element_valid(ai, value))
            .then(|| self.push(ai, value))
    }

    fn nonempty(self) -> Option<Self> {
        (!self.fields.is_empty()).then_some(self)
    }
}

type Parser = fn(&str) -> Option<Content>;

/// The prefixes that name a payload, and the readers of what follows them.
const PREFIXES: [(&str, Parser); 14] = [
    ("URLTO:", urlto),
    ("MEBKM:", mebkm),
    ("MAILTO:", mailto),
    ("MATMSG:", matmsg),
    ("SMTP:", smtp),
    ("TEL:", |number| {
        single(ContentKind::Phone, "number", number.trim()).nonempty()
    }),
    ("SMSTO:", smsto),
    ("MMSTO:", smsto),
    ("SMS:", sms_uri),
    ("MMS:", sms_uri),
    ("GEO:", geo),
    ("WIFI:", wifi),
    ("MECARD:", mecard),
    ("BIZCARD:", bizcard),
];

/// Recognize the structure of decoded text.
///
/// `gs1` is the reader's GS1 flag (`Barcode::gs1`): when true the text is
/// parsed as a GS1 element string with `<GS>` (0x1D) separators. The text may
/// start with its symbology identifier; behind one of GS1 data (`]C1`, `]d2`,
/// `]Q3`, `]e0`, `]J1`, `]L3`, `]z1`), and in the bracketed human-readable form
/// `(01)…`, elements are recognized without the flag.
/// Returns `None` when the text matches no supported structure or fails its
/// checks (check digits, mandatory lines).
#[must_use]
pub fn parse_content(text: &str, gs1: bool) -> Option<Content> {
    const GS1: [&str; 7] = ["]C1", "]d2", "]Q3", "]e0", "]J1", "]L3", "]z1"];
    let (text, gs1) = match text.as_bytes() {
        [b']', code, modifier, ..]
            if code.is_ascii_alphabetic() && modifier.is_ascii_alphanumeric() =>
        {
            (&text[3..], gs1 || GS1.contains(&&text[..3]))
        }
        _ => (text, gs1),
    };
    // A GS1 QR Code or Data Matrix may hold a Digital Link URL instead of
    // element strings, so a failed element parse falls through.
    if gs1 && let Some(content) = gs1_elements(text) {
        return Some(content);
    }
    if text.starts_with('(')
        && let Some(content) = gs1_bracketed(text)
    {
        return Some(content);
    }
    // Leading whitespace before a prefix or a bare value is not part of it.
    let text = text.trim_start();
    let starts = |prefix: &str| {
        let start = text.get(..prefix.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    };
    if has_web_scheme(text) {
        return web_url(text);
    }
    if starts("WWW.")
        && let Some(content) = web_url(text)
    {
        return Some(content);
    }
    if let Some((prefix, parse)) = PREFIXES.iter().find(|(prefix, _)| starts(prefix)) {
        return parse(&text[prefix.len()..]);
    }
    if starts("BEGIN:VCARD") {
        return vcard(text);
    }
    if starts("BEGIN:VEVENT") || starts("BEGIN:VCALEN") {
        return vevent(text);
    }
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    match lines.first().copied() {
        Some("SPC") => return swiss_qr_bill(&lines),
        Some("BCD") => return epc_payment(&lines),
        Some("UPNQR") => return upn_qr(&lines),
        _ => {}
    }
    if text.starts_with('@') && (text.contains("ANSI ") || text.contains("AAMVA")) {
        return aamva(text);
    }
    if text.starts_with('+') {
        return hibc(text);
    }
    if text.starts_with("JGB ") {
        return mailmark_2d(text);
    }
    if text.starts_with('%') {
        return dpd(text);
    }
    isbn(text)
        .or_else(|| email_address(text))
        .or_else(|| vin(text))
        .or_else(|| upu_s10(text))
}

/// Recognize the structure of a read, using its format where the text alone
/// is ambiguous.
///
/// Same as [`parse_content`], except that an ITF with 14 digits is a GTIN
/// (ITF-14, kind `GS1` with field `"01"`) when its GS1 check digit holds,
/// otherwise a Deutsche Post Leitcode when that check digit holds, and an ITF
/// with 12 digits is a Deutsche Post Identcode when its check digit holds.
/// Identcode `customer` and `delivery` are the nominal three and six digit
/// split; Deutsche Post assigns customer numbers of other lengths too.
/// GS1 wins when both check digits of a 14-digit ITF hold.
#[must_use]
pub fn parse_barcode_content(format: crate::Format, text: &str, gs1: bool) -> Option<Content> {
    if crate::multiformat::RETAIL_ONLY {
        // The digits of EAN and UPC can only be an ISBN.
        return isbn(text);
    }
    if format == crate::Format::Itf {
        match text.len() {
            14 if gs1_check_digit(text) => {
                return Some(single(ContentKind::Gs1, "01", text));
            }
            14 if deutsche_post_check(text) => {
                let fields = [
                    ("postalCode", 0..5),
                    ("street", 5..8),
                    ("houseNumber", 8..11),
                    ("product", 11..13),
                ];
                return Some(Content::cut(ContentKind::Leitcode, text, fields));
            }
            12 if deutsche_post_check(text) => {
                let fields = [("center", 0..2), ("customer", 2..5), ("delivery", 5..11)];
                return Some(Content::cut(ContentKind::Identcode, text, fields));
            }
            _ => {}
        }
    }
    parse_content(text, gs1)
}

// ---------------------------------------------------------------- Postal

/// Deutsche Post Leitcode and Identcode check digit: digits weighted 4 and 9
/// alternately, starting with 4 at the first digit.
fn deutsche_post_check(text: &str) -> bool {
    if !digits(text) {
        return false;
    }
    let (data, check) = text.as_bytes().split_at(text.len() - 1);
    let sum: u32 = data
        .iter()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 4 } else { 9 })
        .sum();
    u32::from(check[0] - b'0') == (10 - sum % 10) % 10
}

/// UPU S10 item identifier: service indicator (two letters), serial number
/// (eight digits), check digit and ISO 3166-1 alpha-2 country code. Service
/// indicators starting with J, K, S, T or W are reserved by the standard.
fn upu_s10(text: &str) -> Option<Content> {
    let b = text.as_bytes();
    if b.len() != 13
        || !b[..2].iter().all(u8::is_ascii_uppercase)
        || matches!(b[0], b'J' | b'K' | b'S' | b'T' | b'W')
        || !b[2..11].iter().all(u8::is_ascii_digit)
        || !b[11..].iter().all(u8::is_ascii_uppercase)
        || !is_country_code(&text[11..])
    {
        return None;
    }
    let sum: u32 = b[2..10]
        .iter()
        .zip([8, 6, 4, 2, 3, 5, 9, 7])
        .map(|(d, w)| u32::from(d - b'0') * w)
        .sum();
    let check = match 11 - sum % 11 {
        10 => 0,
        11 => 5,
        n => n,
    };
    if u32::from(b[10] - b'0') != check {
        return None;
    }
    let fields = [
        ("serviceIndicator", 0..2),
        ("serial", 2..10),
        ("check", 10..11),
        ("country", 11..13),
    ];
    Some(Content::cut(ContentKind::UpuS10, text, fields))
}

/// The officially assigned ISO 3166-1 alpha-2 codes.
const COUNTRY_CODES: &str = "\
    AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ BL BM BN BO BQ \
    BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR CU CV CW CX CY CZ DE DJ DK DM \
    DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS \
    GT GU GW GY HK HM HN HR HT HU ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN \
    KP KR KW KY KZ LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ \
    MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF PG PH PK PL PM \
    PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI SJ SK SL SM SN SO SR SS ST SV \
    SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI \
    VN VU WF WS YE YT ZA ZM ZW";

fn is_country_code(code: &str) -> bool {
    COUNTRY_CODES.split_ascii_whitespace().any(|c| c == code)
}

/// DPD parcel barcode: `%`, destination postcode (seven characters, padded),
/// parcel (tracking) number (fourteen: four characters and ten digits),
/// service code (three digits) and ISO 3166 numeric destination country
/// (three digits). Other identification tags are not recognized.
fn dpd(text: &str) -> Option<Content> {
    let rest = text.strip_prefix('%')?;
    if rest.len() != 27 || !capitals_and_digits(rest) || !digits(&rest[11..]) {
        return None;
    }
    let fields = [
        ("postalCode", 0..7),
        ("parcelNumber", 7..21),
        ("service", 21..24),
        ("country", 24..27),
    ];
    Some(Content::cut(ContentKind::Dpd, rest, fields))
}

/// Royal Mail Mailmark 2D item data (Data Matrix): `JGB `, information type,
/// version, class, supply chain ID (seven digits), item ID (eight digits),
/// destination postcode and delivery point suffix (nine), service type (0-6),
/// return postcode (seven), six reserved spaces and customer content.
fn mailmark_2d(text: &str) -> Option<Content> {
    let head = text.as_bytes().get(..45)?;
    let code = |b: &u8| b.is_ascii_uppercase() || b.is_ascii_digit();
    let postcode = |b: &u8| code(b) || *b == b' ';
    if !text.is_ascii()
        || !head[4..7].iter().all(code)
        || !head[7..22].iter().all(u8::is_ascii_digit)
        || !head[22..31].iter().all(postcode)
        || !(b'0'..=b'6').contains(&head[31])
        || !head[32..39].iter().all(postcode)
        || head[39..].iter().any(|&b| b != b' ')
    {
        return None;
    }
    let fields = [
        ("informationType", 4..5),
        ("version", 5..6),
        ("class", 6..7),
        ("supplyChain", 7..14),
        ("item", 14..22),
        ("destination", 22..31),
        ("serviceType", 31..32),
        ("returnPostalCode", 32..39),
        ("customerContent", 45..text.len()),
    ];
    Some(Content::cut(ContentKind::Mailmark2D, text, fields))
}

fn digits(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit())
}

fn capitals_and_digits(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The parts that aren't empty.
fn joined<'a>(parts: impl IntoIterator<Item = &'a str>, between: &str) -> String {
    let parts = parts.into_iter().map(str::trim);
    let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    parts.join(between)
}

fn single(kind: ContentKind, name: &str, value: &str) -> Content {
    let mut content = Content::new(kind);
    content.push(name, value);
    content
}

// ---------------------------------------------------------------- GS1

/// Nonempty digits with a valid GS1 mod-10 check digit (GTIN, SSCC, GLN).
pub(crate) fn gs1_check_digit(text: &str) -> bool {
    digits(text)
        && text
            .split_at_checked(text.len().wrapping_sub(1))
            .is_some_and(|(body, check)| check.parse() == Ok(gs1_check_value(body)))
}

/// GS1 mod-10 check value of ASCII digits `body` (weights 3, 1, … from the right).
fn gs1_check_value(body: &str) -> u32 {
    let sum: u32 = body
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    (10 - sum % 10) % 10
}

/// Whether `value` is valid data for `ai` (GS1 General Specifications, section 3):
/// fixed-length numeric AIs need exactly their length, identification keys a valid
/// check digit, and every element a value.
fn gs1_element_valid(ai: &str, value: &str) -> bool {
    // A key with its check digit, and what may follow it.
    let keyed = |key: usize, max: usize| {
        (key..=max).contains(&value.len()) && value.get(..key).is_some_and(gs1_check_digit)
    };
    match ai {
        // SSCC, GTIN, GLN, GSIN and GSRN: the whole value is the key.
        "00" | "8017" | "8018" => keyed(18, 18),
        "01" | "02" | "03" => keyed(14, 14),
        "402" => keyed(17, 17),
        "410" | "411" | "412" | "413" | "414" | "415" | "416" | "417" => keyed(13, 13),
        // GDTI and GCN: a 13-digit key and an optional serial component.
        "253" => keyed(13, 30),
        "255" => keyed(13, 25) && digits(value),
        // GRAI: a zero, the 13-digit key and an optional serial component.
        "8003" => keyed(14, 30) && value.starts_with('0'),
        // ITIP: a GTIN and four piece digits.
        "8006" => value.len() == 18 && keyed(14, 18) && digits(value),
        _ => match predefined_length(ai.as_bytes()) {
            Some(length) => value.len() == length && digits(value),
            None => !value.is_empty(),
        },
    }
}

fn gs1_elements(text: &str) -> Option<Content> {
    let bytes = text.as_bytes();
    let mut content = Content::new(ContentKind::Gs1);
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == 0x1d {
            at += 1;
            continue;
        }
        let length = ai_length(&bytes[at..])?;
        let ai = &text[at..at + length];
        at += length;
        let end = match predefined_length(ai.as_bytes()) {
            Some(n) if at + n <= bytes.len() => at + n,
            Some(_) => return None,
            None => bytes[at..]
                .iter()
                .position(|&b| b == 0x1d)
                .map_or(bytes.len(), |p| at + p),
        };
        content.push_element(ai, text.get(at..end)?)?;
        at = end;
    }
    content.nonempty()
}

/// Human-readable form `(01)09506000134352(17)201225(10)ABC123`.
fn gs1_bracketed(text: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Gs1);
    let mut rest = text;
    while !rest.is_empty() {
        let inner = rest.strip_prefix('(')?;
        let close = inner.find(')')?;
        let after = &inner[close + 1..];
        let end = after.find('(').unwrap_or(after.len());
        content.push_element(&inner[..close], &after[..end])?;
        rest = &after[end..];
    }
    content.nonempty()
}

/// Primary-key AIs that can start a GS1 Digital Link path.
const DIGITAL_LINK_KEYS: [&str; 14] = [
    "00", "01", "253", "255", "401", "402", "414", "417", "8003", "8004", "8006", "8010", "8013",
    "8017",
];

/// GS1 Digital Link URI: a primary key AI and its value as path segments,
/// followed by qualifier segments and attribute AIs as query parameters.
fn digital_link(url: &str) -> Option<Content> {
    // Split URI components before inspecting path segments: a fragment can
    // contain '?', and a query can contain '/'. Neither belongs to the path.
    let resource = url.split('#').next()?;
    let after_scheme = &resource[resource.find("://")? + 3..];
    let (hierarchy, query) = after_scheme.split_once('?').unwrap_or((after_scheme, ""));
    let (_, path) = hierarchy.split_once('/')?;
    let segments: Vec<&str> = path.split('/').collect();
    let start = segments
        .iter()
        .position(|s| DIGITAL_LINK_KEYS.contains(s))?;
    let mut content = Content::new(ContentKind::Gs1);
    let pairs = &segments[start..];
    if !pairs.len().is_multiple_of(2) {
        return None;
    }
    let mut elements = Vec::new();
    for pair in pairs.chunks(2) {
        elements.push((pair[0].to_string(), percent_decode(pair[1])));
    }
    for parameter in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = parameter.split_once('=').unwrap_or((parameter, ""));
        if ai_length(key.as_bytes()) == Some(key.len()) {
            elements.push((key.to_string(), query_decode(value)));
        }
    }
    for (ai, mut value) in elements {
        // GS1 Digital Link accepts GTIN-8, GTIN-12 and GTIN-13 as the GTIN key and
        // reports them as GTIN-14.
        if ai == "01" && matches!(value.len(), 8 | 12 | 13) {
            value = format!("{value:0>14}");
        }
        content.push_element(&ai, &value)?;
    }
    content.push("url", url);
    Some(content)
}

// ---------------------------------------------------------------- URIs

/// Decode `%XX` escapes; `+` stays literal (outside query strings).
fn percent_decode(text: &str) -> String {
    let mut rest = text.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    let hex = |b: u8| char::from(b).to_digit(16);
    while let Some((&byte, after)) = rest.split_first() {
        if let (b'%', [high, low, after @ ..]) = (byte, after)
            && let (Some(high), Some(low)) = (hex(*high), hex(*low))
        {
            out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
            rest = after;
        } else {
            out.push(byte);
            rest = after;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decode a query-string value, where `+` encodes a space.
fn query_decode(text: &str) -> String {
    percent_decode(&text.replace('+', " "))
}

/// Whether `text` starts with `http://` or `https://`, in any case.
fn has_web_scheme(text: &str) -> bool {
    let upper = text.get(..8).unwrap_or(text).to_ascii_uppercase();
    upper.starts_with("HTTP://") || upper.starts_with("HTTPS://")
}

/// A web address with an `http`/`https` scheme (or a GS1 Digital Link), or one
/// that starts with `www.` and a valid host name. Without a scheme, names such as
/// `example.com` stay plain text: they cannot be told apart from ordinary text.
fn web_url(text: &str) -> Option<Content> {
    let text = text.trim();
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if has_web_scheme(text) {
        // The authority after `//` must name a host: `https://` alone is not an address.
        let authority = text[text.find("//")? + 2..]
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        if host.is_empty() || host.starts_with(':') {
            return None;
        }
        return Some(digital_link(text).unwrap_or_else(|| single(ContentKind::Url, "url", text)));
    }
    (text
        .get(..4)
        .is_some_and(|www| www.eq_ignore_ascii_case("www."))
        && domain_name(host_name(text), 3))
    .then(|| single(ContentKind::Url, "url", text))
}

/// The host name of a web address without a scheme: up to its port, path, query
/// or fragment.
fn host_name(text: &str) -> &str {
    text.split(['/', '?', '#', ':']).next().unwrap_or(text)
}

/// A DNS host name with at least `labels` labels and an alphabetic top-level
/// domain of two or more letters.
fn domain_name(host: &str, labels: usize) -> bool {
    host.split('.').count() >= labels
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && host
            .rsplit('.')
            .next()
            .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// Bookmark of a web address behind its title. A bookmarked GS1 Digital Link stays
/// GS1 content, without the title.
fn bookmark(url: &str, title: &str) -> Option<Content> {
    Some(titled(web_url(url)?, title, true))
}

/// `content` with a nonempty `title` before or after its URL.
fn titled(mut content: Content, title: &str, title_first: bool) -> Content {
    if content.kind == ContentKind::Url {
        let at = if title_first { 0 } else { content.fields.len() };
        content.insert(at, "title", title.trim());
    }
    content
}

/// `URLTO:title:url`; an `http(s)` address may follow without a title. The title
/// ends at the colon before an `http(s)` address, so it may contain colons itself;
/// before a `www.` address it ends at the first colon.
fn urlto(rest: &str) -> Option<Content> {
    if has_web_scheme(rest) {
        return bookmark(rest, "");
    }
    let scheme = rest
        .char_indices()
        .find(|&(i, c)| c == ':' && has_web_scheme(&rest[i + 1..]))
        .map(|(i, _)| i);
    match scheme.or_else(|| rest.find(':')) {
        Some(colon) => bookmark(&rest[colon + 1..], &rest[..colon]),
        None => bookmark(rest, ""),
    }
}

/// `MEBKM:TITLE:…;URL:…;;`. The `URL` field names a web address, so a host name
/// such as `example.com` is one here even without a scheme or `www.`.
fn mebkm(rest: &str) -> Option<Content> {
    let (mut title, mut url, mut title_first) = (String::new(), String::new(), false);
    for (key, value) in semicolon_pairs(rest) {
        match key.as_str() {
            "TITLE" => {
                title_first = url.is_empty();
                title = value;
            }
            "URL" => url = value,
            _ => {}
        }
    }
    // Without a scheme, a host name with at least two labels.
    let url = url.trim();
    let bare = (!has_web_scheme(url)
        && domain_name(host_name(url), 2)
        && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| single(ContentKind::Url, "url", url));
    Some(titled(bare.or_else(|| web_url(url))?, &title, title_first))
}

/// Text that is exactly one e-mail address, such as `name@example.com`.
fn email_address(text: &str) -> Option<Content> {
    let text = text.trim();
    let (local, domain) = text.split_once('@')?;
    let local_valid = (1..=64).contains(&local.len())
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(&b));
    (local_valid && domain_name(domain, 2)).then(|| single(ContentKind::Email, "to", text))
}

/// `SMTP:to:subject:body`.
fn smtp(rest: &str) -> Option<Content> {
    let mut parts = rest.splitn(3, ':');
    let to = parts.next()?.trim();
    email_address(to)?;
    let mut content = single(ContentKind::Email, "to", to);
    content.push("subject", parts.next().unwrap_or(""));
    content.push("body", parts.next().unwrap_or(""));
    Some(content)
}

fn mailto(rest: &str) -> Option<Content> {
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut content = Content::new(ContentKind::Email);
    for address in to.split(',') {
        content.push("to", percent_decode(address.trim()));
    }
    let same = ["cc", "bcc", "subject", "body"].map(|name| (name, name));
    content.push_query(query, &same);
    content.nonempty()
}

/// `KEY:value;` pairs with backslash escapes, as in `MECARD:`, `MATMSG:` and `WIFI:`.
fn semicolon_pairs(rest: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut chars = rest.chars().peekable();
    loop {
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == ':' || c == ';' {
                break;
            }
            key.push(c);
            chars.next();
        }
        if chars.next() != Some(':') {
            if chars.peek().is_none() {
                break;
            }
            continue;
        }
        let mut value = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        value.push(next);
                    }
                }
                ';' => break,
                _ => value.push(c),
            }
        }
        pairs.push((key.trim().to_ascii_uppercase(), value));
        if chars.peek().is_none() {
            break;
        }
    }
    pairs
}

fn matmsg(rest: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Email);
    for (key, value) in semicolon_pairs(rest) {
        match key.as_str() {
            "TO" => content.push("to", value),
            "SUB" => content.push("subject", value),
            "BODY" => content.push("body", value),
            _ => {}
        }
    }
    content.nonempty()
}

fn smsto(rest: &str) -> Option<Content> {
    let (number, message) = rest.split_once(':').unwrap_or((rest, ""));
    let mut content = Content::new(ContentKind::Sms);
    content.push("number", number.trim());
    content.push("message", message);
    content.nonempty()
}

fn sms_uri(rest: &str) -> Option<Content> {
    let (number, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut content = Content::new(ContentKind::Sms);
    for number in number.split(',') {
        content.push("number", percent_decode(number.trim()));
    }
    content.push_query(query, &[("subject", "subject"), ("body", "message")]);
    content.nonempty()
}

fn geo(rest: &str) -> Option<Content> {
    let (coordinates, query) = rest.split_once('?').unwrap_or((rest, ""));
    let coordinates = coordinates.split(';').next().unwrap_or_default();
    let mut parts = coordinates.split(',');
    let latitude: f64 = parts.next()?.trim().parse().ok()?;
    let longitude: f64 = parts.next()?.trim().parse().ok()?;
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return None;
    }
    let mut content = Content::new(ContentKind::Geo);
    let mut values = coordinates.split(',').map(str::trim);
    content.push("latitude", values.next().unwrap_or_default());
    content.push("longitude", values.next().unwrap_or_default());
    if let Some(altitude) = values.next().filter(|a| a.parse::<f64>().is_ok()) {
        content.push("altitude", altitude);
    }
    content.push_query(query, &[("q", "query")]);
    Some(content)
}

fn wifi(rest: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Wifi);
    let mut pairs = semicolon_pairs(rest);
    for (key, value) in &mut pairs {
        if key == "H" {
            value.make_ascii_lowercase();
        }
    }
    let value = |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    value("S")?;
    for (key, name) in [
        ("S", "ssid"),
        ("T", "security"),
        ("P", "password"),
        ("H", "hidden"),
        ("E", "eapMethod"),
        ("PH2", "phase2Method"),
        ("A", "anonymousIdentity"),
        ("I", "identity"),
    ] {
        content.push(name, value(key).unwrap_or_default());
    }
    Some(content)
}

// ---------------------------------------------------------------- contacts

/// The field of a vCard or MECARD property.
fn contact_field(property: &str) -> Option<&'static str> {
    Some(match property {
        "FN" => "name",
        "ORG" => "organization",
        "TITLE" => "title",
        "TEL" | "TEL-AV" => "phone",
        "EMAIL" => "email",
        "ADR" => "address",
        "URL" => "url",
        "NOTE" => "note",
        "BDAY" => "birthday",
        "NICKNAME" => "nickname",
        _ => return None,
    })
}

fn mecard(rest: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Contact);
    for (key, value) in semicolon_pairs(rest) {
        if key == "N" {
            // MECARD names are "Last,First".
            let (last, first) = value.split_once(',').unwrap_or((&value, ""));
            content.push("name", joined([first, last], " "));
        } else if let Some(field) = contact_field(&key) {
            content.push(field, value);
        }
    }
    content.nonempty()
}

/// `BIZCARD:N:first;X:last;T:title;C:company;A:address;B:phone;M:mobile;F:fax;E:email;;`
fn bizcard(rest: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Contact);
    let (mut first, mut last, mut name_at) = (String::new(), String::new(), None);
    for (key, value) in semicolon_pairs(rest) {
        let name = match key.as_str() {
            "N" | "X" => {
                name_at.get_or_insert(content.fields.len());
                if key == "N" {
                    first = value;
                } else {
                    last = value;
                }
                continue;
            }
            "T" => "title",
            "C" => "organization",
            "A" => "address",
            "B" | "M" | "F" => "phone",
            "E" => "email",
            _ => continue,
        };
        content.push(name, value);
    }
    if let Some(at) = name_at {
        content.insert(at, "name", joined([first.as_str(), &last], " "));
    }
    content.nonempty()
}

/// Unfolded `NAME;PARAMS:value` lines of a vCard or iCalendar object.
fn content_lines(text: &str) -> Vec<(String, String)> {
    let mut unfolded: Vec<String> = Vec::new();
    for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
        if let Some(continued) = line.strip_prefix([' ', '\t'])
            && let Some(last) = unfolded.last_mut()
        {
            last.push_str(continued);
        } else {
            unfolded.push(line.to_string());
        }
    }
    unfolded
        .into_iter()
        .filter_map(|line| {
            let (head, value) = line.split_once(':')?;
            let name = head
                .split(';')
                .next()?
                .rsplit('.')
                .next()?
                .to_ascii_uppercase();
            Some((name, unescape_text(value)))
        })
        .collect()
}

fn unescape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn vcard(text: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Contact);
    let lines = content_lines(text);
    let has_full_name = lines
        .iter()
        .any(|(name, v)| name == "FN" && !v.trim().is_empty());
    for (name, mut value) in lines {
        let mut field = contact_field(&name);
        match name.as_str() {
            "N" if !has_full_name => {
                // Family;Given;Additional;Prefix;Suffix
                let parts: Vec<&str> = value.split(';').collect();
                let ordered = [3, 1, 2, 0, 4].iter();
                let ordered = ordered.filter_map(|&part| parts.get(part).copied());
                (field, value) = (Some("name"), joined(ordered, " "));
            }
            // PO box;extended;street;locality;region;postal code;country
            "ADR" => value = joined(value.split(';'), ", "),
            "ORG" => value = value.replace(';', ", ").trim_end_matches(", ").into(),
            _ => {}
        }
        if let Some(field) = field {
            content.push(field, value);
        }
    }
    content.nonempty()
}

fn vevent(text: &str) -> Option<Content> {
    let mut content = Content::new(ContentKind::Calendar);
    let mut inside = false;
    for (name, value) in content_lines(text) {
        match name.as_str() {
            "BEGIN" if value.eq_ignore_ascii_case("VEVENT") => inside = true,
            "END" if value.eq_ignore_ascii_case("VEVENT") => break,
            _ if !inside => {}
            "SUMMARY" => content.push("summary", value),
            "DTSTART" => content.push("start", value),
            "DTEND" => content.push("end", value),
            "DURATION" => content.push("duration", value),
            "LOCATION" => content.push("location", value),
            "DESCRIPTION" => content.push("description", value),
            "ORGANIZER" => content.push("organizer", value.trim_start_matches("mailto:")),
            "URL" => content.push("url", value),
            _ => {}
        }
    }
    content.nonempty()
}

// ---------------------------------------------------------------- payments

/// Swiss QR-bill (Swiss Implementation Guidelines QR-bill, version 2.x,
/// data version `0200`). Requires the header, a Swiss or Liechtenstein IBAN,
/// the creditor's name and country, a CHF or EUR currency, a well-formed
/// amount if present, a reference matching its type and the `EPD` trailer.
/// The combined address type `K` of older bills is still read.
fn swiss_qr_bill(lines: &[&str]) -> Option<Content> {
    if lines.len() < 31 || lines[1] != "0200" || lines[2] != "1" || lines[30] != "EPD" {
        return None;
    }
    let iban = lines[3].replace(' ', "");
    if iban.len() != 21 || !iban_valid(&iban) || !(iban.starts_with("CH") || iban.starts_with("LI"))
    {
        return None;
    }
    let creditor = &lines[4..11];
    let address_valid = match creditor[0] {
        // Structured: postal code and town are mandatory.
        "S" => !creditor[4].trim().is_empty() && !creditor[5].trim().is_empty(),
        // Combined: both are part of the second address line.
        "K" => creditor[4].is_empty() && creditor[5].is_empty(),
        _ => false,
    };
    if !address_valid || creditor[1].trim().is_empty() || !is_country_code(creditor[6]) {
        return None;
    }
    let amount = lines[18];
    if !matches!(lines[19], "CHF" | "EUR") || !(amount.is_empty() || is_decimal_amount(amount)) {
        return None;
    }
    let reference = lines[28].replace(' ', "");
    let reference_valid = match lines[27] {
        "QRR" => qr_reference_valid(&reference),
        "SCOR" => creditor_reference_valid(&reference),
        "NON" => reference.is_empty(),
        _ => false,
    };
    if !reference_valid {
        return None;
    }
    let mut content = Content::new(ContentKind::SwissQrBill);
    content.push("iban", iban);
    push_swiss_party(&mut content, "creditor", creditor);
    content.push("amount", amount);
    content.push("currency", lines[19]);
    push_swiss_party(&mut content, "debtor", &lines[20..27]);
    content.push("referenceType", lines[27]);
    content.push("reference", reference);
    content.push("message", lines[29]);
    if let Some(billing) = lines.get(31) {
        content.push("billingInformation", *billing);
    }
    for alternative in lines.iter().skip(32).take(2) {
        content.push("alternativeScheme", *alternative);
    }
    Some(content)
}

/// Address type, name, street or first address line, building number or second
/// address line, postal code, town, country. Pushes the name, the address as
/// one line, for structured (`S`) addresses also its parts, and the country.
fn push_swiss_party(content: &mut Content, party: &str, lines: &[&str]) {
    let mut push = |part: &str, value: &str| content.push(&format!("{party}{part}"), value.trim());
    let structured = lines[0] == "S";
    let address = if structured {
        let [street, town] = [&lines[2..4], &lines[4..6]].map(|line| joined(line.to_vec(), " "));
        joined([street.as_str(), &town], ", ")
    } else {
        joined(lines[2..4].to_vec(), ", ")
    };
    push("Name", lines[1]);
    push("Address", &address);
    if structured {
        push("Street", lines[2]);
        push("BuildingNumber", lines[3]);
        push("PostalCode", lines[4]);
        push("Town", lines[5]);
    }
    push("Country", lines[6]);
}

/// A payment amount: one to nine digits, optionally a dot and one or two more.
fn is_decimal_amount(amount: &str) -> bool {
    let (units, cents) = amount.split_once('.').unwrap_or((amount, "0"));
    (1..=9).contains(&units.len())
        && (1..=2).contains(&cents.len())
        && digits(units)
        && digits(cents)
}

/// Swiss QR reference: 27 digits, the last a recursive mod-10 check digit.
fn qr_reference_valid(reference: &str) -> bool {
    const TABLE: [u8; 10] = [0, 9, 4, 6, 8, 2, 7, 1, 3, 5];
    if reference.len() != 27 || !digits(reference) {
        return false;
    }
    let (data, check) = reference.as_bytes().split_at(26);
    let carry = data
        .iter()
        .fold(0, |carry, b| TABLE[usize::from((carry + (b - b'0')) % 10)]);
    check[0] - b'0' == (10 - carry) % 10
}

/// ISO 11649 creditor reference: `RF`, two check digits and up to 21 letters or
/// digits, with the ISO 13616 mod-97 check.
fn creditor_reference_valid(reference: &str) -> bool {
    (5..=25).contains(&reference.len())
        && reference.starts_with("RF")
        && reference.bytes().all(|b| b.is_ascii_alphanumeric())
        && mod97(&reference.to_ascii_uppercase()) == 1
}

/// EPC069-12 SEPA credit transfer QR code. Requires the header, the
/// identification `SCT`, the beneficiary's name, a valid IBAN and, if present,
/// an amount in euros.
fn epc_payment(lines: &[&str]) -> Option<Content> {
    if lines.len() < 7
        || !matches!(lines[1], "001" | "002")
        || !matches!(lines[2], "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8")
        || lines[3] != "SCT"
        || lines[5].trim().is_empty()
    {
        return None;
    }
    let iban = lines[6].replace(' ', "");
    if !iban_valid(&iban) {
        return None;
    }
    let mut content = Content::new(ContentKind::EpcPayment);
    content.push("bic", lines[4]);
    content.push("creditorName", lines[5]);
    content.push("iban", iban);
    if let Some(amount) = lines.get(7).filter(|a| !a.is_empty()) {
        let value = amount.strip_prefix("EUR")?;
        if !is_decimal_amount(value) || !value.bytes().any(|b| matches!(b, b'1'..=b'9')) {
            return None;
        }
        content.push("currency", "EUR");
        content.push("amount", value);
    }
    for (index, name) in [
        (8, "purposeCode"),
        (9, "reference"),
        (10, "message"),
        (11, "information"),
    ] {
        if let Some(value) = lines.get(index) {
            content.push(name, *value);
        }
    }
    Some(content)
}

/// Slovenian UPN QR payment order (ZBS, UPN QR technical standard): the marker,
/// eighteen payer, payment and recipient lines and the control sum, which is
/// the length of those nineteen lines including their line feeds. The amount
/// is eleven digits of euro cents; the recipient IBAN must be valid.
fn upn_qr(lines: &[&str]) -> Option<Content> {
    if lines.len() < 20 {
        return None;
    }
    let length: usize = lines[..19].iter().map(|l| l.chars().count() + 1).sum();
    let control = lines[19];
    if control.len() != 3 || !digits(control) || control.parse() != Ok(length) {
        return None;
    }
    let iban = lines[14].replace(' ', "");
    let amount = lines[8];
    if !iban_valid(&iban) || amount.len() != 11 || !digits(amount) {
        return None;
    }
    let cents: u64 = amount.parse().ok()?;
    let mut content = Content::new(ContentKind::UpnQr);
    let payer = [
        "debtorIban",
        "deposit",
        "withdrawal",
        "debtorReference",
        "debtorName",
        "debtorStreet",
        "debtorTown",
    ];
    content.push_lines(&payer, &lines[1..8]);
    // Eleven zeros stand for an amount left blank.
    if cents > 0 {
        content.push("amount", format!("{}.{:02}", cents / 100, cents % 100));
        content.push("currency", "EUR");
    }
    let payment = ["paymentDate", "urgent", "purposeCode", "purpose", "dueDate"];
    content.push_lines(&payment, &lines[9..14]);
    content.push("iban", iban);
    let recipient = [
        "reference",
        "creditorName",
        "creditorStreet",
        "creditorTown",
    ];
    content.push_lines(&recipient, &lines[15..19]);
    Some(content)
}

/// ISO 13616 IBAN shape and mod-97 check.
fn iban_valid(iban: &str) -> bool {
    (15..=34).contains(&iban.len())
        && capitals_and_digits(iban)
        && iban.as_bytes()[..2].iter().all(u8::is_ascii_uppercase)
        && mod97(iban) == 1
}

/// The ISO 7064 mod-97 remainder of uppercase letters and digits with the first
/// four characters moved to the end.
fn mod97(value: &str) -> u32 {
    let rotated = value[4..].bytes().chain(value[..4].bytes());
    rotated.fold(0, |remainder, b| {
        if b.is_ascii_digit() {
            (remainder * 10 + u32::from(b - b'0')) % 97
        } else {
            (remainder * 100 + u32::from(b - b'A') + 10) % 97
        }
    })
}

// ---------------------------------------------------------------- HIBC

const HIBC_ALPHABET: &[u8; 43] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";

fn hibc_check(data: &[u8]) -> Option<u8> {
    let mut sum = 0usize;
    for b in data {
        sum += HIBC_ALPHABET.iter().position(|c| c == b)?;
    }
    Some(HIBC_ALPHABET[sum % 43])
}

/// Whether `text` is that of a health industry label.
pub(crate) fn is_hibc(text: &str) -> bool {
    text.starts_with('+') && hibc(text).is_some()
}

/// ANSI/HIBC 2.6 supplier labeling: primary data (labeler, product, unit of
/// measure), secondary data (quantity, expiry, lot or serial) or both
/// concatenated with `/`, each optionally followed by `/`-separated
/// supplemental data. The final character is the mod-43 check character; a
/// separate secondary symbol has a link character before it.
fn hibc(text: &str) -> Option<Content> {
    let bytes = text.as_bytes();
    if bytes.len() < 4 || hibc_check(&bytes[..bytes.len() - 1])? != bytes[bytes.len() - 1] {
        return None;
    }
    let body = &text[1..text.len() - 1];
    let mut content = Content::new(ContentKind::Hibc);
    let julian = hibc_julian_secondary(text);
    if body.starts_with('$') || julian {
        // The link character may itself be `/`, so it is removed first.
        let (data, link) = body.split_at(body.len().checked_sub(1)?);
        let (secondary, supplemental) = data.split_once('/').unwrap_or((data, ""));
        hibc_secondary(&mut content, secondary)?;
        hibc_supplemental(&mut content, supplemental);
        content.push("link", link);
        return Some(content);
    }
    let mut parts = body.splitn(3, '/');
    let primary = parts.next()?;
    // Labeler (four characters, the first a letter), product (1 to 18) and the
    // unit of measure digit.
    if !(6..=23).contains(&primary.len())
        || !capitals_and_digits(primary)
        || !primary.as_bytes()[0].is_ascii_uppercase()
        || !primary.as_bytes()[primary.len() - 1].is_ascii_digit()
    {
        return None;
    }
    content.push("labelerId", &primary[..4]);
    content.push("productId", &primary[4..primary.len() - 1]);
    content.push("unitOfMeasure", &primary[primary.len() - 1..]);
    if let Some(secondary) = parts.next().filter(|s| !s.is_empty()) {
        hibc_secondary(&mut content, secondary)?;
    }
    hibc_supplemental(&mut content, parts.next().unwrap_or(""));
    Some(content)
}

/// Whether a symbol is a separate secondary in the Julian form without `$`:
/// `+`, a YYJJJ expiry, up to thirteen lot characters, link and check. It must
/// contain a letter, so that signed numbers such as phone numbers are not
/// mistaken for it.
fn hibc_julian_secondary(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() < 8 || !b[1..6].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let day = b[3..6]
        .iter()
        .fold(0u32, |day, d| day * 10 + u32::from(d - b'0'));
    let lot = text[6..text.len() - 2].split('/').next().unwrap_or("");
    (1..=366).contains(&day)
        && lot.len() <= 13
        && lot.bytes().all(|b| b.is_ascii_alphanumeric())
        && b.iter().any(u8::is_ascii_uppercase)
}

/// Secondary data: `$$` lot or `$$+` serial with quantity and expiry flags, `$` lot
/// or `$+` serial without them, or the Julian form without `$`: a YYJJJ expiry and
/// the lot.
fn hibc_secondary(content: &mut Content, data: &str) -> Option<()> {
    let Some(data) = data.strip_prefix('$') else {
        let (expiry, lot) = data
            .split_at_checked(5)
            .filter(|(expiry, _)| digits(expiry))
            .unwrap_or(("", data));
        push_hibc_expiry(content, expiry, "YYJJJ");
        content.push("lot", lot);
        return Some(());
    };
    let (flagged, data) = match data.strip_prefix('$') {
        Some(data) => (true, data),
        None => (false, data),
    };
    let (key, mut rest) = match data.strip_prefix('+') {
        Some(serial) => ("serial", serial),
        None => ("lot", data),
    };
    if flagged {
        // Quantity flags of labels printed before version 2.6.
        if let Some(b'8' | b'9') = rest.as_bytes().first() {
            let end = if rest.starts_with('8') { 3 } else { 6 };
            push_hibc_quantity(content, rest.get(1..end)?)?;
            rest = &rest[end..];
        }
        // Flag length (the month's first digit of MMYY is its own flag) and format.
        let (flag, format) = match rest.as_bytes().first() {
            Some(b'0' | b'1') => (0, "MMYY"),
            Some(b'2') => (1, "MMDDYY"),
            Some(b'3') => (1, "YYMMDD"),
            Some(b'4') => (1, "YYMMDDHH"),
            Some(b'5') => (1, "YYJJJ"),
            Some(b'6') => (1, "YYJJJHH"),
            Some(b'7') => (1, ""),
            _ => (0, ""),
        };
        let end = flag + format.len();
        let expiry = rest.get(flag..end).filter(|expiry| digits(expiry))?;
        push_hibc_expiry(content, expiry, format);
        rest = &rest[end..];
    }
    content.push(key, rest);
    Some(())
}

/// Supplemental data: `/`-separated values, each after a data identifier. A
/// value with another identifier or an unexpected form is kept whole.
fn hibc_supplemental(content: &mut Content, data: &str) {
    for item in data.split('/') {
        let day = |identifier: &str| {
            item.strip_prefix(identifier)
                .filter(|day| day.len() == 8 && digits(day))
        };
        if let Some(value) = day("16D") {
            content.push("manufactureDate", value);
        } else if let Some(value) = day("14D") {
            push_hibc_expiry(content, value, "YYYYMMDD");
        } else if let Some(value) = item.strip_prefix('Q')
            && (1..=5).contains(&value.len())
            && digits(value)
        {
            push_hibc_quantity(content, value);
        } else if let Some(value) = item.strip_prefix('S').filter(|v| !v.is_empty()) {
            content.push("serial", value);
        } else {
            content.push("supplemental", item);
        }
    }
}

/// The expiry as encoded, followed by its layout.
fn push_hibc_expiry(content: &mut Content, expiry: &str, format: &str) {
    if !expiry.is_empty() {
        content.push("expiry", expiry);
        content.push("expiryFormat", format);
    }
}

/// A quantity without leading zeros; `None` unless all digits.
fn push_hibc_quantity(content: &mut Content, quantity: &str) -> Option<()> {
    if !digits(quantity) {
        return None;
    }
    let trimmed = quantity.trim_start_matches('0');
    content.push("quantity", if trimmed.is_empty() { "0" } else { trimmed });
    Some(())
}

// ---------------------------------------------------------------- ISBN

/// An ISBN as its 13 barcode digits or written out: digits separated by single
/// hyphens or spaces, after `ISBN`, `ISBN-13:`/`ISBN13:` or `ISBN-10:`/`ISBN10:`
/// (each with or without the colon), or as `urn:isbn:`. Only a labelled number may
/// use the 10-digit form; a bare 10-digit number is too often something else. A
/// label that names the length needs that many digits. 979-0 numbers are printed
/// music (ISMN), not books.
fn isbn(text: &str) -> Option<Content> {
    let text = text.trim();
    let label = text.get(..9).unwrap_or(text).to_ascii_uppercase();
    // The written number, whether it is labelled, and the length its label names.
    let (number, labelled, length) = if label.starts_with("URN:ISBN:") {
        (&text[9..], true, None::<usize>)
    } else if label.starts_with("ISBN") {
        let rest = &text[4..];
        let named = rest.strip_prefix('-').unwrap_or(rest);
        let (rest, length) = match named.get(..2) {
            // `ISBN13 978…` and `ISBN-13 978…`; `ISBN 13…` stays a number.
            Some(length @ ("13" | "10"))
                if named.len() < rest.len() || named[2..].starts_with([':', ' ']) =>
            {
                (&named[2..], length.parse().ok())
            }
            _ => (rest, None),
        };
        (
            rest.strip_prefix(':').unwrap_or(rest).trim_start(),
            true,
            length,
        )
    } else {
        (text, false, None)
    };
    let digits = isbn_characters(number)?;
    if length.is_some_and(|length| digits.len() != length) {
        return None;
    }
    let isbn13 = match digits.len() {
        13 => String::from_utf8(digits).ok()?,
        10 if labelled && isbn10_check(&digits[..9]) == char::from(digits[9]) => {
            let mut isbn13 = String::from("978");
            isbn13.extend(digits[..9].iter().map(|&d| char::from(d)));
            isbn13.push(check_char(gs1_check_value(&isbn13)));
            isbn13
        }
        _ => return None,
    };
    let book =
        isbn13.starts_with("978") || (isbn13.starts_with("979") && !isbn13.starts_with("9790"));
    if !book || !gs1_check_digit(&isbn13) {
        return None;
    }
    let mut content = single(ContentKind::Isbn, "isbn13", &isbn13);
    if isbn13.starts_with("978") {
        let nine = &isbn13.as_bytes()[3..12];
        content.push(
            "isbn10",
            format!("{}{}", &isbn13[3..12], isbn10_check(nine)),
        );
    }
    Some(content)
}

/// Digits of a written ISBN, with an `X` allowed as its last character and single
/// hyphens or spaces between characters.
fn isbn_characters(number: &str) -> Option<Vec<u8>> {
    let bytes = number.as_bytes();
    let mut digits = Vec::with_capacity(13);
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'0'..=b'9' => digits.push(b),
            b'X' | b'x' if i + 1 == bytes.len() => digits.push(b'X'),
            b'-' | b' ' if i > 0 && i + 1 < bytes.len() && bytes[i - 1].is_ascii_alphanumeric() => {
            }
            _ => return None,
        }
    }
    Some(digits)
}

/// ISBN-10 check character of nine digits (mod 11, `X` for ten).
fn isbn10_check(nine: &[u8]) -> char {
    let sum: u32 = nine
        .iter()
        .zip((2..=10).rev())
        .map(|(&d, weight)| u32::from(d - b'0') * weight)
        .sum();
    match (11 - sum % 11) % 11 {
        10 => 'X',
        n => check_char(n),
    }
}

/// The digit character of a check value below ten.
fn check_char(value: u32) -> char {
    char::from_digit(value, 10).expect("check values are reduced below ten")
}

// ---------------------------------------------------------------- VIN

/// Position weights of the VIN check digit.
const VIN_WEIGHTS: [u32; 17] = [8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];

/// ISO 3779 VIN with the North American check digit (position 9). Code 39
/// labels sometimes prefix an `I` (import) that is not part of the VIN.
/// `modelYear`, `plant` and `serial` are positions 10, 11 and 12-17 as North
/// American VINs use them (49 CFR 565.15).
fn vin(text: &str) -> Option<Content> {
    let vin = match text.len() {
        17 => text,
        18 if text.starts_with('I') => &text[1..],
        _ => return None,
    };
    let mut sum = 0;
    for (b, weight) in vin.bytes().zip(VIN_WEIGHTS) {
        let value = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'A'..=b'H' => u32::from(b - b'A') + 1,
            b'J'..=b'N' => u32::from(b - b'J') + 1,
            b'P' => 7,
            b'R' => 9,
            b'S'..=b'Z' => u32::from(b - b'S') + 2,
            _ => return None,
        };
        sum += value * weight;
    }
    let check = match sum % 11 {
        10 => b'X',
        n => b'0' + u8::try_from(n).ok()?,
    };
    if vin.as_bytes()[8] != check
        || !vin.bytes().any(|b| b.is_ascii_digit())
        || !vin.bytes().any(|b| b.is_ascii_uppercase())
    {
        return None;
    }
    let fields = [
        ("vin", 0..17),
        ("wmi", 0..3),
        ("vds", 3..9),
        ("vis", 9..17),
        ("modelYear", 9..10),
        ("plant", 10..11),
        ("serial", 11..17),
    ];
    Some(Content::cut(ContentKind::Vin, vin, fields))
}

// ---------------------------------------------------------------- AAMVA

/// AAMVA DL/ID card design standard (PDF417 on North American licenses).
fn aamva(text: &str) -> Option<Content> {
    let header = text.find("ANSI ").or_else(|| text.find("AAMVA"))?;
    let after = &text[header + 5..];
    let iin = after.get(..6)?;
    let version = after.get(6..8)?;
    if !digits(iin) || !digits(version) {
        return None;
    }
    let mut content = Content::new(ContentKind::Aamva);
    content.push("issuerId", iin);
    content.push("version", version.parse::<u32>().ok()?.to_string());
    let mut document = false;
    for line in aamva_data(&after[8..]).split(['\n', '\r']) {
        let mut line = line.trim_start_matches('\u{1e}');
        // A subfile starts with its type directly before its first element.
        // Offsets in the header are unreliable in practice, so the type is
        // recognized at the start of a line; no element starts with `DL` or
        // `ID` followed by `D` or `Z`.
        if let Some(kind) = line.get(..2).filter(|k| matches!(*k, "DL" | "ID"))
            && line[2..].starts_with(['D', 'Z'])
        {
            if !document {
                document = true;
                content.push("documentType", kind);
            }
            line = &line[2..];
        }
        let Some(id) = line.get(..3) else { continue };
        if !id.bytes().all(|b| b.is_ascii_uppercase()) || !id.starts_with(['D', 'Z']) {
            continue;
        }
        let value = line[3..].trim();
        let name = match id {
            "DAQ" => "licenseNumber",
            "DCS" | "DAB" => "lastName",
            "DAC" | "DCT" => "firstName",
            "DAD" => "middleName",
            "DAA" => "fullName",
            "DBB" => "dateOfBirth",
            "DBA" => "expirationDate",
            "DBD" => "issueDate",
            "DBC" => "sex",
            "DAG" => "street",
            "DAH" => "street2",
            "DAI" => "city",
            "DAJ" => "state",
            "DAK" => "postalCode",
            "DCG" => "country",
            "DAU" => "height",
            "DAY" => "eyeColor",
            "DAZ" => "hairColor",
            "DCA" => "vehicleClass",
            "DCB" => "restrictions",
            "DCD" => "endorsements",
            "DCF" => "documentDiscriminator",
            "DDA" => "complianceType",
            _ => continue,
        };
        content.push(name, value);
    }
    content
        .get("licenseNumber")
        .or_else(|| content.get("lastName"))
        .is_some()
        .then_some(content)
}

/// The subfiles after the rest of an AAMVA header: further version and count
/// digits, then one designator (two-character type, four-digit offset and
/// four-digit length) per subfile.
fn aamva_data(header: &str) -> &str {
    let mut data = header.trim_start_matches(|c: char| c.is_ascii_digit());
    while let Some(designator) = data.as_bytes().get(..10)
        && designator[..2].iter().all(u8::is_ascii_uppercase)
        && designator[2..].iter().all(u8::is_ascii_digit)
    {
        data = &data[10..];
    }
    data
}

#[cfg(test)]
mod tests;
