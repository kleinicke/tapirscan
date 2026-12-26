# Changelog

The Dart package has the version of the Tapirscan release it binds. The
[release notes](https://github.com/kleinicke/tapirscan/blob/main/CHANGELOG.md)
describe the scanner and every binding.

## 2.0.1

- Rows of modules in a QR Code or another 2D code are very seldom read as an ITF code of two digits
  now. A two-digit label that is less than about eight modules high and close to other print is
  sometimes missed.

## 2.0.0

- Breaking: `Format.all` has 40 formats; the 18 that it had are `Format.extended`. `Format.linear` and
  `Format.matrix` are `Format.oneD` and `Format.twoD`, `Format.common1D` and `Mode.veryHigh` are gone,
  and `parallel`, `gs1` and `readerInitialization` are plain booleans. The
  [migration guide](https://github.com/kleinicke/tapirscan/blob/main/docs/API_MIGRATION.md#rust-c-c-java-android-swift-and-dart)
  lists every change.
- Reads many more small, blurred, tilted and damaged codes, for much less work with all formats.
- `symbologyIdentifier` of a barcode tells GS1 data apart, and the group
  `Format.postal` is new.
- The preview `ScanSession` is gone. Keep the format and text of each barcode in a set.

## 1.8.1

- First-hit scans (`stopAfterFirst: true`) return sooner, most of all for QR
  codes and in Medium and High.

## 1.8.0

- `scan` and `scanSync` accept `stopAfterFirst: true` to return at most one
  barcode.
- Reads non-ASCII text without an ECI correctly in more cases: UTF-8 in 2D
  codes and Western European text in QR Codes.

## 1.7.0

- Breaking: some structured content fields of formerly experimental kinds are
  renamed; the release notes list them.
- Reads `DotCode` and Datalogic 2 of 5 (both opt-in), and `MicroPDF417` is no
  longer experimental.

## 1.6.0

- Breaking: scanners with default options read the `common` formats instead of
  the retail formats, and format masks are 64-bit (native ABI 8).
- New opt-in formats, experimental scan sessions, and the scanner changes in the
  release notes.

## 1.5.0

- First version (preview). Installed from pub.dev, the build hook downloads the
  native library for each target from the GitHub release of the package version
  and verifies it against checksums shipped in the package; Rust is not needed.
  Inside a Tapirscan checkout or as a Git dependency it builds from source.
