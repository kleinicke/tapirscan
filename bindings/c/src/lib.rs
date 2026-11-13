//! Native ABI 8. Handles are registry IDs, never dereferenced pointers.
//! Caller-owned pointer ranges must be valid, correctly aligned and nonoverlapping.
//! Sizes and indices are `u64` on every target; values a 32-bit target cannot
//! address fail with `TAPIRSCAN_ERROR_ARGUMENT` instead of being truncated.
use std::{
    collections::HashMap,
    ffi::{CString, c_char},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, OnceLock},
};
use tapirscan_api::{
    Barcode, Content, ContentKind, EanAddOnPolicy, Format, Formats, Image, InspectionResult, Mode,
    ScanOptions, Scanner, ScannerOptions, UndecodedRegion,
};

const ABI_VERSION: u32 = 8;
const ARG: i32 = 1;
const HANDLE: i32 = 2;
const BUFFER: i32 = 3;
const PANIC: i32 = 4;
/// Length of an optional field that the reader did not report.
const ABSENT: u64 = u64::MAX;

const FIELD_TEXT: u32 = 0;
const FIELD_PAYLOAD_BYTES: u32 = 1;
const FIELD_EAN_ADD_ON: u32 = 2;
const FIELD_STRUCTURED_APPEND_ID: u32 = 3;
const FIELD_CODABAR_START_STOP: u32 = 4;

const CONTENT_FIELD_NAME: u32 = 0;
const CONTENT_FIELD_VALUE: u32 = 1;

/// Caller-owned, NUL-terminated UTF-8 diagnostic; long messages are truncated.
#[repr(C)]
pub struct ErrorC {
    pub message: [u8; 512],
}

struct Failure {
    code: i32,
    message: String,
}
impl From<i32> for Failure {
    fn from(code: i32) -> Self {
        Self {
            code,
            message: status_text(code).to_string_lossy().into_owned(),
        }
    }
}
impl From<tapirscan_api::Error> for Failure {
    fn from(error: tapirscan_api::Error) -> Self {
        let code = if matches!(error, tapirscan_api::Error::Engine(_)) {
            PANIC
        } else {
            ARG
        };
        Self {
            code,
            message: error.to_string(),
        }
    }
}
fn invalid(message: &str) -> Failure {
    Failure {
        code: ARG,
        message: message.into(),
    }
}
fn detailed(mut error: Option<&mut ErrorC>, f: impl FnOnce() -> Result<(), Failure>) -> i32 {
    if let Some(error) = error.as_deref_mut() {
        error.message.fill(0);
    }
    let failure = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => return 0,
        Ok(Err(failure)) => failure,
        Err(_) => Failure::from(PANIC),
    };
    if let Some(error) = error {
        let mut length = failure.message.len().min(error.message.len() - 1);
        while !failure.message.is_char_boundary(length) {
            length -= 1;
        }
        error.message[..length].copy_from_slice(&failure.message.as_bytes()[..length]);
    }
    failure.code
}
fn status_text(code: i32) -> &'static std::ffi::CStr {
    match code {
        0 => c"Success",
        ARG => c"Invalid scanner arguments or image parameters",
        HANDLE => c"Invalid scanner or result handle; it may already have been destroyed",
        BUFFER => c"Result buffer is too small",
        PANIC => c"Internal scanner failure",
        _ => c"Unknown scanner status",
    }
}

