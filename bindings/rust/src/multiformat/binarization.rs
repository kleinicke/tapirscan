//! Lazy frame-wide threshold cache shared by opt-in matrix localizers.
//! A disabled format adds no thresholding work.
use crate::multiformat::numeric::{f32_isize, f32_usize, f64_f32, u64_f64, usize_f64, usize_u32};
use crate::multiformat::patches::{Patch, patches};
use crate::multiformat::{count_finder_work, finder_budget, qr_detect, transition_offsets_into};

#[derive(Clone, Copy)]
enum ContrastCut {
    Uncomputed,
    Unavailable,
    Value(u8),
}

type Finders = (Vec<qr_detect::Finder>, bool);

#[derive(Clone)]
pub struct Images<'a> {
    gray: &'a [u8],
    width: usize,
    height: usize,
    // Shared so that clones (one per parallel reader) do not copy the images.
    cached: [Option<std::sync::Arc<Vec<bool>>>; 8],
    row_offsets: [Option<std::sync::Arc<RowOffsets>>; 4],
    finders: [Option<std::sync::Arc<Finders>>; 8],
    identical_thresholds: Option<bool>,
    qr_contrast_cut: ContrastCut,
    qr_upper_cut: ContrastCut,
}

/// The places where the rows of a threshold image that the finders scan change color, as
/// [`crate::transition_offsets_into`] gives them. An image and its inverse share them.
/// They take about as much memory as the image at most: only noise has more, and its lower
/// rows are extracted again.
pub struct RowOffsets {
    /// The rows are this far apart.
    step: usize,
    /// Where the offsets of each row begin, and where those of the last one end.
    starts: Vec<usize>,
    offsets: Vec<u32>,
}

impl RowOffsets {
    pub(crate) fn new(bits: &[bool], width: usize, height: usize) -> Self {
        let step = finder_budget::row_step(width, height);
        let mut rows = Self {
            step,
            starts: vec![0],
            offsets: Vec::new(),
        };
        let mut row = Vec::new();
        for y in (0..height).step_by(step) {
            if rows.offsets.len() > bits.len() / size_of::<u32>() {
                break;
            }
            transition_offsets_into(&bits[y * width..(y + 1) * width], &mut row);
            let places = row.iter().map(|&place| usize_u32(place));
            rows.offsets.extend(places);
            rows.starts.push(rows.offsets.len());
        }
        rows
    }

