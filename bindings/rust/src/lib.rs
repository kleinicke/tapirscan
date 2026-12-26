// One example needs the `image` feature.
#![cfg_attr(any(not(doctest), feature = "image"), doc = include_str!("../README.md"))]
#![deny(missing_docs)]

mod content;
mod content_kind;
mod copies;
mod format;
mod multiformat;
mod noise;
mod pixels;
mod reduce;
mod scanner;
mod timer;
mod types;
mod variants;
pub use content::{Content, ContentKind, Field, parse_barcode_content, parse_content};
pub use format::Format;
use multiformat::{outline::overlap_quads, sampling::Gray};
pub use pixels::Image;
pub use types::*;

/// Rows of an image above the working size, reduced as they arrive.
///
/// Internal to the WebAssembly adapter; not a stable API. See
/// [`Scanner::inspect_rows`].
#[doc(hidden)]
pub struct RowInput {
    reduction: reduce::Reduction,
    row: usize,
    /// Time spent reducing pushed rows, counted as scan time; the time between
    /// pushes belongs to the caller.
    reducing: std::time::Duration,
}

impl RowInput {
    /// Start an image of `channels` 1, 3 or 4; `None` when it fits the working
    /// size and should be scanned as one [`Image`].
    ///
    /// # Errors
    /// Rejects invalid dimensions or channel counts.
    #[doc(hidden)]
    pub fn new(width: usize, height: usize, channels: usize) -> Result<Option<Self>, Error> {
        pixels::validate_size(width, height)?;
        if !matches!(channels, 1 | 3 | 4) {
            return Err(Error::InvalidImage("channels must be 1, 3 or 4"));
        }
        Ok(
            reduce::Reduction::new(width, height, channels).map(|reduction| Self {
                reduction,
                row: width * channels,
                reducing: std::time::Duration::ZERO,
            }),
        )
    }

    /// Append whole packed rows of `width * channels` bytes, top to bottom.
    ///
    /// # Errors
    /// Rejects a partial row or more rows than the image has.
    #[doc(hidden)]
    pub fn push_rows(&mut self, rows: &[u8]) -> Result<(), Error> {
        if !rows.len().is_multiple_of(self.row)
            || rows.len() / self.row > self.reduction.remaining_rows()
        {
            return Err(Error::InvalidImage("rows end mid-row or exceed the image"));
        }
        let start = timer::Timer::start();
        for row in rows.chunks_exact(self.row) {
            self.reduction.push_row(row);
        }
        self.reducing += start.elapsed();
        Ok(())
    }

    /// Rows still expected.
    #[doc(hidden)]
    #[must_use]
    pub fn remaining_rows(&self) -> usize {
        self.reduction.remaining_rows()
    }
}

/// Scan with default configuration and return decoded barcodes with positions.
///
/// # Errors
/// Returns an error for invalid pixels.
pub fn scan<'a>(image: impl Into<Image<'a>>) -> Result<ScanResult, Error> {
    Scanner::default().scan(image)
}

/// Scan an image with default scanner configuration and per-image options.
/// Returns all decoded instances with source-image positions.
/// Reuse [`Scanner`] for successive images.
///
/// # Errors
/// Rejects invalid pixels or incompatible options.
pub fn scan_with_options<'a>(
    image: impl Into<Image<'a>>,
    options: ScanOptions,
) -> Result<ScanResult, Error> {
    Scanner::default().scan_with_options(image, options)
}

/// Inspect with default scanner configuration and per-image options.
/// # Errors
/// Returns an error for invalid pixels.
pub fn inspect_with_options<'a>(
    image: impl Into<Image<'a>>,
    options: ScanOptions,
) -> Result<InspectionResult, Error> {
    Scanner::default().inspect_with_options(image, options)
}

/// Inspect with default configuration, including timing and diagnostics.
/// # Errors
/// Returns an error for invalid pixels.
pub fn inspect<'a>(image: impl Into<Image<'a>>) -> Result<InspectionResult, Error> {
    Scanner::default().inspect(image)
}

/// Reusable scanner. Inputs are borrowed only during the call; results own their data.
/// Dropping the scanner releases its resources. Calls scan every selected candidate
/// within the engine's work limits; [`InspectionResult::best`] does not change that work.
pub struct Scanner {
    options: ScannerOptions,
    engine: scanner::Scanner,
    /// The gray copy of the last image, kept for its memory.
    gray: Vec<u8>,
}

