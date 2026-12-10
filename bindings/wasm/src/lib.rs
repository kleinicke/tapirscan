//! Import-free raw WASM ABI over the public Tapirscan Rust API.

use std::{cell::RefCell, collections::HashMap};
use tapirscan::{
    Barcode, EanAddOnPolicy, Formats, Image, InspectionResult, Mode, RowInput, ScanOptions,
    Scanner, ScannerOptions,
};

const OK: i32 = 0;
const ARG: i32 = 1;
const HANDLE: i32 = 2;
const INTERNAL: i32 = 4;
const CAPACITY: i32 = 5;
const MAX_BYTES: usize = 1024 * 1024 * 1024;
const MAX_PIXELS: u64 = 256 * 1024 * 1024;
const MAX_SIDE: u32 = 65_535;
const MAX_SCANNERS: usize = 1_024;
const ABI_VERSION: u32 = 4;

const MODE_ID: u32 = if cfg!(feature = "mode-low") {
    0
} else if cfg!(feature = "mode-medium") {
    1
} else if cfg!(feature = "mode-high") {
    2
} else {
    3
};
const MODE: Mode = if cfg!(feature = "mode-low") {
    Mode::Low
} else if cfg!(feature = "mode-medium") {
    Mode::Medium
} else if cfg!(feature = "mode-high") {
    Mode::High
} else {
    Mode::VeryHigh
};
#[derive(Clone, Copy)]
struct ImageSpec {
    width: usize,
    height: usize,
    channels: usize,
    stride: usize,
}

struct Session {
    scanner: Scanner,
    input: Vec<u8>,
    output: Vec<u8>,
    image: Option<ImageSpec>,
    /// An image above the working size arriving in chunks of packed rows.
    rows: Option<RowInput>,
    row_bytes: usize,
}

#[derive(Default)]
struct Registry {
    next: u32,
    sessions: HashMap<u32, Session>,
}

impl Registry {
    fn id(&mut self) -> Result<u32, i32> {
        self.next = self.next.checked_add(1).ok_or(CAPACITY)?;
        if self.next == 0 {
            return Err(CAPACITY);
        }
        Ok(self.next)
    }
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

fn add_on_policy(value: u32) -> Result<EanAddOnPolicy, i32> {
    match value {
        0 => Ok(EanAddOnPolicy::Ignore),
        1 => Ok(EanAddOnPolicy::Read),
        2 => Ok(EanAddOnPolicy::Require),
        _ => Err(ARG),
    }
}

fn pointer(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.as_ptr() as usize).unwrap_or(0)
}

fn mutable_pointer(bytes: &mut [u8]) -> u32 {
    u32::try_from(bytes.as_mut_ptr() as usize).unwrap_or(0)
}

/// Raw WASM adapter ABI version.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_abi_version() -> u32 {
    ABI_VERSION
}

/// Compiled effort mode: low=0, medium=1, high=2, very-high=3.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_mode() -> u32 {
    MODE_ID
}

/// Experimental Turbo preset compiled into this asset; zero for stable modes.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_experimental_turbo() -> u32 {
    if MODE_ID != 0 {
        return 0;
    }
    match option_env!("TAPIRSCAN_TURBO_TIER") {
        Some("2") => 2,
        Some("4") => 4,
        Some("8") => 8,
        Some("16") => 16,
        _ => 0,
    }
}

/// Join the low and high halves of a 64-bit format mask; JavaScript passes plain numbers.
fn format_mask(low: u32, high: u32) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

/// Create a scanner. Returns zero for invalid configuration or capacity exhaustion.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_create(
    mode: u32,
    formats_low: u32,
    formats_high: u32,
    addon_policy: u32,
) -> u32 {
    if mode != MODE_ID {
        return 0;
    }
    let Ok(formats) = Formats::try_from(format_mask(formats_low, formats_high)) else {
        return 0;
    };
    let Ok(ean_add_on_policy) = add_on_policy(addon_policy) else {
        return 0;
    };
    REGISTRY.with_borrow_mut(|registry| {
        if registry.sessions.len() >= MAX_SCANNERS {
            return 0;
        }
        let Ok(id) = registry.id() else {
            return 0;
        };
        registry.sessions.insert(
            id,
            Session {
                scanner: Scanner::new(ScannerOptions {
                    mode: MODE,
                    formats,
                    ean_add_on_policy,
                    ..ScannerOptions::default()
                }),
                input: Vec::new(),
                rows: None,
                row_bytes: 0,
                output: Vec::new(),
                image: None,
            },
        );
        id
    })
}

