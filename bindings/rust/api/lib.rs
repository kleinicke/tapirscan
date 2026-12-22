#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

// Internal engine; its items are documented in core/README.md, not rustdoc.
mod code39_variants;
mod content;
mod content_kind;
mod copies;
#[allow(missing_docs)]
#[path = "../generated/mod.rs"]
mod engine;
mod format;
mod pixels;
mod reduce;
mod session;
mod timer;
mod types;
pub use content::{Content, ContentKind, Field, parse_barcode_content, parse_content};
pub use format::Format;
pub use pixels::Image;
pub use session::{ScanEntry, ScanSession, ScanSessionMode};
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
/// Returns an error for invalid pixels or an engine failure.
pub fn scan<'a>(image: impl Into<Image<'a>>) -> Result<ScanResult, Error> {
    Scanner::default().scan(image)
}

/// Scan an image with default scanner configuration and per-image options.
/// Returns all decoded instances with source-image positions.
/// Reuse [`Scanner`] for successive images.
///
/// # Errors
/// Rejects invalid pixels, incompatible options or engine failures.
pub fn scan_with_options<'a>(
    image: impl Into<Image<'a>>,
    options: ScanOptions,
) -> Result<ScanResult, Error> {
    Scanner::default().scan_with_options(image, options)
}

/// Inspect with default scanner configuration and per-image options.
/// # Errors
/// Returns an error for invalid pixels or an engine failure.
pub fn inspect_with_options<'a>(
    image: impl Into<Image<'a>>,
    options: ScanOptions,
) -> Result<InspectionResult, Error> {
    Scanner::default().inspect_with_options(image, options)
}

/// Inspect with default configuration, including timing and diagnostics.
/// # Errors
/// Returns an error for invalid pixels or an engine failure.
pub fn inspect<'a>(image: impl Into<Image<'a>>) -> Result<InspectionResult, Error> {
    Scanner::default().inspect(image)
}

/// Reusable scanner. Inputs are borrowed only during the call; results own their data.
/// Dropping the scanner releases its resources. Calls scan every selected candidate
/// within the engine's work limits; [`InspectionResult::best`] does not change that work.
pub struct Scanner {
    options: ScannerOptions,
    engine: Engine,
}

// The long-code variants keep comparable reusable scratch (about 9 KiB).
// Keep construction inline rather than adding heap indirection for that small difference.
#[allow(clippy::large_enum_variant)]
enum Engine {
    #[cfg(tapirscan_mode_low)]
    Low(engine::low::Scanner),
    #[cfg(tapirscan_mode_medium)]
    Medium(engine::medium::Scanner),
    Unavailable,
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
    /// for Medium effort, retail formats and ignored supplements. Construction is local
    /// and infallible. Input validation happens during scanning.
    #[must_use]
    pub fn new(options: ScannerOptions) -> Self {
        let engine = match options.mode {
            #[cfg(tapirscan_mode_low)]
            Mode::Low => Engine::Low(engine::low::Scanner::default()),
            #[cfg(tapirscan_mode_medium)]
            Mode::Medium | Mode::High => Engine::Medium(engine::medium::Scanner::default()),
            #[allow(unreachable_patterns)]
            _ => Engine::Unavailable,
        };
        Self { options, engine }
    }

    /// Return the configuration used to construct this scanner.
    #[must_use]
    pub fn options(&self) -> ScannerOptions {
        self.options
    }

