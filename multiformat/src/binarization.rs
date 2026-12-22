//! Lazy frame-wide threshold cache shared by opt-in matrix localizers.
//! A disabled format adds no thresholding work.
#[derive(Clone, Copy)]
enum ContrastCut {
    Uncomputed,
    Unavailable,
    Value(u8),
}

/// Threshold mode of [`crate::qr_detect::binarize_midrange`]; the next mode is its inverse.
pub(crate) const MIDRANGE: usize = 8;

/// The threshold image of a mode of the QR and Data Matrix detectors: the frame-wide modes
/// 0 and 2 take the middle of the brightness range around a pixel instead of one cut for
/// the whole frame.
pub(crate) fn image_of(mode: usize) -> usize {
    match mode {
        0 => MIDRANGE,
        2 => MIDRANGE + 1,
        _ => mode,
    }
}

#[derive(Clone)]
pub struct Images<'a> {
    gray: &'a [u8],
    width: usize,
    height: usize,
    // Shared so that clones (one per parallel reader) do not copy the images.
    cached: [Option<std::sync::Arc<Vec<bool>>>; 10],
    row_offsets: [Option<RowOffsets>; 5],
    identical_thresholds: Option<bool>,
    qr_contrast_cut: ContrastCut,
    qr_upper_cut: ContrastCut,
    /// Counts of the grayscale frame, shared by the global threshold and the
    /// foreground cuts.
    histogram: Option<Box<[usize; 256]>>,
    /// Local modes (1 and 3) use block thresholds instead of the 33-pixel mean.
    hybrid: bool,
}

// Cache transition positions only: runs can be derived exactly from adjacent
// offsets, while retaining every f32 conversion at the detector call site.
// Inverse threshold images have the same transition positions, so modes 0/2
// and 1/3 share one cache each.
const MAX_ROW_CACHE_BYTES: usize = 8 * 1024 * 1024;
const ROW_CACHE_ALLOCATOR_MARGIN: usize = 256 * 1024;
// This is a fixed cache policy, independent of height or the caller's step.
// It bounds row metadata even if a future caller requests a dense schedule.
const MAX_CACHED_ROWS: usize = 1_400;

#[derive(Clone)]
struct CachedRow {
    y: usize,
    offsets: Box<[u32]>,
}

#[derive(Clone)]
pub struct RowOffsets {
    rows: Vec<CachedRow>,
    payload_bytes: usize,
    // Retained capacity is budgeted; contents are cleared and reused for the
    // packed extractor while encoding one row at a time.
    scratch: Vec<usize>,
    max_bytes: usize,
    admission_exhausted: bool,
}