/// Destroy a scanner and invalidate its input and output views.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_destroy(handle: u32) -> i32 {
    REGISTRY.with_borrow_mut(|registry| {
        if registry.sessions.remove(&handle).is_some() {
            OK
        } else {
            HANDLE
        }
    })
}

/// Allocate the validated pixel buffer. Its pointer is stable until the next prepare.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_prepare(
    handle: u32,
    width: u32,
    height: u32,
    channels: u32,
    stride: u32,
) -> i32 {
    if width < 3
        || height < 3
        || width.max(height) > MAX_SIDE
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || !matches!(channels, 1 | 3 | 4)
    {
        return ARG;
    }
    let Ok(row) = width.checked_mul(channels).ok_or(ARG) else {
        return ARG;
    };
    if stride < row {
        return ARG;
    }
    let Ok(length) = (height - 1)
        .checked_mul(stride)
        .and_then(|value| value.checked_add(row))
        .ok_or(ARG)
        .and_then(|value| usize::try_from(value).map_err(|_| ARG))
    else {
        return ARG;
    };
    if length > MAX_BYTES {
        return ARG;
    }
    REGISTRY.with_borrow_mut(|registry| {
        let Some(session) = registry.sessions.get_mut(&handle) else {
            return HANDLE;
        };
        session.input.resize(length, 0);
        session.rows = None;
        session.output.clear();
        session.image = Some(ImageSpec {
            width: width as usize,
            height: height as usize,
            channels: channels as usize,
            stride: stride as usize,
        });
        OK
    })
}

/// Start an image above the working size, delivered as chunks of packed rows.
///
/// The input buffer then holds `chunk_rows` rows: fill it, call
/// `tapirscan_push_rows`, repeat top to bottom, then scan. Only a chunk and the
/// reduced image are held, never the whole image. Images that fit the working
/// size are rejected; use `tapirscan_prepare` for them.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_prepare_rows(
    handle: u32,
    width: u32,
    height: u32,
    channels: u32,
    chunk_rows: u32,
) -> i32 {
    let (width, height, channels) = (width as usize, height as usize, channels as usize);
    let Ok(Some(rows)) = RowInput::new(width, height, channels) else {
        return ARG;
    };
    let row = width * channels;
    let Some(length) = row.checked_mul((chunk_rows as usize).min(height)) else {
        return ARG;
    };
    if chunk_rows == 0 || length > MAX_BYTES {
        return ARG;
    }
    REGISTRY.with_borrow_mut(|registry| {
        let Some(session) = registry.sessions.get_mut(&handle) else {
            return HANDLE;
        };
        // Reuse a same-sized chunk, but release excess whole-image capacity before
        // zero-filling, so shrinking copies nothing.
        session.input.clear();
        session.input.shrink_to(length);
        session.input.resize(length, 0);
        session.output.clear();
        session.image = None;
        session.rows = Some(rows);
        session.row_bytes = row;
        OK
    })
}

/// Add the first `count` rows of the input buffer to a row image.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_push_rows(handle: u32, count: u32) -> i32 {
    REGISTRY.with_borrow_mut(|registry| {
        let Some(session) = registry.sessions.get_mut(&handle) else {
            return HANDLE;
        };
        let Some(rows) = session.rows.as_mut() else {
            return ARG;
        };
        let Some(bytes) = (count as usize)
            .checked_mul(session.row_bytes)
            .filter(|&bytes| bytes <= session.input.len())
        else {
            return ARG;
        };
        match rows.push_rows(&session.input[..bytes]) {
            Ok(()) => OK,
            Err(_) => ARG,
        }
    })
}

/// Pointer to the prepared pixel buffer, or zero for an invalid/unprepared handle.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_input_ptr(handle: u32) -> u32 {
    REGISTRY.with_borrow_mut(|registry| {
        registry
            .sessions
            .get_mut(&handle)
            .filter(|session| session.image.is_some() || session.rows.is_some())
            .map_or(0, |session| mutable_pointer(&mut session.input))
    })
}