    /// The offsets of row `y`, extracted from its pixels `row` if they are not stored.
    pub fn copy_or_extract(&self, y: usize, row: &[bool], out: &mut Vec<usize>) {
        let at = y / self.step;
        if y.is_multiple_of(self.step) && at + 1 < self.starts.len() {
            let places = &self.offsets[self.starts[at]..self.starts[at + 1]];
            out.clear();
            out.extend(places.iter().map(|&place| place as usize));
        } else {
            transition_offsets_into(row, out);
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
    if width < 3 || height < 3 {
        return true;
    }
    let left = (f32_isize((x - radius).floor()).max(1)).cast_unsigned();
    let right =
        (f32_isize((x + radius).ceil()).clamp(1, (width).cast_signed() - 1)).cast_unsigned();
    let top = (f32_isize((y - radius).floor()).max(1)).cast_unsigned();
    let bottom =
        (f32_isize((y + radius).ceil()).clamp(1, (height).cast_signed() - 1)).cast_unsigned();
    let step = (f32_usize(radius) / 12).max(1);
    let (mut xx, mut yy, mut xy) = (0_i32, 0_i32, 0_i32);
    for y in (top..bottom).step_by(step) {
        for x in (left..right).step_by(step) {
            count_finder_work(4);
            let at = y * width + x;
            let dx = i32::from(bits[at + 1]) - i32::from(bits[at - 1]);
            let dy = i32::from(bits[at + width]) - i32::from(bits[at - width]);
            xx += dx * dx;
            yy += dy * dy;
            xy += dx * dy;
        }
    }
    let energy = f64_f32(f64::from(xx + yy));
    energy < 12. || f64_f32(f64::from(xx - yy)).hypot(f64_f32(f64::from(2 * xy))) < energy * 0.90
}
impl<'a> Images<'a> {
    pub fn new(gray: &'a [u8], width: usize, height: usize) -> Self {
        Self {
            gray,
            width,
            height,
            cached: [const { None }; 8],
            row_offsets: [const { None }; 4],
            finders: [const { None }; 8],
            identical_thresholds: None,
            qr_contrast_cut: ContrastCut::Uncomputed,
            qr_upper_cut: ContrastCut::Uncomputed,
        }
    }
    /// The grayscale frame the thresholds derive from.
    pub fn gray(&self) -> &'a [u8] {
        self.gray
    }
    /// Counts of the gray levels on the rows that the finders scan.
    fn histogram(&self) -> [usize; 256] {
        let step = finder_budget::row_step(self.width, self.height);
        let rows = self.gray.chunks(self.width.max(1)).step_by(step);
        crate::multiformat::histogram(&rows.collect::<Vec<_>>().concat())
    }
    /// A second foreground split recovers low-contrast ink surrounded by a bright background.
    pub(crate) fn has_qr_contrast(&mut self) -> bool {
        if matches!(self.qr_contrast_cut, ContrastCut::Uncomputed) {
            let histogram = self.histogram();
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
    /// Whether the frame has the foreground split of mode 4 or 6.
    pub(crate) fn has_split(&mut self, mode: usize) -> bool {
        if mode < 6 {
            self.has_qr_contrast()
        } else {
            self.has_qr_upper_contrast()
        }
    }
    /// Pixel-exact equality permits omitting deterministic repeated work.
    /// Callers with adaptive proposal grouping must also check their own state.
    ///
    /// # Panics
    ///
    /// May panic if the cached dimensions are inconsistent with the grayscale buffer.
    pub fn is_duplicate(&mut self, mode: usize) -> bool {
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
    /// Whether two modes give the same image.
    pub(crate) fn same(&mut self, first: usize, second: usize) -> bool {
        let _ = self.get(first);
        let _ = self.get(second);
        self.cached[first] == self.cached[second]
    }
    /// Return global/local threshold pixels (modes 0/1) or their inverse (2/3).
    /// The global one follows the light, see [`crate::qr_detect::binarize_midrange`]. The
    /// QR reader additionally uses checked lower (4/5) and upper (6/7) foreground splits.
    ///
    /// # Panics
    ///
    /// Panics if `mode` is outside the eight cached slots. Local thresholding
    /// may also panic if the dimensions are inconsistent with the grayscale buffer.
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
            } else if mode == 5 || mode == 7 {
                self.get(mode - 1).iter().map(|bit| !*bit).collect()
            } else if mode == 0 {
                qr_detect::binarize_midrange(self.gray, self.width, self.height)
            } else if mode == 1 {
                qr_detect::binarize(self.gray, self.width, self.height)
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
    pub fn prefill_parallel(&mut self) {
        if self.cached[..4].iter().all(Option::is_some) {
            return;
        }
        let (gray, width, height) = (self.gray, self.width, self.height);
        let invert = |image: &[bool]| std::sync::Arc::new(image.iter().map(|b| !*b).collect());
        let chain = |local: bool| {
            let image = std::sync::Arc::new(if local {
                qr_detect::binarize(gray, width, height)
            } else {
                qr_detect::binarize_midrange(gray, width, height)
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

    /// Threshold pixels with the transitions of the rows that the finders scan.
    ///
    /// # Panics
    ///
    /// Has the same dimension and mode requirements as [`Self::get`].
    pub fn get_with_runs(&mut self, mode: usize) -> (&[bool], &RowOffsets) {
        let _ = self.get(mode);
        let base = if mode >= 4 {
            2 + (mode - 4) / 2
        } else {
            mode % 2
        };
        let bits = self.cached[mode].as_deref().unwrap();
        let rows = self.row_offsets[base]
            .get_or_insert_with(|| RowOffsets::new(bits, self.width, self.height).into());
        (bits, rows)
    }

    /// The four-connected patches of the set pixels of a mode.
    pub(crate) fn patches(&mut self, mode: usize) -> Vec<Patch> {
        let (width, height) = (self.width, self.height);
        let (bits, rows) = self.get_with_runs(mode);
        patches(height, |y, offsets| {
            let row = &bits[y * width..][..width];
            rows.copy_or_extract(y, row, offsets);
            row.first() == Some(&true)
        })
    }

    /// The QR finder patterns of a mode, which the QR and rMQR readers share, and whether
    /// the search for them was cut short.
    pub(crate) fn finders(&mut self, mode: usize) -> std::sync::Arc<Finders> {
        if self.finders[mode].is_none() {
            let (width, height) = (self.width, self.height);
            let (bits, rows) = self.get_with_runs(mode);
            let found = qr_detect::finders_with_rows(bits, width, height, rows);
            self.finders[mode] = Some(std::sync::Arc::new(found));
        }
        self.finders[mode].clone().unwrap()
    }
}

/// `gray` for the modes 0 and 1 of [`Images`], where symbols are dark, or its inverse for the
/// modes 2 and 3, made once in `inverted`.
pub(crate) fn dark_ink<'a>(gray: &'a [u8], mode: usize, inverted: &'a mut Vec<u8>) -> &'a [u8] {
    if mode < 2 {
        return gray;
    }
    if inverted.is_empty() {
        inverted.extend(gray.iter().map(|level| 255 - level));
    }
    inverted
}

/// The Otsu cut of `histogram`: the first bin that maximizes the
/// between-class variance with that bin in the lower class, or `None` when no
/// split separates two nonempty classes.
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
        let delta = u64_f64(left) / usize_f64(mass) - u64_f64(sum - left) / usize_f64(count - mass);
        let score = usize_f64(mass) * usize_f64(count - mass) * delta * delta;
        if score > best {
            best = score;
            cut = i;
        }
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::Images;
    use crate::multiformat::transition_offsets_into;

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn parallel_prefill_matches_lazy_thresholds() {
        for (width, height) in [(19, 17), (40, 40), (97, 61)] {
            let gray: Vec<u8> = (0..width * height)
                .map(|i| u8::try_from((i * 37 + (i / width) * 11) % 256).unwrap())
                .collect();
            let mut lazy = Images::new(&gray, width, height);
            let mut prefilled = Images::new(&gray, width, height);
            prefilled.prefill_parallel();
            for mode in 0..4 {
                assert_eq!(
                    lazy.get(mode),
                    prefilled.get(mode),
                    "{width} x {height}, mode {mode}"
                );
            }
            assert_eq!(lazy.is_duplicate(1), prefilled.is_duplicate(1));
        }
    }

    #[test]
    fn stored_and_extracted_rows_match_the_pixels_of_both_inverses() {
        // The second frame is so tall that the finders skip rows, and so narrow that the
        // offsets of the rest take more memory than the frame.
        for (width, height) in [(9, 6), (3, 1300), (1, 1)] {
            let gray: Vec<u8> = (0..width * height)
                .map(|i| u8::try_from(i * i * 7 % 251).unwrap())
                .collect();
            let mut images = Images::new(&gray, width, height);
            for mode in 0..4 {
                let (bits, rows) = images.get_with_runs(mode);
                assert!(rows.offsets.len() <= gray.len() / 4 + width + 1);
                let (mut offsets, mut expected) = (Vec::new(), Vec::new());
                for (y, row) in bits.chunks(width).enumerate() {
                    transition_offsets_into(row, &mut expected);
                    rows.copy_or_extract(y, row, &mut offsets);
                    assert_eq!(offsets, expected);
                }
            }
        }
    }
}

#[cfg(test)]
mod foreground_tests {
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
    fn splits_come_from_the_rows_that_the_finders_scan() {
        // Every other row of so tall a frame is scanned.
        let levels = [0, 10, 20, 30, 220, 230, 240, 250];
        let pixels = |skipped: u8| -> Vec<u8> {
            let rows = (0..1300).flat_map(|y| levels.map(|v| if y % 2 == 0 { v } else { skipped }));
            rows.collect()
        };
        let frames = [30, 128].map(pixels);
        let [mut first, mut second] =
            [&frames[0], &frames[1]].map(|pixels| super::Images::new(pixels, 8, 1300));
        for mode in [4, 6] {
            assert!(first.has_split(mode) && second.has_split(mode));
            assert_eq!(first.get(mode)[..8], second.get(mode)[..8]);
        }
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
            let (normal, rows) = images.get_with_runs(mode);
            assert_eq!(normal, bits);
            let mut offsets = Vec::new();
            rows.copy_or_extract(0, &bits[..8], &mut offsets);
            let (inverse, rows) = images.get_with_runs(mode + 1);
            assert_eq!(inverse, bits.iter().map(|bit| !*bit).collect::<Vec<_>>());
            let mut inverted_offsets = Vec::new();
            rows.copy_or_extract(0, &inverse[..8], &mut inverted_offsets);
            assert_eq!(offsets, inverted_offsets);
        }
    }
}