/// `tapirscan_scanner_options.parallel` values. The default is zero so that initializers
/// omitting the field keep the process default.
const PARALLEL_DEFAULT: u32 = 0;
const PARALLEL_OFF: u32 = 1;
const PARALLEL_ON: u32 = 2;
#[repr(C)]
pub struct ScannerOptionsC {
    pub mode: u32,
    pub formats: u64,
    pub ean_add_on_policy: u32,
    pub parallel: u32,
}
#[repr(C)]
pub struct ImageC {
    pub data: *const u8,
    pub length: u64,
    pub width: u64,
    pub height: u64,
    pub channels: u32,
    pub stride: u64,
}
#[repr(C)]
pub struct ScanOptionsC {
    pub formats: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PointC {
    pub x: f64,
    pub y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResultInfoC {
    pub barcode_count: u64,
    pub undecoded_count: u64,
    pub width: u64,
    pub height: u64,
    pub elapsed_ms: f64,
    pub mode: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BarcodeC {
    pub polygon: [PointC; 4],
    pub support: u64,
    pub format: u64,
    pub gs1: i32,
    pub reader_initialization: i32,
    pub structured_append_parity: i32,
    pub structured_append_index: u64,
    pub structured_append_count: u64,
    pub text_length: u64,
    pub payload_bytes_length: u64,
    pub ean_add_on_length: u64,
    pub structured_append_id_length: u64,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RegionC {
    pub polygon: [PointC; 4],
    pub format: u64,
}

/// `tapirscan_content_summary`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ContentSummaryC {
    pub kind: u32,
    pub field_count: u64,
}
/// `tapirscan_content_lengths`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ContentLengthsC {
    pub name_length: u64,
    pub value_length: u64,
}

struct Output {
    barcodes: Vec<Barcode>,
    report: Option<InspectionResult>,
    json: OnceLock<Vec<u8>>,
}

#[derive(Default)]
struct Registry {
    next: u64,
    scanners: HashMap<u64, Arc<Mutex<Scanner>>>,
    results: HashMap<u64, Arc<Output>>,
    contents: HashMap<u64, Arc<Content>>,
}
impl Registry {
    /// IDs are never reused, so stale handles cannot alias newer objects.
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}
static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
fn registry() -> Result<std::sync::MutexGuard<'static, Registry>, i32> {
    REGISTRY
        .get_or_init(|| Mutex::new(Registry::default()))
        .lock()
        .map_err(|_| PANIC)
}
fn boundary(f: impl FnOnce() -> Result<(), i32>) -> i32 {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => 0,
        Ok(Err(code)) => code,
        Err(_) => PANIC,
    }
}
fn output(id: u64) -> Result<Arc<Output>, i32> {
    registry()?.results.get(&id).cloned().ok_or(HANDLE)
}
fn index(value: u64) -> Result<usize, i32> {
    usize::try_from(value).map_err(|_| ARG)
}
fn polygon(points: &[[f64; 2]; 4]) -> [PointC; 4] {
    points.map(|[x, y]| PointC { x, y })
}
fn tristate(value: Option<bool>) -> i32 {
    value.map_or(-1, i32::from)
}
fn length(value: Option<usize>) -> u64 {
    value.map_or(ABSENT, |n| n as u64)
}
fn mode_from(value: u32) -> Result<Mode, i32> {
    match value {
        0 => Ok(Mode::Low),
        1 => Ok(Mode::Medium),
        2 => Ok(Mode::High),
        3 => Ok(Mode::VeryHigh),
        _ => Err(ARG),
    }
}
fn mode_id(mode: Mode) -> u32 {
    match mode {
        Mode::Low => 0,
        Mode::Medium => 1,
        Mode::High => 2,
        Mode::VeryHigh => 3,
    }
}

/// JSON is built only for JSON consumers; typed access never serializes.
impl Output {
    fn json(&self) -> &[u8] {
        self.json.get_or_init(|| {
            // Neither value contains non-finite floats or fallible custom serializers.
            let Some(report) = &self.report else {
                return serde_json::to_vec(&self.barcodes).expect("barcode serialization");
            };
            let mut raw = report
                .diagnostics
                .as_ref()
                .expect("inspection diagnostics")
                .raw
                .clone();
            raw["elapsedMs"] = serde_json::json!(report.elapsed.as_secs_f64() * 1000.0);
            serde_json::to_vec(&raw).expect("report serialization")
        })
    }
}

/// Native ABI version expected by this library.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_abi_version() -> u32 {
    ABI_VERSION
}

/// Static, NUL-terminated description of a status code.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_status_message(status: i32) -> *const c_char {
    status_text(status).as_ptr()
}

/// Static, NUL-terminated name of one format bit, or null for anything else.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_format_name(format: u64) -> *const c_char {
    static NAMES: OnceLock<Vec<(u64, CString)>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            Format::ALL
                .iter()
                .filter_map(|f| Some((*f as u64, CString::new(f.as_str()).ok()?)))
                .collect()
        })
        .iter()
        .find(|(bits, _)| *bits == format)
        .map_or(std::ptr::null(), |(_, name)| name.as_ptr())
}