    /// Scan using this scanner's configuration and default per-image options.
    ///
    /// # Errors
    /// Returns an error for invalid pixels or an engine failure.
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
    /// Returns an error for invalid pixels or an engine failure.
    pub fn inspect<'a>(&mut self, image: impl Into<Image<'a>>) -> Result<InspectionResult, Error> {
        self.inspect_with_options(image, ScanOptions::default())
    }

    /// Inspect with per-image overrides. Diagnostic schemas are unstable.
    /// # Errors
    /// Returns an error for invalid pixels or an engine failure.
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
    /// Rejects input with rows still missing, or an engine failure.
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
        let reduced = input.reduction.finish();
        let mut result = self.run_source(
            &start,
            reduced.image(),
            Some(&reduced),
            size,
            options,
            diagnostics,
        )?;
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
        // Images above the working size are scanned as an area-averaged copy.
        let reduced = reduce::reduce(image);
        let source = reduced.as_ref().map_or(image, reduce::Reduced::image);
        self.run_source(
            &start,
            source,
            reduced.as_ref(),
            [image.width, image.height],
            options,
            diagnostics,
        )
    }

    /// Scan `source`, the supplied image or its reduction, with the sheet tile pass,
    /// reporting results in the coordinates of the supplied `size`.
    fn run_source(
        &mut self,
        start: &timer::Timer,
        source: Image<'_>,
        reduced: Option<&reduce::Reduced>,
        size: [usize; 2],
        options: ScanOptions,
        diagnostics: bool,
    ) -> Result<InspectionResult, Error> {
        let formats = options.formats.unwrap_or(self.options.formats);
        let mut result = self.scan_frame(
            start,
            source,
            size,
            formats,
            diagnostics,
            options.stop_after_first,
        )?;
        if !options.stop_after_first {
            self.scan_sheet_tiles(start, source, formats, &mut result)?;
        }
        if self.options.mode == Mode::High {
            self.scan_copies(
                start,
                source,
                formats,
                options.stop_after_first,
                &mut result,
            )?;
        }
        if options.stop_after_first {
            result.barcodes.truncate(1);
        }
        drop_misreads_of_checked(&mut result.barcodes);
        if let Some(reduced) = reduced {
            result.restore_geometry(reduced.scale(size), [source.width, source.height]);
        }
        result.elapsed = start.elapsed();
        Ok(result)
    }

    /// One engine scan of the whole of `source`.
    fn scan_frame(
        &mut self,
        start: &timer::Timer,
        source: Image<'_>,
        size: [usize; 2],
        formats: Formats,
        diagnostics: bool,
        stop_after_first: bool,
    ) -> Result<InspectionResult, Error> {
        let addons = self.options.ean_add_on_policy;
        // Each arm calls the exact selected host/core pair.
        macro_rules! run {
            ($scanner:expr, $module:ident) => {{
                use engine::$module as selected;
                let input = selected::Image {
                    data: source.data,
                    width: source.width,
                    height: source.height,
                    channels: source.channels,
                    stride: source.stride,
                };
                let settings = selected::ScanOptions {
                    multiple: true,
                    // Derived Code 39 variants may discard a decoded base symbol.
                    stop_after_first: stop_after_first
                        && !code39_variants::selected(formats.bits()),
                    include_regions: diagnostics,
                    retain_diagnostics: diagnostics,
                    finish_candidates: false,
                    parallel: self.options.parallel,
                };
                let policy = match addons {
                    EanAddOnPolicy::Ignore => selected::formats::EanAddOnPolicy::Ignore,
                    EanAddOnPolicy::Read => selected::formats::EanAddOnPolicy::Read,
                    EanAddOnPolicy::Require => selected::formats::EanAddOnPolicy::Require,
                };
                let output = $scanner
                    .scan_formats_typed_with_addons(
                        input,
                        settings,
                        code39_variants::engine_bits(formats.bits()),
                        policy,
                    )
                    .map_err(|error| Error::Engine(error.to_string()))?;
                InspectionResult::from_engine(output, size, self.options.mode, start.elapsed())
            }};
        }
        let mut result = match &mut self.engine {
            #[cfg(tapirscan_mode_low)]
            Engine::Low(scanner) => run!(scanner, low),
            #[cfg(tapirscan_mode_medium)]
            Engine::Medium(scanner) => run!(scanner, medium),
            Engine::Unavailable => {
                return Err(Error::InvalidOptions(
                    "selected scanner mode is not enabled in this build",
                ));
            }
        };
        // Code32 and PZN are interpretations of Code 39 reads.
        code39_variants::apply(formats.bits(), &mut result.barcodes, &mut result.undecoded);
        Ok(result)
    }

    /// A large frame whose scan returned many distinct values is likely a sheet of small
    /// symbols, most of which the 768-pixel localization raster loses. Scan overlapping
    /// tiles with the selected non-retail linear formats (retail tiles would repeat the
    /// costly retail recovery; retail batch frames have their own pass) and add each read
    /// that no read already [`covers`], in place of the reads it covers. Low never takes
    /// this pass; the tiles' undecoded regions are not reported.
    fn scan_sheet_tiles(
        &mut self,
        start: &timer::Timer,
        source: Image<'_>,
        formats: Formats,
        result: &mut InspectionResult,
    ) -> Result<(), Error> {
        let bits = formats.bits() & Formats::LINEAR.bits() & !Formats::RETAIL.bits();
        if self.options.mode == Mode::Low
            || bits == 0
            || source.width.max(source.height) <= TILE_SHEET_SIDE
            || distinct_values(&result.barcodes) < TILE_SHEET_READS
        {
            return Ok(());
        }
        let formats = Formats::try_from(bits)?;
        let mut extra: Vec<Barcode> = Vec::new();
        for [x, y, width, height] in sheet_tiles(source.width, source.height) {
            let tile = Image {
                data: &source.data[y * source.stride + x * source.channels..],
                width,
                height,
                channels: source.channels,
                stride: source.stride,
            };
            let tile_result =
                self.scan_frame(start, tile, [width, height], formats, false, false)?;
            let offset = [pixel(x), pixel(y)];
            for mut barcode in tile_result.barcodes {
                for point in &mut barcode.polygon {
                    point[0] += offset[0];
                    point[1] += offset[1];
                }
                if !result
                    .barcodes
                    .iter()
                    .chain(&extra)
                    .any(|known| covers(known, &barcode))
                {
                    result.barcodes.retain(|cut| !covers(&barcode, cut));
                    extra.retain(|cut| !covers(&barcode, cut));
                    extra.push(barcode);
                }
            }
        }
        result.barcodes.extend(extra);
        Ok(())
    }

    /// High's scans of altered [`copies`] of `source`: add each read that lies on none of
    /// the reads so far. The copies' undecoded regions are not reported.
    fn scan_copies(
        &mut self,
        start: &timer::Timer,
        source: Image<'_>,
        formats: Formats,
        stop_after_first: bool,
        result: &mut InspectionResult,
    ) -> Result<(), Error> {
        for alteration in copies::alterations(source.width, source.height) {
            if stop_after_first && !result.barcodes.is_empty() {
                break;
            }
            let Some(copy) = copies::Copy::new(source, alteration) else {
                continue;
            };
            let image = copy.image();
            let size = [image.width, image.height];
            let scan = self.scan_frame(start, image, size, formats, false, stop_after_first)?;
            for mut barcode in scan.barcodes {
                copy.to_source(&mut barcode.polygon);
                let known = &mut result.barcodes;
                known.retain(|cut| cut.text == barcode.text || !covers(&barcode, cut));
                if !known.iter().any(|known| same_place(known, &barcode)) {
                    known.push(barcode);
                }
            }
        }
        Ok(())
    }
}