impl Default for Scanner {
    fn default() -> Self {
        Self::new(ScannerOptions::default())
    }
}

impl Scanner {
    /// Configure effort, formats and supplement policy once.
    ///
    /// `options` fixes the scanner's defaults; use [`ScannerOptions::default()`]
    /// for Medium effort, the common formats and ignored supplements. Construction is local
    /// and infallible. Input validation happens during scanning.
    #[must_use]
    pub fn new(options: ScannerOptions) -> Self {
        Self {
            options,
            engine: scanner::Scanner::default(),
            gray: Vec::new(),
        }
    }

    /// Return the configuration used to construct this scanner.
    #[must_use]
    pub fn options(&self) -> ScannerOptions {
        self.options
    }

    /// Scan using this scanner's configuration and default per-image options.
    ///
    /// # Errors
    /// Returns an error for invalid pixels.
    pub fn scan<'a>(&mut self, image: impl Into<Image<'a>>) -> Result<ScanResult, Error> {
        self.scan_with_options(image, ScanOptions::default())
    }

    /// Scan with per-image overrides and return decoded barcodes.
    ///
    /// Overrides apply only to this call. Use [`Self::inspect`] for timing
    /// and diagnostic evidence. The call has no wall-clock timeout.
    ///
    /// # Errors
    /// Rejects invalid pixels or options.
    /// Internal reader failures are errors, never empty results.
    pub fn scan_with_options<'a>(
        &mut self,
        image: impl Into<Image<'a>>,
        options: ScanOptions,
    ) -> Result<ScanResult, Error> {
        self.run(image.into(), options, false)
            .map(|result| ScanResult {
                barcodes: result.barcodes,
            })
    }

    /// Inspect one image, including unread regions, timing and engine diagnostics.
    /// # Errors
    /// Returns an error for invalid pixels.
    pub fn inspect<'a>(&mut self, image: impl Into<Image<'a>>) -> Result<InspectionResult, Error> {
        self.inspect_with_options(image, ScanOptions::default())
    }

    /// Inspect with per-image overrides. Diagnostic schemas are unstable.
    /// # Errors
    /// Returns an error for invalid pixels.
    pub fn inspect_with_options<'a>(
        &mut self,
        image: impl Into<Image<'a>>,
        options: ScanOptions,
    ) -> Result<InspectionResult, Error> {
        self.run(image.into(), options, true)
    }

    /// Scan an image delivered row by row through [`RowInput`].
    ///
    /// Internal to the WebAssembly adapter, which uses it so that images above
    /// the working size never have to be held whole; not a stable API. Decoded
    /// barcode records equal scanning the same pixels as one [`Image`]. When
    /// `diagnostics` is false, this supplies compact-scan barcodes; the list of
    /// undecoded regions may be incomplete.
    ///
    /// # Errors
    /// Rejects input with rows still missing.
    #[doc(hidden)]
    pub fn inspect_rows(
        &mut self,
        input: RowInput,
        options: ScanOptions,
        diagnostics: bool,
    ) -> Result<InspectionResult, Error> {
        if input.reduction.remaining_rows() != 0 {
            return Err(Error::InvalidImage("not all image rows were supplied"));
        }
        let start = timer::Timer::start();
        let size = input.reduction.source_size();
        let [width, height] = [input.reduction.width, input.reduction.height];
        let pixels = input.reduction.finish();
        let source = Gray::new(&pixels, width, height);
        let mut result = self.run_source(&start, source, size, options, diagnostics);
        // Like `inspect`, report the reduction and the scan, but not the caller's
        // time spent producing rows.
        result.elapsed += input.reducing;
        Ok(result)
    }

    fn run(
        &mut self,
        image: Image<'_>,
        options: ScanOptions,
        diagnostics: bool,
    ) -> Result<InspectionResult, Error> {
        let start = timer::Timer::start();
        image.validate()?;
        let mut buffer = std::mem::take(&mut self.gray);
        let source = reduce::gray(image, &mut buffer);
        let size = [image.width, image.height];
        let result = self.run_source(&start, source, size, options, diagnostics);
        self.gray = buffer;
        Ok(result)
    }

    /// Scan `source`, the [`reduce::gray`] pixels of an image of `size`, reporting results in
    /// the coordinates of that image.
    fn run_source(
        &mut self,
        start: &timer::Timer,
        source: Gray<'_>,
        size: [usize; 2],
        options: ScanOptions,
        diagnostics: bool,
    ) -> InspectionResult {
        let formats = options.formats.unwrap_or(self.options.formats);
        let linear = multiformat::formats::LINEAR_MASK;
        let matrix = variants::engine_bits(formats.bits()) & !linear != 0;
        let mut copy = Vec::new();
        let source = noise::without_noise(source, matrix, &mut copy);
        let high = self.options.mode == Mode::High;
        let settings = scanner::ScanOptions {
            effort: self.effort(),
            stop_after_first: options.stop_after_first,
            include_regions: diagnostics,
            retain_diagnostics: diagnostics,
            parallel: self.options.parallel,
            partly_read: false,
        };
        let mut result = self.scan_frame(start, source, size, formats, settings);
        if high {
            self.scan_copies(start, source, formats, settings, &mut result);
        }
        drop_misreads_of_checked(&mut result.barcodes);
        // High adds the reads of altered copies at the end.
        let best_first = |read: &Barcode| std::cmp::Reverse(read.support);
        result.barcodes.sort_by_key(best_first);
        if options.stop_after_first {
            result.barcodes.truncate(1);
        }
        let scanned = [source.width, source.height];
        if scanned != size {
            result.restore_geometry(size, scanned);
        }
        result.elapsed = start.elapsed();
        result
    }

    fn effort(&self) -> scanner::Effort {
        match self.options.mode {
            Mode::Low => scanner::Effort::Low,
            Mode::Medium | Mode::High => scanner::Effort::Medium,
        }
    }

    /// One engine scan of the whole of `source`.
    fn scan_frame(
        &mut self,
        start: &timer::Timer,
        source: Gray<'_>,
        size: [usize; 2],
        formats: Formats,
        mut settings: scanner::ScanOptions,
    ) -> InspectionResult {
        let addons = self.options.ean_add_on_policy;
        let selected = variants::engine_bits(formats.bits());
        // A read of a base format that was not asked for is dropped unless it is a valid variant.
        settings.stop_after_first &= selected & !formats.bits() == 0;
        let engine = &mut self.engine;
        let mut output = engine.scan_formats_typed_with_addons(source, settings, selected, addons);
        output.drop_placeless();
        let mut result =
            InspectionResult::from_engine(output, size, self.options.mode, start.elapsed());
        variants::apply(formats.bits(), &mut result.barcodes, &mut result.undecoded);
        result
    }

    /// High's scans of altered [`copies`] of `source` until something is read: add each read that
    /// lies on none of the reads so far. The copies' undecoded regions are not reported. A few
    /// matrix or stacked symbols read before are blanked: error correction leaves nothing to
    /// improve.
    fn scan_copies(
        &mut self,
        start: &timer::Timer,
        source: Gray<'_>,
        formats: Formats,
        mut settings: scanner::ScanOptions,
        result: &mut InspectionResult,
    ) {
        use crate::scanner::formats::{covers as read_covers, is_cut};
        settings.partly_read = !result.barcodes.is_empty();
        if settings.stop_after_first && settings.partly_read {
            return;
        }
        settings.include_regions = false;
        settings.retain_diagnostics = false;
        let mut pixels = std::borrow::Cow::Borrowed(source.data);
        let matrix = |read: &&Barcode| read.format as u64 & Formats::TWO_D.bits() != 0;
        let reads = result.barcodes.iter().filter(matrix);
        if reads.clone().count() <= copies::MOST_BLANKED {
            for read in reads {
                copies::blank(pixels.to_mut(), source.width, &read.polygon);
            }
        }
        let source = Gray::new(&pixels, source.width, source.height);
        for copy in copies::copies(source) {
            let image = copy.image();
            let size = [image.width, image.height];
            let scan = self.scan_frame(start, image, size, formats, settings);
            for mut barcode in scan.barcodes {
                copy.to_source(&mut barcode.polygon);
                let digits = barcode.text.len();
                if is_cut(barcode.format, digits, &barcode.polygon, source) {
                    continue;
                }
                let known = &mut result.barcodes;
                known.retain(|cut| cut.text == barcode.text || !covers(&barcode, cut));
                if !known.iter().any(|known| same_place(known, &barcode)) {
                    let read = |at: &Quad| read_covers(&barcode.polygon, at);
                    result.undecoded.retain(|region| !read(&region.polygon));
                    known.push(barcode);
                }
            }
            if !result.barcodes.is_empty() {
                break;
            }
        }
    }
}