/// Null options select Medium, Common formats and ignored EAN/UPC supplements.
/// # Safety
/// `options` must be null or readable; `out` must be null or writable for one `u64`.
/// `error` must be null or writable for one `ErrorC`, disjoint from other arguments.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_scanner_create(
    options: *const ScannerOptionsC,
    out: *mut u64,
    error: *mut ErrorC,
) -> i32 {
    detailed(unsafe { error.as_mut() }, || {
        if out.is_null() {
            return Err(invalid("output handle pointer is null"));
        }
        unsafe { *out = 0 };
        let options = match unsafe { options.as_ref() } {
            None => ScannerOptions::default(),
            Some(options) => ScannerOptions {
                mode: mode_from(options.mode).map_err(|_| invalid("unknown scanner mode"))?,
                formats: Formats::try_from(options.formats).map_err(Failure::from)?,
                ean_add_on_policy: match options.ean_add_on_policy {
                    0 => EanAddOnPolicy::Ignore,
                    1 => EanAddOnPolicy::Read,
                    2 => EanAddOnPolicy::Require,
                    _ => return Err(invalid("unknown EAN add-on policy")),
                },
                parallel: match options.parallel {
                    PARALLEL_DEFAULT => ScannerOptions::default().parallel,
                    PARALLEL_OFF => false,
                    PARALLEL_ON => true,
                    _ => return Err(invalid("unknown parallel setting")),
                },
            },
        };
        let mut r = registry()?;
        let id = r.id();
        r.scanners
            .insert(id, Arc::new(Mutex::new(Scanner::new(options))));
        unsafe { *out = id };
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_scanner_destroy(scanner: u64) -> i32 {
    boundary(|| {
        registry()?
            .scanners
            .remove(&scanner)
            .map(|_| ())
            .ok_or(HANDLE)
    })
}

/// Pixels are borrowed only until this synchronous call returns. Null scan
/// options, and zero fields within them, select the scanner defaults.
/// # Safety
/// `image` must be readable and its `data` readable for `length` bytes.
/// `options` must be null or readable; `out` must be null or writable for one `u64`.
/// `error` must be null or writable for one `ErrorC`, disjoint from other arguments.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_scan(
    scanner: u64,
    image: *const ImageC,
    options: *const ScanOptionsC,
    out: *mut u64,
    error: *mut ErrorC,
) -> i32 {
    unsafe { scan(scanner, image, options, out, error, false) }
}

/// Inspect an image, retaining timing and diagnostic evidence.
/// # Safety
/// Same pointer requirements as [`tapirscan_scan`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_inspect(
    scanner: u64,
    image: *const ImageC,
    options: *const ScanOptionsC,
    out: *mut u64,
    error: *mut ErrorC,
) -> i32 {
    unsafe { scan(scanner, image, options, out, error, true) }
}

/// Borrow the bytes the layout addresses. [`Image`] validation owns every
/// layout rule, so C callers get the same limits and messages as Rust.
/// # Safety
/// `image.data` must be readable for `image.length` bytes.
unsafe fn borrow_image(image: &ImageC) -> Result<Image<'_>, Failure> {
    if image.data.is_null() {
        return Err(invalid("pixel pointer is null"));
    }
    let channels = match image.channels {
        1 | 3 | 4 => image.channels as usize,
        _ => return Err(invalid("channels must be 1, 3 or 4")),
    };
    let (width, height) = (index(image.width)?, index(image.height)?);
    let row = width.saturating_mul(channels);
    let stride = match image.stride {
        0 => row,
        stride => index(stride)?,
    };
    // Saturation only matters for layouts that validation rejects anyway.
    let addressed = height
        .saturating_sub(1)
        .saturating_mul(stride)
        .saturating_add(row);
    let data =
        unsafe { std::slice::from_raw_parts(image.data, addressed.min(index(image.length)?)) };
    let pixels = match channels {
        1 => Image::gray(data, width, height),
        3 => Image::rgb(data, width, height),
        _ => Image::rgba(data, width, height),
    };
    Ok(pixels.with_stride(stride))
}