impl RowOffsets {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            payload_bytes: 0,
            scratch: Vec::new(),
            max_bytes: MAX_ROW_CACHE_BYTES - ROW_CACHE_ALLOCATOR_MARGIN,
            admission_exhausted: false,
        }
    }

    #[cfg(test)]
    fn with_budget(max_bytes: usize) -> Self {
        Self {
            rows: Vec::new(),
            payload_bytes: 0,
            scratch: Vec::new(),
            max_bytes,
            admission_exhausted: false,
        }
    }

    fn row_index(&self, y: usize) -> Result<usize, usize> {
        self.rows.binary_search_by_key(&y, |row| row.y)
    }

    fn populate(&mut self, bits: &[bool], width: usize, height: usize, step: usize) {
        if self.admission_exhausted || u32::try_from(width).is_err() || step == 0 {
            return;
        }
        // `transition_offsets_into` stores both 0 and the terminal width, so
        // an alternating row requires width + 1 offsets.
        let Some(required_offsets) = width.checked_add(1) else {
            self.admission_exhausted = true;
            return;
        };
        let Some(scratch_bytes) = required_offsets.checked_mul(std::mem::size_of::<usize>()) else {
            self.admission_exhausted = true;
            return;
        };
        if scratch_bytes > self.max_bytes {
            self.admission_exhausted = true;
            return;
        }
        let metadata = self
            .rows
            .capacity()
            .saturating_mul(std::mem::size_of::<CachedRow>());
        if self
            .payload_bytes
            .checked_add(metadata)
            .and_then(|total| total.checked_add(scratch_bytes))
            .is_none_or(|total| total > self.max_bytes)
        {
            self.admission_exhausted = true;
            return;
        }
        self.scratch.clear();
        if self.scratch.capacity() < required_offsets {
            self.scratch.reserve_exact(required_offsets);
        }
        let scratch_capacity_bytes = self
            .scratch
            .capacity()
            .saturating_mul(std::mem::size_of::<usize>());
        if self
            .payload_bytes
            .checked_add(metadata)
            .and_then(|total| total.checked_add(scratch_capacity_bytes))
            .is_none_or(|total| total > self.max_bytes)
        {
            self.scratch = Vec::new();
            self.admission_exhausted = true;
            return;
        }
        for y in (0..height).step_by(step) {
            if self.row_index(y).is_ok() {
                continue;
            }
            if self.rows.len() >= MAX_CACHED_ROWS {
                self.admission_exhausted = true;
                break;
            }
            let row = &bits[y * width..(y + 1) * width];
            self.scratch.clear();
            crate::transition_offsets_into(row, &mut self.scratch);
            let payload = self
                .scratch
                .len()
                .saturating_mul(std::mem::size_of::<u32>());
            let capacity = if self.rows.len() == self.rows.capacity() {
                self.rows.capacity().max(1).saturating_mul(2)
            } else {
                self.rows.capacity()
            };
            let metadata = capacity.saturating_mul(std::mem::size_of::<CachedRow>());
            if payload
                .checked_add(self.payload_bytes)
                .and_then(|total| total.checked_add(metadata))
                .and_then(|total| total.checked_add(scratch_capacity_bytes))
                .is_none_or(|total| total > self.max_bytes)
            {
                self.admission_exhausted = true;
                break;
            }
            let Err(at) = self.row_index(y) else {
                continue;
            };
            self.rows.insert(
                at,
                CachedRow {
                    y,
                    offsets: self
                        .scratch
                        .iter()
                        .map(|&offset| u32::try_from(offset).expect("width checked above"))
                        .collect(),
                },
            );
            self.payload_bytes += payload;
        }
    }

    /// Copy a cached row's transition offsets, or calculate the exact same
    /// offsets into the caller scratch buffer after the bounded cache is full.
    ///
    /// # Panics
    ///
    /// Panics if a cached offset does not fit `usize`.
    pub fn copy_or_extract(&self, y: usize, row: &[bool], out: &mut Vec<usize>) {
        out.clear();
        if let Ok(index) = self.row_index(y) {
            out.extend(
                self.rows[index]
                    .offsets
                    .iter()
                    .map(|&offset| usize::try_from(offset).expect("u32 fits target usize")),
            );
        } else {
            crate::transition_offsets_into(row, out);
        }
    }
}