/// Exact writable byte length returned by prepare.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_input_len(handle: u32) -> u32 {
    REGISTRY.with_borrow(|registry| {
        registry
            .sessions
            .get(&handle)
            .filter(|session| session.image.is_some() || session.rows.is_some())
            .and_then(|session| u32::try_from(session.input.len()).ok())
            .unwrap_or(0)
    })
}

/// Scan flags: bit 1 requests the inspection report, bit 2 stops after the first accepted result; other bits are rejected. A zero format mask
/// (low and high halves) uses the scanner's configured selection; a nonzero mask overrides it for
/// this call.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_scan(
    handle: u32,
    flags: u32,
    formats_low: u32,
    formats_high: u32,
) -> i32 {
    if flags & !6 != 0 {
        return ARG;
    }
    let mask = format_mask(formats_low, formats_high);
    let formats = if mask == 0 {
        None
    } else {
        match Formats::try_from(mask) {
            Ok(formats) => Some(formats),
            Err(_) => return ARG,
        }
    };
    REGISTRY.with_borrow_mut(|registry| {
        let Some(session) = registry.sessions.get_mut(&handle) else {
            return HANDLE;
        };
        session.output.clear();
        if let Some(rows) = session.rows.take() {
            let inspect = flags & 2 != 0;
            let result = session
                .scanner
                .inspect_rows(rows, ScanOptions { formats, stop_after_first: flags & 4 != 0 }, inspect)
                .map(|report| {
                    if inspect {
                        wire_result(&report)
                    } else {
                        serde_json::json!({"barcodes": report.barcodes.iter().map(wire_barcode).collect::<Vec<_>>()})
                    }
                });
            return store_result(session, result);
        }
        let Some(spec) = session.image else {
            return ARG;
        };
        let image = match spec.channels {
            1 => Image::gray(&session.input, spec.width, spec.height),
            3 => Image::rgb(&session.input, spec.width, spec.height),
            4 => Image::rgba(&session.input, spec.width, spec.height),
            _ => return ARG,
        }
        .with_stride(spec.stride);
        let options = ScanOptions { formats, stop_after_first: flags & 4 != 0 };
        let result = if flags & 2 != 0 {
            session.scanner.inspect_with_options(image, options).map(|report| wire_result(&report))
        } else {
            session.scanner.scan_with_options(image, options).map(|barcodes| {
                serde_json::json!({"barcodes": barcodes.barcodes.iter().map(wire_barcode).collect::<Vec<_>>()})
            })
        };
        store_result(session, result)
    })
}

fn store_result(session: &mut Session, result: Result<serde_json::Value, tapirscan::Error>) -> i32 {
    match result {
        Ok(result) => match serde_json::to_vec(&result) {
            Ok(output) => {
                session.output = output;
                OK
            }
            Err(error) => store_error(session, &error.to_string()),
        },
        Err(error) => store_error(session, &error.to_string()),
    }
}

fn store_error(session: &mut Session, message: &str) -> i32 {
    session.output = serde_json::to_vec(&serde_json::json!({ "error": message }))
        .unwrap_or_else(|_| br#"{"error":"scanner failed"}"#.to_vec());
    INTERNAL
}

fn wire_result(result: &InspectionResult) -> serde_json::Value {
    let best_index = result.best().and_then(|best| {
        result
            .barcodes
            .iter()
            .position(|barcode| std::ptr::eq(barcode, best))
    });
    let barcodes = result.barcodes.iter().map(wire_barcode).collect::<Vec<_>>();
    let undecoded = result
        .undecoded
        .iter()
        .map(|region| {
            serde_json::json!({
                "format": region.format.map_or("Unknown", tapirscan::Format::as_str),
                "polygon": region.polygon,
            })
        })
        .collect::<Vec<_>>();
    let mut wire = serde_json::json!({
        "barcodes": barcodes,
        "bestIndex": best_index,
        "undecoded": undecoded,
        "image": { "width": result.image_size[0], "height": result.image_size[1] },
        "mode": result.mode.as_str(),
        "elapsedMs": result.elapsed.as_secs_f64() * 1000.0,
    });
    if let Some(debug) = &result.diagnostics {
        wire["debug"] = debug.raw.clone();
    }
    wire
}

/// The shared serde schema, which includes `content`, under the JavaScript
/// names, plus the derived `rect`.
fn wire_barcode(barcode: &Barcode) -> serde_json::Value {
    let mut value = serde_json::to_value(barcode).expect("barcode serialization");
    let object = value.as_object_mut().expect("barcode JSON is an object");
    object.insert("rect".into(), serde_json::json!(barcode.rect()));
    if let Some(bytes) = object.remove("bytes") {
        object.insert("payloadBytes".into(), bytes);
    }
    if let Some(append) = object
        .get_mut("structuredAppend")
        .and_then(serde_json::Value::as_object_mut)
    {
        append.retain(|_, field| !field.is_null());
    }
    value
}

/// Pointer to the last JSON result/error, valid until the next scan or destroy.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_output_ptr(handle: u32) -> u32 {
    REGISTRY.with_borrow(|registry| {
        registry
            .sessions
            .get(&handle)
            .map_or(0, |session| pointer(&session.output))
    })
}