unsafe fn scan(
    scanner: u64,
    image: *const ImageC,
    options: *const ScanOptionsC,
    out: *mut u64,
    error: *mut ErrorC,
    inspect: bool,
) -> i32 {
    detailed(unsafe { error.as_mut() }, || {
        if out.is_null() {
            return Err(invalid("output handle pointer is null"));
        }
        unsafe { *out = 0 };
        let image = unsafe { image.as_ref() }.ok_or_else(|| invalid("image pointer is null"))?;
        let formats = match unsafe { options.as_ref() }.map_or(0, |o| o.formats) {
            0 => None,
            bits => Some(Formats::try_from(bits).map_err(Failure::from)?),
        };
        let pixels = unsafe { borrow_image(image) }?;
        let scanner = registry()?.scanners.get(&scanner).cloned().ok_or(HANDLE)?;
        let mut scanner = scanner.lock().map_err(|_| PANIC)?;
        let options = ScanOptions { formats };
        let (barcodes, report) = if inspect {
            let mut report = scanner
                .inspect_with_options(pixels, options)
                .map_err(Failure::from)?;
            (std::mem::take(&mut report.barcodes), Some(report))
        } else {
            (
                scanner
                    .scan_with_options(pixels, options)
                    .map_err(Failure::from)?
                    .barcodes,
                None,
            )
        };
        let mut r = registry()?;
        let id = r.id();
        r.results.insert(
            id,
            Arc::new(Output {
                barcodes,
                report,
                json: OnceLock::new(),
            }),
        );
        unsafe { *out = id };
        Ok(())
    })
}

/// # Safety
/// `out` must be null or writable and aligned for one `tapirscan_summary`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_info(result: u64, out: *mut ResultInfoC) -> i32 {
    boundary(|| {
        if out.is_null() {
            return Err(ARG);
        }
        unsafe { *out = ResultInfoC::default() };
        let output = output(result)?;
        let r = output.report.as_ref().ok_or(ARG)?;
        let info = ResultInfoC {
            barcode_count: output.barcodes.len() as u64,
            undecoded_count: r.undecoded.len() as u64,
            width: r.image_size[0] as u64,
            height: r.image_size[1] as u64,
            elapsed_ms: r.elapsed.as_secs_f64() * 1000.0,
            mode: mode_id(r.mode),
        };
        unsafe { *out = info };
        Ok(())
    })
}

/// Return the number of decoded barcodes for either operation.
/// # Safety
/// `out` must be null or writable and aligned for one u64.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_count(result: u64, out: *mut u64) -> i32 {
    boundary(|| {
        let out = unsafe { out.as_mut() }.ok_or(ARG)?;
        *out = output(result)?.barcodes.len() as u64;
        Ok(())
    })
}

fn barcode_c(b: &Barcode) -> BarcodeC {
    let append = b.structured_append.as_ref();
    BarcodeC {
        polygon: polygon(&b.polygon),
        support: b.support,
        format: b.format as u64,
        gs1: tristate(b.gs1),
        reader_initialization: tristate(b.reader_initialization),
        structured_append_parity: append.and_then(|a| a.parity).map_or(-1, i32::from),
        structured_append_index: append.map_or(0, |a| a.index as u64),
        structured_append_count: append.map_or(0, |a| a.count as u64),
        text_length: b.text.len() as u64,
        payload_bytes_length: length(b.payload_bytes.as_ref().map(Vec::len)),
        ean_add_on_length: length(b.ean_add_on.as_ref().map(String::len)),
        structured_append_id_length: length(append.and_then(|a| a.id.as_ref()).map(String::len)),
    }
}

/// # Safety
/// `out` must be null or writable and aligned for one `tapirscan_barcode`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_barcode(
    result: u64,
    position: u64,
    out: *mut BarcodeC,
) -> i32 {
    boundary(|| {
        if out.is_null() {
            return Err(ARG);
        }
        unsafe { *out = BarcodeC::default() };
        let output = output(result)?;
        let barcode = output.barcodes.get(index(position)?).ok_or(ARG)?;
        unsafe { *out = barcode_c(barcode) };
        Ok(())
    })
}