/// Whether `read` repeats `known` or is a cut of it: same format, overlapping, and a value
/// that `known`'s contains (ITF has no check against losing a digit pair).
fn covers(known: &Barcode, read: &Barcode) -> bool {
    known.format == read.format
        && known.text.contains(read.text.as_str())
        && boxes_overlap(&known.polygon, &read.polygon)
}

/// Whether two reads lie on the same bars or modules: most of the smaller one is inside
/// the other.
fn same_place(a: &Barcode, b: &Barcode) -> bool {
    overlap_quads(&a.polygon, &b.polygon).0 >= 0.5
}

/// Formats without a check character, or with only a check digit in a Code 39 text, whose
/// readers can pass a misread of a symbol of another format.
const UNCHECKED: [Format; 13] = [
    Format::Codabar,
    Format::Code39,
    Format::Code39Extended,
    Format::Code32,
    Format::Pzn,
    Format::Itf,
    Format::MsiPlessey,
    Format::Industrial25,
    Format::Iata25,
    Format::Matrix25,
    Format::Datalogic25,
    Format::Pharmacode,
    Format::Code11,
];

/// Drop the reads of [`UNCHECKED`] formats that lie on a Code 128 or Code 93 read: the
/// check characters of those leave no room for another symbol on the same bars, so such
/// a read misreads theirs. Reads of several engine passes meet only here.
fn drop_misreads_of_checked(barcodes: &mut Vec<Barcode>) {
    let checked: Vec<Quad> = barcodes
        .iter()
        .filter(|b| matches!(b.format, Format::Code128 | Format::Code93))
        .map(|b| b.polygon)
        .collect();
    if checked.is_empty() {
        return;
    }
    barcodes.retain(|b| {
        !UNCHECKED.contains(&b.format)
            || !checked
                .iter()
                .any(|quad| overlap_quads(&b.polygon, quad).1 >= 0.65)
    });
}