/// Reject a putative matrix finder when its neighborhood contains almost only
/// parallel edges. Both square finders and bullseyes need two edge directions.
/// Low-energy neighborhoods remain eligible for the normal template checks.
pub(crate) fn has_two_directions(
    bits: &[bool],
    width: usize,
    height: usize,
    x: f32,
    y: f32,
    radius: f32,
) -> bool {
    has_two_directions_by(&|at| bits[at], width, height, x, y, radius)
}
/// [`has_two_directions`] for pixels given by `bits(index)`, such as a threshold
/// applied lazily to gray.
pub(crate) fn has_two_directions_by(
    bits: &impl Fn(usize) -> bool,
    width: usize,
    height: usize,
    x: f32,
    y: f32,
    radius: f32,
) -> bool {
    if width < 3 || height < 3 {
        return true;
    }
    let left = (crate::numeric::f32_isize((x - radius).floor()).max(1)).cast_unsigned();
    let right = (crate::numeric::f32_isize((x + radius).ceil())
        .clamp(1, (width).cast_signed() - 1))
    .cast_unsigned();
    let top = (crate::numeric::f32_isize((y - radius).floor()).max(1)).cast_unsigned();
    let bottom = (crate::numeric::f32_isize((y + radius).ceil())
        .clamp(1, (height).cast_signed() - 1))
    .cast_unsigned();
    let step = (crate::numeric::f32_usize(radius) / 12).max(1);
    let (mut xx, mut yy, mut xy) = (0_i32, 0_i32, 0_i32);
    for y in (top..bottom).step_by(step) {
        for x in (left..right).step_by(step) {
            crate::count_finder_work(4);
            let at = y * width + x;
            let dx = i32::from(bits(at + 1)) - i32::from(bits(at - 1));
            let dy = i32::from(bits(at + width)) - i32::from(bits(at - width));
            xx += dx * dx;
            yy += dy * dy;
            xy += dx * dy;
        }
    }
    let energy = crate::numeric::f64_f32(f64::from(xx + yy));
    energy < 12.
        || crate::numeric::f64_f32(f64::from(xx - yy))
            .hypot(crate::numeric::f64_f32(f64::from(2 * xy)))
            < energy * 0.90
}
impl<'a> Images<'a> {
    #[must_use]
    pub fn new(gray: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            gray,
            width,
            height,
            cached: [const { None }; 10],
            row_offsets: [const { None }; 5],
            identical_thresholds: None,
            qr_contrast_cut: ContrastCut::Uncomputed,
            qr_upper_cut: ContrastCut::Uncomputed,
            histogram: None,
            hybrid: false,
        }
    }
    /// Thresholds whose local modes use ZXing-style block thresholds.
    #[must_use]
    pub fn new_hybrid(gray: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            hybrid: true,
            ..Self::new(gray, width, height)
        }
    }
    /// The grayscale frame the thresholds derive from.
    #[must_use]
    pub fn gray(&self) -> &'a [u8] {
        self.gray
    }
    fn histogram(&mut self) -> &[usize; 256] {
        let gray = self.gray;
        self.histogram
            .get_or_insert_with(|| Box::new(crate::histogram(gray)))
    }
    /// A second foreground split recovers low-contrast ink surrounded by a bright background.
    pub(crate) fn has_qr_contrast(&mut self) -> bool {
        if matches!(self.qr_contrast_cut, ContrastCut::Uncomputed) {
            let histogram = *self.histogram();
            let cut = otsu_cut(&histogram);
            let nested = cut.and_then(|cut| {
                let lower = &histogram[..=cut];
                let min = lower.iter().position(|&count| count > 0)?;
                let max = lower.iter().rposition(|&count| count > 0)?;
                if max - min < 6 {
                    return None;
                }
                otsu_cut(lower).map(|value| u8::try_from(value).expect("histogram has 256 bins"))
            });
            self.qr_contrast_cut = nested.map_or(ContrastCut::Unavailable, ContrastCut::Value);
            let upper = cut.and_then(|cut| {
                let values = &histogram[cut + 1..];
                let min = values.iter().position(|&count| count > 0)?;
                let max = values.iter().rposition(|&count| count > 0)?;
                if max - min < 6 {
                    return None;
                }
                otsu_cut(values)
                    .map(|value| u8::try_from(value + cut + 1).expect("histogram has 256 bins"))
            });
            self.qr_upper_cut = upper.map_or(ContrastCut::Unavailable, ContrastCut::Value);
        }
        matches!(self.qr_contrast_cut, ContrastCut::Value(_))
    }
    /// An upper foreground split recovers light ink on a darker background.
    pub(crate) fn has_qr_upper_contrast(&mut self) -> bool {
        let _ = self.has_qr_contrast();
        matches!(self.qr_upper_cut, ContrastCut::Value(_))
    }
    /// Return the checked scalar cut of foreground mode 4 or 6 without
    /// allocating threshold pixels.
    pub fn foreground_cut(&mut self, mode: usize) -> Option<u8> {
        let present = match mode {
            4 => self.has_qr_contrast(),
            6 => self.has_qr_upper_contrast(),
            _ => false,
        };
        if !present {
            return None;
        }
        match if mode == 4 {
            &self.qr_contrast_cut
        } else {
            &self.qr_upper_cut
        } {
            ContrastCut::Value(cut) => Some(*cut),
            _ => None,
        }
    }
    /// Pixel-exact equality permits omitting deterministic repeated work.
    /// Callers with adaptive proposal grouping must also check their own state.
    ///
    /// # Panics
    ///
    /// May panic if the cached dimensions are inconsistent with the grayscale buffer.
    pub fn is_duplicate(&mut self, mode: usize) -> bool {
        // A block-threshold pass scans only its local modes; computing the global
        // image just to compare would be wasted work.
        if self.hybrid {
            return false;
        }
        if mode >= 4 || mode.is_multiple_of(2) {
            return false;
        }
        if self.identical_thresholds.is_none() {
            let _ = self.get(0);
            let _ = self.get(1);
            self.identical_thresholds = Some(self.cached[0] == self.cached[1]);
        }
        self.identical_thresholds == Some(true)
    }
    /// Whether two modes give the same image. Block thresholds stand alone.
    pub(crate) fn same(&mut self, first: usize, second: usize) -> bool {
        if self.hybrid {
            return false;
        }
        let _ = self.get(first);
        let _ = self.get(second);
        self.cached[first] == self.cached[second]
    }
    /// Return global/local threshold pixels (modes 0/1) or their inverse (2/3).
    /// The QR reader additionally uses checked lower (4/5) and upper (6/7) foreground
    /// splits and the [`MIDRANGE`] threshold with its inverse.
    ///
    /// # Panics
    ///
    /// Panics if `mode` is outside the ten cached slots. Local thresholding
    /// may also panic if the dimensions are inconsistent with the grayscale buffer.
    #[must_use]
    pub fn get(&mut self, mode: usize) -> &[bool] {
        if self.cached[mode].is_none() {
            let image: Vec<bool> = if mode == 4 || mode == 6 {
                let ContrastCut::Value(cut) = (if mode == 4 {
                    self.qr_contrast_cut
                } else {
                    self.qr_upper_cut
                }) else {
                    unreachable!("QR contrast availability checked before use");
                };
                self.gray.iter().map(|&pixel| pixel <= cut).collect()
            } else if mode == MIDRANGE {
                crate::qr_detect::binarize_midrange(self.gray, self.width, self.height)
            } else if mode == 5 || mode == 7 || mode == MIDRANGE + 1 {
                self.get(mode - 1).iter().map(|bit| !*bit).collect()
            } else if mode == 1 && self.hybrid {
                crate::qr_detect::binarize_hybrid(self.gray, self.width, self.height)
            } else if mode == 0 {
                // Equal to `binarize(.., false)`, with the frame counts kept
                // for the foreground cuts.
                let count = self.gray.len();
                let cut = otsu_cut_or(self.histogram(), count, 128);
                let cut = u8::try_from(cut).expect("histogram has 256 bins");
                self.gray.iter().map(|&pixel| pixel <= cut).collect()
            } else if mode == 1 {
                crate::qr_detect::binarize(self.gray, self.width, self.height, true)
            } else {
                self.get(mode - 2).iter().map(|b| !*b).collect()
            };
            self.cached[mode] = Some(std::sync::Arc::new(image));
        }
        self.cached[mode].as_deref().unwrap()
    }

    /// Compute the four base thresholds (modes 0-3) with the local chain on a second
    /// thread. Each image equals what [`Self::get`] computes on demand.
    ///
    /// # Panics
    ///
    /// Panics if the threshold thread panics.
    #[cfg(not(target_family = "wasm"))]
    pub fn prefill_parallel(&mut self) {
        if self.cached[..4].iter().all(Option::is_some) {
            return;
        }
        let (gray, width, height) = (self.gray, self.width, self.height);
        let invert = |image: &[bool]| std::sync::Arc::new(image.iter().map(|b| !*b).collect());
        let chain = |local: bool| {
            let image = std::sync::Arc::new(if local && self.hybrid {
                crate::qr_detect::binarize_hybrid(gray, width, height)
            } else {
                crate::qr_detect::binarize(gray, width, height, local)
            });
            let inverse = invert(&image);
            (image, inverse)
        };
        let ((global, global_inverse), (local, local_inverse)) = std::thread::scope(|scope| {
            let local = std::thread::Builder::new()
                .spawn_scoped(scope, || chain(true))
                .ok();
            let global = chain(false);
            let local = local.map_or_else(
                || chain(true),
                |h| h.join().expect("threshold thread panicked"),
            );
            (global, local)
        });
        self.cached[0] = Some(global);
        self.cached[1] = Some(local);
        self.cached[2] = Some(global_inverse);
        self.cached[3] = Some(local_inverse);
    }

    /// Return threshold pixels plus lazily populated transition rows. The
    /// requested `step` adds only its missing rows; cache budget exhaustion
    /// leaves later rows to the exact uncached extraction path.
    ///
    /// # Panics
    ///
    /// Has the same dimension and mode requirements as [`Self::get`].
    pub fn get_with_runs(&mut self, mode: usize, step: usize) -> (&[bool], &RowOffsets) {
        let _ = self.get(mode);
        let base = if mode >= 4 {
            2 + (mode - 4) / 2
        } else {
            mode % 2
        };
        let (width, height) = (self.width, self.height);
        let (cached, row_offsets) = (&self.cached, &mut self.row_offsets);
        let bits = cached[mode].as_deref().map(Vec::as_slice).unwrap();
        let offsets = row_offsets[base].get_or_insert_with(RowOffsets::new);
        offsets.populate(bits, width, height, step);
        (bits, offsets)
    }
}