/// # Safety
/// `out` must be null or writable and aligned for one `tapirscan_region`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_undecoded(
    result: u64,
    position: u64,
    out: *mut RegionC,
) -> i32 {
    boundary(|| {
        if out.is_null() {
            return Err(ARG);
        }
        unsafe { *out = RegionC::default() };
        let output = output(result)?;
        let region: &UndecodedRegion = output
            .report
            .as_ref()
            .ok_or(ARG)?
            .undecoded
            .get(index(position)?)
            .ok_or(ARG)?;
        let region = RegionC {
            polygon: polygon(&region.polygon),
            format: region.format.map_or(0, |f| f as u64),
        };
        unsafe { *out = region };
        Ok(())
    })
}

unsafe fn copy_bytes(value: &[u8], out: *mut u8, capacity: u64) -> Result<(), i32> {
    if out.is_null() {
        return Err(ARG);
    }
    if capacity <= value.len() as u64 {
        return Err(BUFFER);
    }
    unsafe {
        std::ptr::copy_nonoverlapping(value.as_ptr(), out, value.len());
        *out.add(value.len()) = 0;
    }
    Ok(())
}

/// Copy one variable-length barcode field plus a NUL terminator. Embedded NUL
/// bytes are preserved; use the reported length. Absent fields are rejected.
/// # Safety
/// `out` must be null or writable for `capacity` bytes, without overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_copy(
    result: u64,
    position: u64,
    field: u32,
    out: *mut u8,
    capacity: u64,
) -> i32 {
    boundary(|| {
        let output = output(result)?;
        let b = output.barcodes.get(index(position)?).ok_or(ARG)?;
        let value: &[u8] = match field {
            FIELD_TEXT => b.text.as_bytes(),
            FIELD_PAYLOAD_BYTES => b.payload_bytes.as_deref().ok_or(ARG)?,
            FIELD_EAN_ADD_ON => b.ean_add_on.as_deref().ok_or(ARG)?.as_bytes(),
            FIELD_STRUCTURED_APPEND_ID => b
                .structured_append
                .as_ref()
                .and_then(|a| a.id.as_deref())
                .ok_or(ARG)?
                .as_bytes(),
            FIELD_CODABAR_START_STOP => b.codabar_start_stop.as_deref().ok_or(ARG)?.as_bytes(),
            _ => return Err(ARG),
        };
        unsafe { copy_bytes(value, out, capacity) }
    })
}

/// Return the JSON byte length (excluding NUL), serializing once on demand.
/// # Safety
/// `out` must be null or writable and aligned for one u64.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_json_length(result: u64, out: *mut u64) -> i32 {
    boundary(|| {
        let out = unsafe { out.as_mut() }.ok_or(ARG)?;
        *out = output(result)?.json().len() as u64;
        Ok(())
    })
}

/// UTF-8 schema-2 JSON plus a NUL terminator; capacity must exceed `json_length`.
/// # Safety
/// `out` must be null or writable for `capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_result_copy_json(
    result: u64,
    out: *mut u8,
    capacity: u64,
) -> i32 {
    boundary(|| {
        let output = output(result)?;
        unsafe { copy_bytes(output.json(), out, capacity) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_result_destroy(result: u64) -> i32 {
    boundary(|| {
        registry()?
            .results
            .remove(&result)
            .map(|_| ())
            .ok_or(HANDLE)
    })
}

/// Static, NUL-terminated name of a content kind, or null for an unknown value.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_content_kind_name(kind: u32) -> *const c_char {
    static NAMES: OnceLock<Vec<(u32, CString)>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            ContentKind::ALL
                .iter()
                .filter_map(|k| Some((*k as u32, CString::new(k.as_str()).ok()?)))
                .collect()
        })
        .iter()
        .find(|(value, _)| *value == kind)
        .map_or(std::ptr::null(), |(_, name)| name.as_ptr())
}

/// Parse decoded UTF-8 text into structured content. `gs1` is the barcode's
/// tri-state GS1 flag; only 1 selects GS1 element-string parsing. Text with no
/// recognized structure succeeds with `*out = 0`.
/// # Safety
/// `text` must be readable for `length` bytes (it may be null when `length` is 0);
/// `out` must be null or writable for one `u64`; `error` as for scanner creation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_parse_content(
    text: *const u8,
    length: u64,
    gs1: i32,
    out: *mut u64,
    error: *mut ErrorC,
) -> i32 {
    unsafe { parse(None, text, length, gs1, out, error) }
}

