# Native bindings

C, C++, Python, Java, Swift, Android and Dart share the public Rust `Scanner` through native ABI 8.
One shared library, built with `python3 scripts/build_native.py`, contains every
effort mode; every binding selects the mode when it creates a scanner.
The header is [`tapirscan.h`](../bindings/c/include/tapirscan.h). Format bits and
groups are generated from `config/formats.json` into `tapirscan_formats.h`,
the C++, Java, Swift, Android and Dart `Format` types; content kinds from
`config/content_kinds.json` into `tapirscan_content_kinds.h` and the `ContentKind`
of every binding that parses content (Dart does not).

Per-binding guides: [C](../bindings/c/README.md), [C++](../bindings/cpp/README.md),
[Java](../bindings/java/README.md), [Python](../bindings/python/README.md),
[Swift](../bindings/swift/README.md), [Android](../bindings/android/README.md) and
[Dart/Flutter](../bindings/flutter/README.md) (the last three are previews).
Shared semantics (support, undecoded regions, image limits) are in
[API design](API_DESIGN.md); the raw WebAssembly adapter has its own ABI in
[bindings/wasm](../bindings/wasm/README.md).

## Result fields

Scanner options are mode, formats, supplement policy and `parallel`; per-call options are
formats and stopping after the first barcode (`scan_first` in Python). Variable-length C fields are copied into caller buffers with
explicit lengths and preserve embedded NUL bytes. The three characters of the
[symbology identifier](FORMATS.md#symbology-identifiers) are such a field in C
(`TAPIRSCAN_FIELD_SYMBOLOGY_IDENTIFIER`) and an optional string elsewhere. This table is the single
reference for naming differences.

| Language   | Values                              | Best                  | Rect                 | Elapsed                        | Image size                           | Errors                                                |
| ---------- | ----------------------------------- | --------------------- | -------------------- | ------------------------------ | ------------------------------------ | ----------------------------------------------------- |
| C          | `tapirscan_result_copy` per barcode | none                  | none (use `polygon`) | `tapirscan_summary.elapsed_ms` | `tapirscan_summary.width`, `.height` | `tapirscan_status` return, optional `tapirscan_error` |
| C++        | `values()`                          | `best()` (pointer)    | `rect()` → `Rect`    | `elapsed_ms`                   | `width`, `height`                    | `tapirscan::Error` (`code`)                           |
| Java       | `values()`                          | `best()` (`Optional`) | `rect()` → `Rect`    | `elapsedMs()`                  | `width()`, `height()`                | `ScannerException` (`code`)                           |
| Swift      | `values`                            | `best` (optional)     | `rect` → `Rect`      | `elapsedMs`                    | `width`, `height`                    | `TapirscanError` (`code`, `status`)                   |
| Android    | `values()`                          | `best()` (`Optional`) | `rect()` → `Rect`    | `elapsedMs()`                  | `width()`, `height()`                | `ScannerException` (`code`)                           |
| Dart       | `values`                            | `best` (nullable)     | `rect` → `PixelRect` | none (no `inspect`)            | none (no `inspect`)                  | `ScannerException` (`code`, `status`)                 |
| Rust       | `values()`                          | `best()` (`Option`)   | `rect()` → `Rect`    | `elapsed` (`Duration`)         | `image_size` (`[width, height]`)     | `tapirscan::Error`                                    |
| Python     | `values`                            | none; sorted          | `rect`               | `elapsed_ms`                   | `image_size`                         | `ImageError`, `ScannerError` (`status`)               |
| JavaScript | `values`                            | `best`                | `rect`               | `elapsedMs`                    | `imageSize`                          | `ScannerError`                                        |

Dart's `scan` is asynchronous and `scanSync` blocks; see
[blocking and async](API_DESIGN.md#blocking-and-async).

The groups `1D` and `2D` of Python and JavaScript are `ONE_D` and `TWO_D` in Rust, Java and
Kotlin, `one_d()` and `two_d()` in C++, `oneD` and `twoD` in Swift and Dart, and
`TAPIRSCAN_FORMATS_1D` and `TAPIRSCAN_FORMATS_2D` in C. Python's enum of formats is `BarcodeFormat`; there, `Format` is the type of their names.

`Rect` (`PixelRect` in Dart, apart from Flutter's `Rect`) has integer `left`,
`top`, `width` and `height` in every language that provides it.

## Threading and ownership

Input is borrowed for the duration of a call. Calls on one scanner serialize, except
in Python; separate scanners run concurrently; each scan runs its formats on separate
threads unless the scanner's `parallel` option is off. Results are independently owned. In C each
result and scanner must be destroyed; the other bindings release them through
destructors, `close` or `dispose`.

Status failures never unwind through the C ABI. Out-of-memory and invalid raw
memory are outside that guarantee.

## Tests

Build and test steps are in [validation](VALIDATION.md). `scripts/test_bindings.py`
compares results from Python, Rust, C++, Java and JavaScript in every mode and
requires JDK 22+. Swift, Android and Dart run their own tests in CI and are not
part of this comparison.

Python wheels bundle the native library; the Java JAR and the C/C++ package ship
it separately.