/// Frames above this long side may take the sheet tile pass.
const TILE_SHEET_SIDE: usize = 1536;
/// Distinct values whose full-frame scan marks a sheet of symbols. Only frames with many
/// symbols pay for the tiles.
const TILE_SHEET_READS: usize = 6;
/// Sheet tile side and overlap, in source pixels: a tile puts the localization raster
/// at about full resolution, and the overlap keeps a symbol of a few hundred pixels whole.
const SHEET_TILE: usize = 1024;
const SHEET_TILE_OVERLAP: usize = 256;

/// Distinct (format, text) pairs among the reads.
fn distinct_values(barcodes: &[Barcode]) -> usize {
    let mut seen: Vec<(Format, &str)> = Vec::new();
    for barcode in barcodes {
        if !seen
            .iter()
            .any(|(format, text)| *format == barcode.format && *text == barcode.text)
        {
            seen.push((barcode.format, &barcode.text));
        }
    }
    seen.len()
}

/// Overlapping [`SHEET_TILE`] tiles covering a `width` x `height` frame, as `[x, y, w, h]`.
fn sheet_tiles(width: usize, height: usize) -> Vec<[usize; 4]> {
    let starts = |n: usize| -> Vec<usize> {
        if n <= SHEET_TILE {
            return vec![0];
        }
        let mut out: Vec<usize> = (0..n - SHEET_TILE)
            .step_by(SHEET_TILE - SHEET_TILE_OVERLAP)
            .collect();
        out.push(n - SHEET_TILE);
        out
    };
    let mut tiles = Vec::new();
    for y in starts(height) {
        for x in starts(width) {
            tiles.push([x, y, SHEET_TILE.min(width - x), SHEET_TILE.min(height - y)]);
        }
    }
    tiles
}