/// Like `tapirscan_parse_content`, for a read of `format` (one format bit):
/// the format settles text that is ambiguous alone, such as an ITF-14 GTIN or
/// a Deutsche Post Leitcode. An unknown format bit is `INVALID_ARGUMENT`.
/// # Safety
/// As for `tapirscan_parse_content`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_parse_barcode_content(
    format: u64,
    text: *const u8,
    length: u64,
    gs1: i32,
    out: *mut u64,
    error: *mut ErrorC,
) -> i32 {
    unsafe { parse(Some(format), text, length, gs1, out, error) }
}

unsafe fn parse(
    format: Option<u64>,
    text: *const u8,
    length: u64,
    gs1: i32,
    out: *mut u64,
    error: *mut ErrorC,
) -> i32 {
    detailed(unsafe { error.as_mut() }, || {
        if out.is_null() {
            return Err(invalid("output handle pointer is null"));
        }
        unsafe { *out = 0 };
        let format = match format {
            None => None,
            Some(bits) => Some(
                *Format::ALL
                    .iter()
                    .find(|f| **f as u64 == bits)
                    .ok_or_else(|| invalid("format is not one format bit"))?,
            ),
        };
        let bytes = match length {
            0 => &[][..],
            _ if text.is_null() => return Err(invalid("text pointer is null")),
            n => unsafe { std::slice::from_raw_parts(text, index(n)?) },
        };
        let text = std::str::from_utf8(bytes).map_err(|_| invalid("text is not valid UTF-8"))?;
        let parsed = match format {
            Some(format) => tapirscan_api::parse_barcode_content(format, text, gs1 == 1),
            None => tapirscan_api::parse_content(text, gs1 == 1),
        };
        if let Some(content) = parsed {
            let mut r = registry()?;
            let id = r.id();
            r.contents.insert(id, Arc::new(content));
            unsafe { *out = id };
        }
        Ok(())
    })
}

fn content(id: u64) -> Result<Arc<Content>, i32> {
    registry()?.contents.get(&id).cloned().ok_or(HANDLE)
}

/// Kind and field count of parsed content.
/// # Safety
/// `out` must be null or writable and aligned for one `tapirscan_content_summary`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_content_info(handle: u64, out: *mut ContentSummaryC) -> i32 {
    boundary(|| {
        let out = unsafe { out.as_mut() }.ok_or(ARG)?;
        *out = ContentSummaryC::default();
        let content = content(handle)?;
        *out = ContentSummaryC {
            kind: content.kind as u32,
            field_count: content.fields.len() as u64,
        };
        Ok(())
    })
}

/// Byte lengths of a field's name and value, excluding the NUL terminator.
/// # Safety
/// `out` must be null or writable and aligned for one `tapirscan_content_lengths`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_content_field(
    handle: u64,
    position: u64,
    out: *mut ContentLengthsC,
) -> i32 {
    boundary(|| {
        let out = unsafe { out.as_mut() }.ok_or(ARG)?;
        *out = ContentLengthsC::default();
        let content = content(handle)?;
        let field = content.fields.get(index(position)?).ok_or(ARG)?;
        *out = ContentLengthsC {
            name_length: field.name.len() as u64,
            value_length: field.value.len() as u64,
        };
        Ok(())
    })
}

/// Copy a field's name or value plus a NUL terminator.
/// # Safety
/// `out` must be null or writable for `capacity` bytes, without overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tapirscan_content_copy(
    handle: u64,
    position: u64,
    part: u32,
    out: *mut u8,
    capacity: u64,
) -> i32 {
    boundary(|| {
        let content = content(handle)?;
        let field = content.fields.get(index(position)?).ok_or(ARG)?;
        let value = match part {
            CONTENT_FIELD_NAME => &field.name,
            CONTENT_FIELD_VALUE => &field.value,
            _ => return Err(ARG),
        };
        unsafe { copy_bytes(value.as_bytes(), out, capacity) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_content_destroy(handle: u64) -> i32 {
    boundary(|| {
        registry()?
            .contents
            .remove(&handle)
            .map(|_| ())
            .ok_or(HANDLE)
    })
}

#[cfg(test)]
mod tests;
