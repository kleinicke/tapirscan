//! Runs the matrix readers, and groups of formats, on threads of their own where that is allowed.
use crate::multiformat::matrix_readers::{self, Reader, Run};
use crate::multiformat::{Request, Scan, binarization, regions};

/// Stack for reader threads, sized like a typical main-thread stack.
const READER_STACK: usize = 8 << 20;

/// The results of `work` for `items`, in their order. The last item runs on this thread, like
/// those whose own thread cannot start.
fn on_threads<I: Copy + Send, T: Send>(items: &[I], work: &(impl Fn(I) -> T + Sync)) -> Vec<T> {
    let Some((&last, rest)) = items.split_last() else {
        return Vec::new();
    };
    std::thread::scope(|scope| {
        let start = |&item| {
            let thread = std::thread::Builder::new().stack_size(READER_STACK);
            thread
                .spawn_scoped(scope, move || work(item))
                .map_err(|_| item)
        };
        let pending: Vec<_> = rest.iter().map(start).collect();
        let tail = work(last);
        let finish = |handle: Result<std::thread::ScopedJoinHandle<'_, T>, I>| match handle {
            Ok(handle) => handle.join().expect("reader thread panicked"),
            Err(item) => work(item),
        };
        let mut results: Vec<T> = pending.into_iter().map(finish).collect();
        results.push(tail);
        results
    })
}

/// Run several readers concurrently, each with private regions and binarization.
///
/// Readers only add regions, merging within their own format, and PDF417 reads
/// back only PDF417 regions. Concatenating the private regions in reader order
/// therefore equals the shared sequence, unless the shared 256-region cap would
/// have dropped one; that case returns `None` and the caller runs sequentially.
fn parallel_readers(
    readers: &[Reader],
    image: &[u8],
    size: [usize; 2],
    request: Request,
) -> Option<Run> {
    // The base thresholds every grid reader starts from are computed once and
    // shared read-only (cloning the cache shares the images); binarization is
    // deterministic, so each reader sees what a fresh cache would compute.
    let mut shared = binarization::Images::new(image, size[0], size[1]);
    // A second thresholding thread pays off from about one megapixel.
    if size[0] * size[1] >= 1 << 20 {
        shared.prefill_parallel();
    } else {
        for mode in 0..4 {
            let _ = shared.get(mode);
        }
    }
    let _ = shared.is_duplicate(1);
    let runs = on_threads(readers, &|reader| {
        let binary_images = &mut shared.clone();
        matrix_readers::read_all(&[reader], image, size, request, false, binary_images)
    });
    let stop_on_read = STOP_ON_READ.with(std::cell::Cell::get);
    let (mut reads, mut limited, mut merged) = Run::default();
    for (mut found, stopped, regions) in runs {
        if stop_on_read && !reads.is_empty() {
            break;
        }
        reads.append(&mut found);
        limited |= stopped;
        merged.limited |= regions.limited;
        merged.candidates.extend(regions.candidates);
    }
    (merged.candidates.len() <= regions::MAX_CANDIDATES).then_some((reads, limited, merged))
}

