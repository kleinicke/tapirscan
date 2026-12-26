//! Helpers shared by the round-trip tests: render a symbol, read it back with
//! the Tapirscan reader, and generate random payloads.

use std::io::Write as _;
use std::process::Command;
use std::sync::OnceLock;

use tapirscan::{EanAddOnPolicy, Image, Mode, ScannerOptions};
use tapirscan_write::{Format, RenderOptions, Symbol, render};

/// The Zint executable of the comparison tests: `$ZINT` if set, else `zint` on
/// `PATH`, else a Homebrew or `/usr/local` install. `None` skips a comparison.
///
/// # Panics
///
/// If `CI` is set and no Zint runs, so that CI never skips the comparisons.
#[must_use]
pub fn zint_path() -> Option<&'static str> {
    static ZINT: OnceLock<Option<String>> = OnceLock::new();
    let found = ZINT.get_or_init(|| {
        let candidates = match std::env::var("ZINT") {
            Ok(path) => vec![path],
            Err(_) => ["zint", "/opt/homebrew/bin/zint", "/usr/local/bin/zint"]
                .map(String::from)
                .to_vec(),
        };
        candidates.into_iter().find(|exe| {
            Command::new(exe)
                .arg("--version")
                .output()
                .is_ok_and(|out| out.status.success())
        })
    });
    assert!(
        found.is_some() || std::env::var_os("CI").is_none(),
        "zint not found: CI must run the Zint comparisons"
    );
    found.as_deref()
}

/// [`zint_path`] for the comparison test `test`; without Zint, says that the
/// test is skipped.
#[must_use]
pub fn zint_for(test: &str) -> Option<&'static str> {
    let found = zint_path();
    if found.is_none() {
        // Written directly: the test harness hides what passing tests print
        // through `eprintln!`.
        let _ = writeln!(std::io::stderr(), "zint not found: SKIPPED {test}");
    }
    found
}

/// What a Zint run printed.
///
/// # Panics
///
/// If Zint cannot be run or reports failure.
#[must_use]
pub fn zint_output(command: &mut Command) -> Vec<u8> {
    let out = command.output().expect("zint runs");
    assert!(
        out.status.success(),
        "{command:?} failed ({}): {}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// The reader's format with the same name.
///
/// # Panics
///
/// If the reader has no such format.
#[must_use]
pub fn reader_format(format: Format) -> tapirscan::Format {
    *tapirscan::Format::VALUES
        .iter()
        .find(|r| r.as_str() == format.name())
        .expect("reader format")
}

/// Render `symbol` at `module_size` pixels per module and read it with the
/// symbol's format only, in High mode.
///
/// # Panics
///
/// If the reader returns an error.
#[must_use]
pub fn read(symbol: &Symbol, module_size: f32) -> Vec<tapirscan::Barcode> {
    let image = render::gray(symbol, &{
        let mut o = RenderOptions::default();
        o.module_size = Some(module_size);
        o
    })
    .expect("renders");
    read_image(&image, symbol.format)
}

/// Read a rendered gray or RGBA image with one format.
///
/// # Panics
///
/// If the reader returns an error.
#[must_use]
pub fn read_image(image: &tapirscan_write::Image, format: Format) -> Vec<tapirscan::Barcode> {
    read_formats(image, reader_format(format).into())
}

/// Read a rendered gray or RGBA image with several formats in High mode.
/// Polygons are in the image's own pixel coordinates.
///
/// # Panics
///
/// If the reader returns an error.
#[must_use]
pub fn read_formats(
    image: &tapirscan_write::Image,
    formats: tapirscan::Formats,
) -> Vec<tapirscan::Barcode> {
    read_formats_in(image, formats, Mode::High)
}

/// Read a rendered gray or RGBA image with several formats in `mode`.
/// Polygons are in the image's own pixel coordinates.
///
/// # Panics
///
/// If the reader returns an error.
#[must_use]
pub fn read_formats_in(
    image: &tapirscan_write::Image,
    formats: tapirscan::Formats,
    mode: Mode,
) -> Vec<tapirscan::Barcode> {
    // Pad with white so codes without a quiet-zone requirement are still found.
    let pad: u8 = 16;
    let pad_px = usize::from(pad);
    let (w, h) = (image.width + 2 * pad_px, image.height + 2 * pad_px);
    let c = image.channels;
    let mut data = vec![255u8; w * h * c];
    for y in 0..image.height {
        let src = &image.data[y * image.width * c..(y + 1) * image.width * c];
        let start = ((y + pad_px) * w + pad_px) * c;
        data[start..start + image.width * c].copy_from_slice(src);
    }
    let input = if c == 1 {
        Image::gray(&data, w, h)
    } else {
        Image::rgba(&data, w, h)
    };
    let mut scanner = tapirscan::Scanner::new(ScannerOptions {
        mode,
        formats,
        ean_add_on_policy: EanAddOnPolicy::Read,
        parallel: false,
    });
    let mut found = scanner.scan(input).expect("scan").barcodes;
    for b in &mut found {
        for p in &mut b.polygon {
            p[0] -= f64::from(pad);
            p[1] -= f64::from(pad);
        }
    }
    found
}

/// Small deterministic generator for test payloads.
pub struct Rng(u64);

impl Rng {
    /// Seeded generator.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    /// Next 64 random bits (`SplitMix64`).
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform integer in `lo..=hi`.
    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + usize::try_from(self.next_u64() % (hi - lo + 1) as u64).unwrap_or(0)
    }

    /// `len` characters drawn from `alphabet`.
    pub fn string(&mut self, alphabet: &[u8], len: usize) -> Vec<u8> {
        (0..len)
            .map(|_| alphabet[self.range(0, alphabet.len() - 1)])
            .collect()
    }

    /// `len` random bytes.
    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len)
            .map(|_| u8::try_from(self.next_u64() & 0xff).unwrap_or(0))
            .collect()
    }
}

/// Digits `0-9`.
pub const DIGITS: &[u8] = b"0123456789";

/// A temporary file path unique to this process and call, so tests running
/// in parallel threads never share one.
#[must_use]
pub fn temp_file(tag: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("tapirscan-{tag}-{}-{n}.bin", std::process::id()))
}
