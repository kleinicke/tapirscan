# Contributing to Tapirscan

Useful contributions include reproducible failures, documentation improvements,
platform testing, and focused fixes to the public bindings.

## Report a problem

Include the Tapirscan version, effort mode, selected formats, input dimensions,
and OS/browser/Python version. Describe the expected value and actual result.
For camera problems, also include the camera mode and delivered resolution.

A minimal image or code example is ideal. Share only images you have permission
to publish, and remove personal or confidential information. Keep correctness,
geometry, and timing issues distinct: a narrow ZBar overlay is not necessarily
a failed decode, for example.

## Make a change

1. Follow [the development guide](docs/DEVELOPMENT.md).
2. Keep changes focused and explain the behavior being improved.
3. Run `node tools/quality/install.mjs` once to install the formatting hook, then format
   maintained files with `node tools/quality/cli.mjs format`.
4. Run the tests relevant to the change. Native ABI changes require binding and
   installation tests; algorithm promotions require parity and paired timing checks.
5. Describe validation and remaining limitations in the pull request.

Never add a reference-decoder fallback under the Tapirscan result label. Scanner
changes in `core/` and `multiformat/` follow [Changing the scanner](#changing-the-scanner).

Keep image datasets, generated engines, native binaries and model weights out of
source control. Small procedural fixtures are welcome. Performance claims need
paired measurements under [the benchmark protocol](docs/BENCHMARKS.md).

The public package API should stay small. Please discuss substantial APIs,
format commitments, or distribution changes before building a large patch.

## API stability

The binding guides and [API design](docs/API_DESIGN.md) describe the public API.
See [upgrading from earlier versions](docs/API_MIGRATION.md) when moving between releases.

Versions 1.3.0, 1.4.0, 1.6.0, 1.7.0, 1.8.0 and 1.8.1 are explicit early-library
exceptions to this policy. Version 1.4.0 retains its minor version despite Rust source changes and the
native ABI 7 rebuild requirement. Version 1.5.0 makes the Rust result structs
`#[non_exhaustive]`, which breaks struct literals and full destructuring, and adds
a component to the Java `Barcode` record, which breaks record patterns. Version
1.6.0 changes the default formats to `common` and requires a native ABI 8 rebuild. Version
1.7.0 replaces the writer's scene API and ABI and renames some structured
content fields. Version 1.8.0 adds features in a patch release, changes the
writer ABI and makes Rust's `RenderOptions` no longer `Copy`. Version 1.8.1 adds
the Python MCP server in a patch release.
The [migration guide](docs/API_MIGRATION.md) lists the affected calls and types.
The compatibility rules below apply to subsequent releases.

Apart from the experimental APIs below, documented
functions, defaults, result fields, identifiers and ownership/error contracts
stay compatible within a major version. Minor releases add compatible
capabilities; patch releases fix bugs. Compatible additions include new option
fields with default values, new enum members and new result fields: build Rust
option structs with `..Default::default()`, give Rust matches on
`#[non_exhaustive]` enums a wildcard arm, and initialize C option structs with
their `_INIT` macro. Rust result structs are `#[non_exhaustive]`: they come
from scans or deserialization, not struct literals. Java result records keep their
earlier constructors when they gain a component; record patterns that list
every component do not stay compatible.

Decoder improvements can change reads, geometry, ordering and runtime on a given
image. Those outputs are not bit-for-bit compatibility promises. Supported format variants and limitations are documented in [format coverage](docs/FORMATS.md).
Experimental APIs may change or be removed in minor releases: the JavaScript
`experimentalTurbo` option, the JavaScript camera controller
(`tapirscan/camera`), the scan-session helpers (JavaScript, Python, C++, Rust,
Java, Android, Swift and Dart), the barcode writer, and the Swift, Android and
Dart bindings. The camera controller, the writer and these bindings are
previews.

Undocumented internal counters, private modules and generated build paths are not
public interfaces. The C ABI is version 8; Rust binary ABI stability is not
promised across compiler versions.

Keep the public interface small. Validate API changes through consumers, packaging
and cross-language parity tests.

## Changing the scanner

- Experiments, exploratory adapters, failed variants and dated reports live in a
  separate experiment workspace; dataset identities and observations live in the
  dataset workspace. `scripts/check_repository_boundary.py` rejects research
  directories and dated reports in this repository.
- Run experiments in isolated worktrees of a committed baseline, editing the real
  `core/src` (or `multiformat/`) rather than a second implementation.
- Integrate a change once, as a diff of only the selected implementation, its
  regression tests and current documentation. Include paired evidence against
  the baseline: identical inputs, formats, modes and budgets, native/WASM parity
  and separately measured timing ([benchmark protocol](docs/BENCHMARKS.md),
  [comparison command](docs/COMPARING_SCANNERS.md)).
- Normal builds must not depend on an experiment checkout. Keep the four
  Turbo presets building and tested.
- Size the Chrome timing to the step: quick (about 100 images per set, one
  repeat, changed modes) while iterating; merge (about 300 images per set, one
  repeat, changed modes) before integrating; full only for package releases.
  Recorded numbers follow the [benchmark runtime requirements](docs/BENCHMARKS.md).

## Contribution license

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in Tapirscan by you, as defined in the Apache-2.0 license, shall be
dual licensed as MIT OR Apache-2.0, without any additional terms or conditions.
Third-party components retain their existing licenses and notices.