/// Byte length of the last JSON result/error, excluding any terminator.
#[unsafe(no_mangle)]
pub extern "C" fn tapirscan_output_len(handle: u32) -> u32 {
    REGISTRY.with_borrow(|registry| {
        registry
            .sessions
            .get(&handle)
            .and_then(|session| u32::try_from(session.output.len()).ok())
            .unwrap_or(0)
    })
}

#[cfg(test)]
mod row_input_tests {
    use super::*;

    #[test]
    fn repeated_chunks_reuse_zeroed_storage_and_release_excess() {
        let handle = tapirscan_create(MODE_ID, 1, 0, 0);
        assert_ne!(handle, 0);
        assert_eq!(tapirscan_prepare_rows(handle, 6000, 6000, 1, 1), OK);
        let pointer = REGISTRY.with_borrow_mut(|registry| {
            let session = registry.sessions.get_mut(&handle).unwrap();
            assert_eq!(session.input.len(), 6000);
            assert_eq!(session.input.capacity(), 6000);
            session.input.fill(91);
            session.input.as_ptr()
        });
        assert_eq!(tapirscan_prepare_rows(handle, 6000, 6000, 1, 1), OK);
        REGISTRY.with_borrow_mut(|registry| {
            let session = registry.sessions.get_mut(&handle).unwrap();
            assert_eq!(session.input.as_ptr(), pointer);
            assert!(session.input.iter().all(|&byte| byte == 0));
            session.input = vec![91; 24000];
        });
        assert_eq!(tapirscan_prepare_rows(handle, 6000, 6000, 1, 1), OK);
        REGISTRY.with_borrow(|registry| {
            let session = &registry.sessions[&handle];
            assert_eq!(session.input.len(), 6000);
            assert!((6000..=24000).contains(&session.input.capacity()));
            assert!(session.input.iter().all(|&byte| byte == 0));
        });
        assert_eq!(tapirscan_destroy(handle), OK);
    }

    #[test]
    fn invalid_row_prepare_keeps_existing_input_and_output() {
        let handle = tapirscan_create(MODE_ID, 1, 0, 0);
        assert_ne!(handle, 0);
        assert_eq!(tapirscan_prepare(handle, 3, 3, 1, 3), OK);
        REGISTRY.with_borrow_mut(|registry| {
            let session = registry.sessions.get_mut(&handle).unwrap();
            session.input.fill(17);
            session.output.extend_from_slice(b"previous result");
        });
        assert_eq!(tapirscan_prepare_rows(handle, 3, 3, 1, 1), ARG);
        assert_eq!(tapirscan_prepare_rows(handle, 6000, 6000, 1, 0), ARG);
        REGISTRY.with_borrow(|registry| {
            let session = &registry.sessions[&handle];
            assert_eq!(session.input, [17; 9]);
            assert_eq!(session.output, b"previous result");
            let spec = session.image.unwrap();
            assert_eq!(
                (spec.width, spec.height, spec.channels, spec.stride),
                (3, 3, 1, 3)
            );
            assert!(session.rows.is_none());
        });
        assert_eq!(tapirscan_destroy(handle), OK);
    }
}
