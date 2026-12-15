# Changelog

The Dart package has the version of the Tapirscan release it binds. The
[release notes](https://github.com/kleinicke/tapirscan/blob/main/CHANGELOG.md)
describe the scanner and every binding.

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