thread_local! {
    static PARALLEL: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static STOP_ON_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `body` so that a group of readers reports nothing after the first one with a read,
/// and those that run one after another stop there. Only a first-hit scan wants this.
pub(crate) fn stopping_on_read<T>(body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            STOP_ON_READ.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(STOP_ON_READ.with(|cell| cell.replace(true)));
    body()
}

/// Run `body` with threading allowed or not for scans started on this thread.
///
/// The scanner's `parallel` option reaches the deeply nested reader calls through
/// this setting, which is on for the threads spawned here.
pub(crate) fn with_parallel<T>(allowed: bool, body: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PARALLEL.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(PARALLEL.with(|cell| cell.replace(allowed)));
    body()
}

/// Whether several matrix readers, and the groups of [`concurrent`], run on separate
/// threads: when the scan allows it and the host has more than one core.
pub(crate) fn parallel_enabled() -> bool {
    static MULTI_CORE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(not(target_family = "wasm"))
        && PARALLEL.with(std::cell::Cell::get)
        && *MULTI_CORE
            .get_or_init(|| std::thread::available_parallelism().is_ok_and(|cores| cores.get() > 1))
}

/// Run `scan` for each format group, concurrently on multi-core hosts. Groups are
/// independent scans of the same pixels, so results equal the sequential order.
pub(crate) fn concurrent(
    groups: &[(u64, usize)],
    scan: &(dyn Fn(u64, usize) -> Scan + Sync),
) -> Vec<Scan> {
    concurrent_until(groups, scan, |_| false)
}

/// [`concurrent`] up to the first scan that is the `last` one: threads scan the further groups,
/// too, but these are left out.
pub(crate) fn concurrent_until(
    groups: &[(u64, usize)],
    scan: &(dyn Fn(u64, usize) -> Scan + Sync),
    last: impl Fn(&Scan) -> bool,
) -> Vec<Scan> {
    let scan = |(selected, level)| scan(selected, level);
    let mut found = Vec::new();
    let mut ends = |scan: Scan| {
        let is_last = last(&scan);
        found.push(scan);
        is_last
    };
    if parallel_enabled() {
        // Callers put their heaviest group last.
        on_threads(groups, &scan).into_iter().any(&mut ends);
    } else {
        groups.iter().copied().map(scan).any(&mut ends);
    }
    found
}

/// Scan the matrix readers of `request`. On one thread they use `binary_images`, a threshold
/// cache of the same `image` that other reader groups of the frame share.
pub(crate) fn scan(
    image: &[u8],
    size: [usize; 2],
    request: Request,
    binary_images: &mut binarization::Images<'_>,
) -> Scan {
    scan_with(image, size, request, parallel_enabled(), binary_images)
}

fn scan_with(
    image: &[u8],
    size: [usize; 2],
    request: Request,
    allow_parallel: bool,
    binary_images: &mut binarization::Images<'_>,
) -> Scan {
    let readers = matrix_readers::selected(request.mask);
    let parallel = if readers.len() > 1 && allow_parallel {
        parallel_readers(&readers, image, size, request)
    } else {
        None
    };
    let (reads, limited, regions) = parallel.unwrap_or_else(|| {
        let stop_on_read = STOP_ON_READ.with(std::cell::Cell::get);
        matrix_readers::read_all(&readers, image, size, request, stop_on_read, binary_images)
    });
    Scan::of(reads, regions, limited)
}

#[cfg(test)]
mod tests {
    use super::{concurrent, concurrent_until, scan_with, with_parallel};
    use crate::Format;
    use crate::multiformat::formats::{AZTEC, DATA_MATRIX, MAXI_CODE, PDF417, QR_CODE};
    use crate::multiformat::{Detection, Scan, binarization};
    use crate::scanner::Effort;

    fn report(scan: &Scan) -> String {
        format!(
            "{:?}",
            (
                scan.barcodes
                    .iter()
                    .map(|read| (&read.format, &read.text, read.polygon, read.support))
                    .collect::<Vec<_>>(),
                scan.regions
                    .iter()
                    .map(|region| (&region.format, region.polygon, region.support))
                    .collect::<Vec<_>>(),
                scan.unfinished,
            )
        )
    }

    #[test]
    fn concurrent_groups_keep_their_order() {
        let scan = |selected: u64, level: usize| Scan {
            barcodes: vec![Detection::new(
                Format::QrCode,
                format!("{selected} {level}"),
                [[0.; 2]; 4],
                1,
                0.,
            )],
            ..Scan::default()
        };
        let texts = |groups: &[(u64, usize)]| -> Vec<_> {
            let scans = concurrent(groups, &scan).into_iter();
            scans.map(|mut scan| scan.barcodes.remove(0).text).collect()
        };
        let groups = [(7, 1), (2, 0), (5, 3)];
        assert_eq!(texts(&groups), ["7 1", "2 0", "5 3"]);
        assert_eq!(texts(&groups[..1]), ["7 1"]);
        assert!(concurrent(&[], &scan).is_empty());
        // Up to the scan of the group 2, with threads and without.
        for parallel in [true, false] {
            let ends = |scan: &Scan| scan.barcodes[0].text == "2 0";
            let scans = with_parallel(parallel, || concurrent_until(&groups, &scan, ends));
            assert_eq!(scans.len(), 2);
        }
    }

    #[test]
    fn parallel_readers_match_the_sequential_scan() {
        let (width, height) = (320, 240);
        let mut state = 0x9e37_79b9_u32;
        let mut images = vec![vec![255; width * height], vec![0; width * height]];
        // Blocky noise yields many candidate regions, including past the shared cap.
        for block in [1, 3, 8] {
            let mut image = vec![0; width * height];
            for (i, pixel) in image.iter_mut().enumerate() {
                let (x, y) = (i % width / block, i / width / block);
                let (x, y) = (u32::try_from(x).unwrap(), u32::try_from(y).unwrap());
                let mut v = state ^ x.wrapping_mul(0x85eb_ca6b) ^ y.wrapping_mul(0xc2b2_ae35);
                v ^= v >> 15;
                *pixel = if v & 1 == 0 { 0 } else { 255 };
            }
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            images.push(image);
        }
        for image in &images {
            let fresh = || binarization::Images::new(image, width, height);
            for effort in [Effort::Low, Effort::Medium] {
                for mask in [
                    QR_CODE | DATA_MATRIX,
                    QR_CODE | DATA_MATRIX | AZTEC | MAXI_CODE | PDF417,
                    DATA_MATRIX | PDF417,
                ] {
                    let request = effort.request(mask, 1);
                    let scan = |parallel| {
                        let size = [width, height];
                        report(&scan_with(image, size, request, parallel, &mut fresh()))
                    };
                    assert_eq!(scan(true), scan(false), "{effort:?} mask {mask}");
                }
            }
        }
    }
}