/// The Otsu cut of `histogram`: the first bin that maximizes the
/// between-class variance with that bin in the lower class, or `None` when no
/// split separates two nonempty classes.
#[must_use]
pub fn otsu_cut(histogram: &[usize]) -> Option<usize> {
    let cut = otsu_cut_or(histogram, histogram.iter().sum(), usize::MAX);
    (cut != usize::MAX).then_some(cut)
}

/// [`otsu_cut`] for a histogram whose total `count` the caller already knows,
/// returning `fallback` when no split separates two nonempty classes. Sums are
/// exact integers, so the scores equal a floating-point accumulation.
pub(crate) fn otsu_cut_or(histogram: &[usize], count: usize, fallback: usize) -> usize {
    let sum: u64 = histogram
        .iter()
        .enumerate()
        .map(|(i, &n)| i as u64 * n as u64)
        .sum();
    let mut mass = 0;
    let mut left = 0u64;
    let mut best = 0.;
    let mut cut = fallback;
    for (i, &n) in histogram.iter().enumerate() {
        // Empty bins repeat the exact same masses, means and score; they
        // cannot improve the strict maximum or move its first threshold.
        if n == 0 {
            continue;
        }
        mass += n;
        left += n as u64 * i as u64;
        if mass == 0 || mass == count {
            continue;
        }
        let delta = crate::numeric::u64_f64(left) / crate::numeric::usize_f64(mass)
            - crate::numeric::u64_f64(sum - left) / crate::numeric::usize_f64(count - mass);
        let score = crate::numeric::usize_f64(mass)
            * crate::numeric::usize_f64(count - mass)
            * delta
            * delta;
        if score > best {
            best = score;
            cut = i;
        }
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::{CachedRow, Images, RowOffsets};

    fn uncached(row: &[bool]) -> Vec<usize> {
        let mut offsets = Vec::new();
        crate::transition_offsets_into(row, &mut offsets);
        offsets
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn parallel_prefill_matches_lazy_thresholds() {
        for (width, height) in [(19, 17), (40, 40), (97, 61)] {
            let gray: Vec<u8> = (0..width * height)
                .map(|i| u8::try_from((i * 37 + (i / width) * 11) % 256).unwrap())
                .collect();
            for hybrid in [false, true] {
                let create = if hybrid {
                    Images::new_hybrid
                } else {
                    Images::new
                };
                let mut lazy = create(&gray, width, height);
                let mut prefilled = create(&gray, width, height);
                prefilled.prefill_parallel();
                for mode in 0..4 {
                    assert_eq!(
                        lazy.get(mode),
                        prefilled.get(mode),
                        "{width} x {height}, hybrid {hybrid}, mode {mode}"
                    );
                }
                assert_eq!(lazy.is_duplicate(1), prefilled.is_duplicate(1));
            }
        }
    }

    #[test]
    fn transition_cache_matches_inverse_and_differing_steps() {
        let gray = vec![
            0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 0, 255,
            255, 0, 255,
        ];
        let mut images = Images::new(&gray, 4, 6);
        let (global, rows) = images.get_with_runs(0, 2);
        let global = global.to_vec();
        let mut offsets = Vec::new();
        for y in (0..6).step_by(2) {
            rows.copy_or_extract(y, &global[y * 4..(y + 1) * 4], &mut offsets);
            assert_eq!(offsets, uncached(&global[y * 4..(y + 1) * 4]));
        }
        let (inverse, rows) = images.get_with_runs(2, 3);
        let inverse = inverse.to_vec();
        assert_eq!(inverse, global.iter().map(|bit| !bit).collect::<Vec<_>>());
        assert!(rows.row_index(3).is_ok());
        for y in 0..6 {
            rows.copy_or_extract(y, &inverse[y * 4..(y + 1) * 4], &mut offsets);
            assert_eq!(offsets, uncached(&inverse[y * 4..(y + 1) * 4]));
        }
    }

    #[test]
    fn budget_exhaustion_uses_exact_uncached_offsets() {
        let row = [false, true, false, true, false, true, false, true];
        let mut rows = RowOffsets::with_budget(row.len() * std::mem::size_of::<usize>());
        rows.populate(&row, row.len(), 1, 1);
        assert!(rows.admission_exhausted);
        let mut offsets = Vec::new();
        rows.copy_or_extract(0, &row, &mut offsets);
        assert_eq!(offsets, uncached(&row));
    }

    #[test]
    fn alternating_rows_reserve_the_terminal_offset_before_admission() {
        let row = [false, true, false, true, false, true, false, true];
        let budget = row.len() * std::mem::size_of::<usize>()
            + (row.len() + 1) * std::mem::size_of::<u32>()
            + std::mem::size_of::<CachedRow>();
        let mut rows = RowOffsets::with_budget(budget);
        rows.populate(&row, row.len(), 1, 1);
        let retained = rows.payload_bytes
            + rows.rows.capacity() * std::mem::size_of::<CachedRow>()
            + rows.scratch.capacity() * std::mem::size_of::<usize>();
        assert!(retained <= budget);
        let mut offsets = Vec::new();
        rows.copy_or_extract(0, &row, &mut offsets);
        assert_eq!(offsets, uncached(&row));
    }
}

#[cfg(test)]
mod foreground_tests {
    #[test]
    fn global_mode_equals_the_global_binarize_in_either_order() {
        let mut state = 7_u32;
        for (width, height) in [(0, 0), (8, 8), (40, 30), (97, 41)] {
            let pixels: Vec<u8> = (0..width * height)
                .map(|i| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let base = if (i / 7) % 2 == 0 { 60 } else { 180 };
                    base + (state >> 27).to_le_bytes()[0]
                })
                .collect();
            let reference = crate::qr_detect::binarize(&pixels, width, height, false);
            let mut images = super::Images::new(&pixels, width, height);
            assert_eq!(images.get(0), reference);
            let mut images = super::Images::new(&pixels, width, height);
            let _ = images.has_qr_contrast();
            assert_eq!(images.get(0), reference);
        }
    }
    #[test]
    fn two_tone_inputs_have_no_new_foreground_split() {
        for value in [0u8, 127, 255] {
            let pixels = vec![value; 64];
            let mut images = super::Images::new(&pixels, 8, 8);
            assert!(!images.has_qr_contrast());
            assert!(!images.has_qr_upper_contrast());
        }
        let pixels: Vec<_> = (0..64).map(|i| if i % 2 == 0 { 0 } else { 255 }).collect();
        let mut images = super::Images::new(&pixels, 8, 8);
        assert!(!images.has_qr_contrast());
        assert!(!images.has_qr_upper_contrast());
    }
    #[test]
    fn lower_and_upper_splits_keep_independent_inverse_run_caches() {
        let pixels: Vec<_> = (0..64)
            .map(|i| [0, 10, 20, 30, 220, 230, 240, 250][i % 8])
            .collect();
        let mut images = super::Images::new(&pixels, 8, 8);
        assert!(images.has_qr_contrast());
        assert!(images.has_qr_upper_contrast());
        let lower = images.get(4).to_vec();
        let upper = images.get(6).to_vec();
        assert_ne!(lower, upper);
        for (mode, bits) in [(4, lower), (6, upper)] {
            let (normal, rows) = images.get_with_runs(mode, 2);
            assert_eq!(normal, bits);
            let mut offsets = Vec::new();
            rows.copy_or_extract(0, &bits[..8], &mut offsets);
            let (inverse, rows) = images.get_with_runs(mode + 1, 3);
            assert_eq!(inverse, bits.iter().map(|bit| !*bit).collect::<Vec<_>>());
            let mut inverted_offsets = Vec::new();
            rows.copy_or_extract(0, &inverse[..8], &mut inverted_offsets);
            assert_eq!(offsets, inverted_offsets);
        }
    }
}