/// Whether `read` repeats `known` or is a cut of it: same format, overlapping, and a value
/// that `known`'s contains (a tile edge can cut a symbol into a shorter valid read; ITF
/// has no check against losing a digit pair).
fn covers(known: &Barcode, read: &Barcode) -> bool {
    known.format == read.format
        && known.text.contains(read.text.as_str())
        && boxes_overlap(&known.polygon, &read.polygon)
}

/// Whether two reads lie on the same bars or modules: most of the smaller one is inside
/// the other.
fn same_place(a: &Barcode, b: &Barcode) -> bool {
    inside_share(&a.polygon, &b.polygon).max(inside_share(&b.polygon, &a.polygon)) >= 0.5
}

/// Formats without a check character, whose readers can pass a misread of a symbol of
/// another format.
const UNCHECKED: [Format; 10] = [
    Format::Codabar,
    Format::Code39,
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
/// a read misreads theirs. Reads of different scans (the frame and its tiles, or
/// several engine passes) meet only here.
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
                .any(|quad| inside_share(&b.polygon, quad) >= 0.65)
    });
}

/// The share of the area of convex quad `inner` inside convex quad `outer`.
fn inside_share(inner: &Quad, outer: &Quad) -> f64 {
    let area = |points: &[[f64; 2]]| {
        let count = points.len();
        (0..count)
            .map(|i| {
                let (from, to) = (points[i], points[(i + 1) % count]);
                from[0] * to[1] - to[0] * from[1]
            })
            .sum::<f64>()
            / 2.
    };
    let whole = area(inner).abs();
    let winding = area(outer).signum();
    if whole < 1e-6 || winding == 0. {
        return 0.;
    }
    // Clip `inner` by each edge of `outer` in turn.
    let mut points = inner.to_vec();
    for i in 0..4 {
        let (from, to) = (outer[i], outer[(i + 1) % 4]);
        let side = |point: [f64; 2]| {
            winding
                * ((to[0] - from[0]) * (point[1] - from[1])
                    - (to[1] - from[1]) * (point[0] - from[0]))
        };
        let mut clipped = Vec::with_capacity(points.len() + 1);
        for j in 0..points.len() {
            let (here, next) = (points[j], points[(j + 1) % points.len()]);
            let (here_side, next_side) = (side(here), side(next));
            if here_side >= 0. {
                clipped.push(here);
            }
            if (here_side >= 0.) != (next_side >= 0.) {
                let share = here_side / (here_side - next_side);
                clipped.push([
                    here[0] + (next[0] - here[0]) * share,
                    here[1] + (next[1] - here[1]) * share,
                ]);
            }
        }
        points = clipped;
        if points.len() < 3 {
            return 0.;
        }
    }
    area(&points).abs() / whole
}

/// A pixel coordinate as `f64`; image sides are at most 65,535 pixels.
fn pixel(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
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
    fn a_tile_read_cut_from_a_known_symbol_is_covered() {
        let known = barcode("03510191", 500.);
        assert!(covers(&known, &barcode("03510191", 505.)));
        assert!(covers(&known, &barcode("510191", 540.)));
        // Another value, or the same digits farther away, is a symbol of its own.
        assert!(!covers(&known, &barcode("03510192", 505.)));
        assert!(!covers(&known, &barcode("510191", 900.)));
    }
}