/// Whether the bounding boxes of two quads intersect.
fn boxes_overlap(a: &Quad, b: &Quad) -> bool {
    let bounds = |q: &Quad| {
        q.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |m, p| {
                [
                    m[0].min(p[0]),
                    m[1].min(p[1]),
                    m[2].max(p[0]),
                    m[3].max(p[1]),
                ]
            },
        )
    };
    let (a, b) = (bounds(a), bounds(b));
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn barcode(text: &str, x: f64) -> Barcode {
        serde_json::from_value(serde_json::json!({
            "text": text, "format": "ITF", "support": 1,
            "polygon": [[x, 0.], [x + 170., 0.], [x + 170., 40.], [x, 40.]]
        }))
        .unwrap()
    }

    #[test]
    fn an_unchecked_read_on_the_bars_of_a_code_128_read_is_dropped() {
        let read = |format: &str, x: f64| -> Barcode {
            serde_json::from_value(serde_json::json!({
                "text": "21", "format": format, "support": 1,
                "polygon": [[x, 0.], [x + 160., 1.], [x + 160., 40.], [x, 41.]]
            }))
            .unwrap()
        };
        let mut reads = vec![read("Code128", 0.), read("Codabar", 2.), read("ITF", 300.)];
        drop_misreads_of_checked(&mut reads);
        let formats: Vec<Format> = reads.iter().map(|b| b.format).collect();
        assert_eq!(formats, [Format::Code128, Format::Itf]);
        // A format with a check digit of its own stays.
        let mut reads = vec![read("Code128", 0.), read("EAN8", 2.)];
        drop_misreads_of_checked(&mut reads);
        assert_eq!(reads.len(), 2);
    }

    #[test]
    fn code_39_variants_are_dropped_like_code_39() {
        for format in [
            Format::Code39,
            Format::Code39Extended,
            Format::Code32,
            Format::Pzn,
        ] {
            let mut reads = vec![barcode("A1b2", 0.), barcode("012345676", 2.)];
            reads[0].format = Format::Code128;
            reads[1].format = format;
            drop_misreads_of_checked(&mut reads);
            assert_eq!(reads.len(), 1, "{format:?}");
        }
    }

    #[test]
    fn a_tile_read_cut_from_a_known_symbol_is_covered() {
        let known = barcode("03510191", 500.);
        assert!(covers(&known, &barcode("03510191", 505.)));
        assert!(covers(&known, &barcode("510191", 540.)));
        // Another value, or the same digits farther away, is a symbol of its own.
        assert!(!covers(&known, &barcode("03510192", 505.)));
        assert!(!covers(&known, &barcode("510191", 900.)));
    }
}
