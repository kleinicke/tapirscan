# Releasing Tapirscan

The `publish.yml` workflow publishes the npm package, the Python wheels, the
Rust crate and the Dart package from tested CI artifacts, and attaches prebuilt
native libraries to the GitHub release. The demo update is a separate step. Link [API migration](API_MIGRATION.md) in the release notes when
the API changes.

## Registry setup

The public repository is [kleinicke/tapirscan](https://github.com/kleinicke/tapirscan).
The package manifests include its URLs. Run `node scripts/check_release.mjs`
to check publication metadata.

For PyPI, sign in as the package owner and verify the trusted publisher in the
project’s publishing settings:

| Field             | Value         |
| ----------------- | ------------- |
| PyPI project      | `tapirscan`   |
| GitHub owner      | `kleinicke`   |
| Repository        | `tapirscan`   |
| Workflow filename | `publish.yml` |
| Environment       | `pypi`        |

npm and crates.io use the same trusted-publisher fields: owner `kleinicke`,
repository `tapirscan`, workflow `publish.yml`, with environment `npm` for npm
and `crates` for crates.io. Configure them in the
[npm package settings](https://docs.npmjs.com/trusted-publishers/) and the
[crates.io crate settings](https://crates.io/docs/trusted-publishing). No stored
registry token is needed.

pub.dev accepts GitHub Actions publishing only for packages that already exist
and only from a run on a tag. Publish the first version of `tapirscan` by hand
(see [Dart package](#dart-package)), then enable automated publishing in the
package's **Admin** tab on pub.dev:

| Field                                      | Value                 |
| ------------------------------------------ | --------------------- |
| Repository                                 | `kleinicke/tapirscan` |
| Tag pattern                                | `v{{version}}`        |
| Enable publishing from `workflow_dispatch` | checked               |
| Require GitHub Actions environment         | `pub`                 |

## Build the exact release

1. Run the [development build](DEVELOPMENT.md) and
   [validation checks](VALIDATION.md) at the intended release commit.
2. Verify the package versions, README examples and changelog. Describe implemented formats as supported, and retain documented variant limitations.
3. Run `python3 scripts/build_wasm.py`, then pack npm from `bindings/javascript`.
   Its `prepack` step rebuilds TypeScript and rejects missing WASM files, files
   that differ from `wasm/build.json`, and a build whose source digest differs from
   the current source tree. The package version and git commit identify the release.
4. Build Python wheels with the native library. Install each artifact in
   an isolated environment using `scripts/test_installed_wheel.py`; it decodes
   a known barcode in every mode with the library in the wheel.

```sh
python3 scripts/verify_sources.py
node scripts/check_release.mjs
# From the repository root:
mkdir -p build/packages
(cd bindings/javascript && npm pack --pack-destination ../../build/packages)
# From the repository root, after building native modes:
python3 -m pip wheel --no-deps --wheel-dir build/wheels bindings/python
python3 scripts/test_installed_wheel.py build/wheels/EXACT_WHEEL_FILENAME.whl
```

On macOS, set `MACOSX_DEPLOYMENT_TARGET=11.0` for **both** native compilation and
wheel creation when advertising that baseline. Confirm the binary deployment
versions; never lower the wheel tag below a contained library's requirements.

## MCP registry

`server.json` lists the Python package's MCP server (`tapirscan[mcp]`) in the
[official MCP registry](https://registry.modelcontextprotocol.io). Raise its three
version fields with the package version; `check_release.mjs` rejects a mismatch.
After the PyPI release is live (the registry reads the README on PyPI for the
`mcp-name` line), publish from the repository root:

```sh
mcp-publisher login github
mcp-publisher publish
```

Glama reads `glama.json`; submit the repository once at glama.ai. For
claudemarketplaces.com use its Submit link once.

## Platform artifacts

The manual **Build Python release wheels** workflow prepares:

| Platform            | Wheel target      | Validation requirement                                      |
| ------------------- | ----------------- | ----------------------------------------------------------- |
| macOS Apple Silicon | macOS 11+, arm64  | Native tests and isolated installed-wheel scan              |
| macOS Intel         | macOS 11+, x86_64 | Same, on the Intel runner                                   |
| Linux x86_64        | manylinux_2_28    | Build in manylinux, repair/audit, then installed-wheel scan |
| Linux ARM64         | manylinux_2_28    | Same, on the ARM64 runner                                   |
| Linux x86_64 (musl) | musllinux_1_2     | Build in musllinux, repair/audit, then installed-wheel scan |
| Linux ARM64 (musl)  | musllinux_1_2     | Same, on the ARM64 runner                                   |
| Windows x64         | win_amd64         | MSVC build and installed-wheel scan                         |
| Windows ARM64       | win_arm64         | Same, on the ARM64 runner with an ARM64 Python and Rust     |

`scripts/build_native.py` compiles x86-64 libraries (macOS Intel, Linux x86_64,
Windows x64) for `x86-64-v2` (SSE4.2 and POPCNT). CPUs without these instructions
are unsupported. See the [input and profiling guidance](PERFORMANCE.md).
The script always passes
the flag first and appends the caller's `RUSTFLAGS` (or `CARGO_ENCODED_RUSTFLAGS`)
after it.

The workflow configuration is not evidence that a target passes. Run it in GitHub
and publish only successful artifacts. These are Python-independent `py3-none`
platform wheels using ctypes, with Python 3.10+ declared in metadata.

The PyPI distribution is wheel-only. Do not upload a Python-only sdist
that cannot reproduce its native libraries. Unsupported platforms can build from
the full Git checkout. musl wheels cover Alpine 3.13+ and other musl 1.2+
distributions; the workflow links musl dynamically (`-C target-feature=-crt-static`)
because Rust's static musl default cannot build the shared library.

Normal CI checks the library bindings and uploads local npm/wheel artifacts.
Validate the demo separately in the web repository.
These two build workflows **do not publish** to package registries.
The separate `publish.yml` workflow publishes only when explicitly selected.

## Prepare and publish the tested artifacts

1. Set the intended version in the package manifests and push the release commit.
2. Run **Prepare or publish release** (`publish.yml`) on that branch or tag. Enter
   the version without `v` (for example `1.4.0`) and select `all` (PyPI, npm
   and crates.io), or a single registry. Use `none` for a build-only rehearsal.
   pub.dev is published only by `pub`, which pub.dev accepts only from a run on
   the tag `vX.Y.Z`: push the tag at the release commit first
   (`git push origin COMMIT:refs/tags/vX.Y.Z`) and run on the tag; the
   preflight rejects a branch run before building.
3. The workflow checks the version and existing tag before building, then runs
   **Validate scanner and bindings** and all eight Python wheel builds in parallel.
   Both reusable workflows use the caller's exact commit. Preparation downloads
   only artifacts from this run, validates the complete package set, and uploads
   `release-bundle` with `npm/`, `wheels/`, `crates/`, `native/` (the
   [native release assets](#native-release-assets)) and `SHA256SUMS`.
4. Review the bundle and commit shown in the run summary, then approve the
   **release** environment deployment in GitHub. This is the single publication
   approval. The workflow verifies the checksums, creates `vX.Y.Z` at the tested
   commit (or accepts an existing tag at that commit), creates the GitHub release
   with the native assets and the version's changelog section as notes, then
   publishes the selected registries in parallel. Every publisher verifies the
   checksums again. The pub.dev job waits for the GitHub release, since the
   package downloads its libraries from there.

No build run IDs, separate wheel dispatch, manual tag creation or second
preparation run are needed. Builds still run the full validation suite; parallel
jobs remove orchestration delays but do not guarantee a particular release time.
The version input verifies existing manifests; it does not bump package versions.

The GitHub environment `release` must have `kleinicke` as a required reviewer,
with self-review allowed so the maintainer can approve their own release run.
This gate is separate from `pypi`, `npm` and `crates`, whose names must keep
matching their trusted-publisher configurations. Approve it only on the
maintainer's instruction for that version, in the browser or with
`gh api -X POST repos/kleinicke/tapirscan/actions/runs/RUN_ID/pending_deployments -F "environment_ids[]=ENV_ID" -f state=approved`
(the pending deployment lists the environment ID).

If one registry fails after others succeed, use GitHub's **Re-run failed jobs**
to retry the failed publisher without rebuilding or republishing successful jobs.
Do not rerun successful publishers for an already published version. A rerun keeps the
workflow of the released commit. If the crate can't be uploaded because of the workflow itself,
repair it on `main` and run it there with the same version, `crates` and the failed run's ID
as `bundle_run`: it uploads the crate of that run, provided that the run was approved
and built the tagged commit. Release
numbers are immutable; corrections require a new patch version. A `none` run
ends after preparation and never creates a tag or requests publication approval.

Edit the GitHub release notes to add the actual platform support, demo link and
documented format limitations; relative changelog links do not resolve there.
After publishing, verify fresh installs with `npm install tapirscan`,
`pip install tapirscan`, `cargo add tapirscan` and, in a new Flutter app outside
the checkout, `flutter pub add tapirscan` followed by a build.

## Native release assets

Every publishing run (any selection except `none`) makes sure the GitHub release
`vX.Y.Z` carries these assets from `release-bundle/native/`:

| Asset                              | Contents and source                                                                    |
| ---------------------------------- | -------------------------------------------------------------------------------------- |
| `tapirscan-X.Y.Z-PLATFORM.zip`     | Library, C and C++ headers, CMake package and notices, laid out like `cmake --install` |
| `tapirscan-android-X.Y.Z.aar`      | The Android AAR from the CI `android` job                                              |
| `TapirscanC-X.Y.Z.xcframework.zip` | The XCFramework from the CI `swift` job                                                |
| `SHA256SUMS`                       | Checksums of the assets above                                                          |

`PLATFORM` names the Dart build hook's target. The desktop libraries
(`linux-x64`, `linux-arm64`, `linux-x64-musl`, `linux-arm64-musl`, `macos-arm64`,
`macos-x64`, `windows-x64`, `windows-arm64`) are the ones inside the tested wheels; `collect_release.py`
requires the wheel job's native artifact to hold the identical file and adds the
Windows import libraries from it. The musl archives ship the artifact's library
instead: `auditwheel` rewrites the one in a musl wheel to load a `libgcc_s` copy
inside that wheel. `android-arm64`, `android-x64`, `android-arm` and `android-ia32` (API 21) come from the CI `android`
job; `ios-arm64`, `ios-arm64-simulator` and `ios-x64-simulator` (iOS 13; the arm64 simulator 14) from the
CI `swift` job, both built with `scripts/build_flutter_native.py`.
`collect_release.py` checks each library's CPU architecture.

Assets are immutable per version, because the Dart package ships their
checksums. A later run for another registry keeps a complete attached set; a
partial set fails the job, so delete those assets by hand before rerunning.

## Dart package

`bindings/flutter` is published to pub.dev as `tapirscan`. Outside a Tapirscan
checkout its build hook downloads `tapirscan-X.Y.Z-PLATFORM.zip` from the release
of the package version and verifies it against `hook/SHA256SUMS`. That file is
not in Git: the `pub` job downloads the release's assets, checks them against
the release's `SHA256SUMS`, copies that file into the package and publishes
with `dart pub publish --force`. Keep a `## X.Y.Z` section in
`bindings/flutter/CHANGELOG.md`; `check_release.mjs` requires it.

The first pub.dev version must be published by hand, after a release run has
created the GitHub release and its assets. Publish from a clean checkout of the
tag:

```sh
gh release download vX.Y.Z --pattern SHA256SUMS --dir bindings/flutter/hook
cd bindings/flutter
dart pub publish --dry-run
dart pub publish
```

Then enable automated publishing as described in
[registry setup](#registry-setup), and delete `hook/SHA256SUMS` from the
checkout.

## Rust crate

The crate, `bindings/rust`, has the same version. CI tests and lints it and uploads
the packaged `.crate`, which `publish.yml` publishes. To check it locally, in
`bindings/rust`:

```sh
cargo test --release
python3 ../../scripts/test_rust_package.py
cargo package
```

The archive contains only Rust sources, manifests, license, notices, README and tests.

`bindings/c/Cargo.lock` and `bindings/wasm/Cargo.lock` record the crate's version too:
after changing it, run `cargo update --workspace --offline` in `bindings/rust`,
`bindings/c` and `bindings/wasm`.

## Demo deployment

After publishing a new npm version, add it to the demo with one alias, for
example `pnpm --dir ../tapirscan-web/demo add tapirscan-1-4-0@npm:tapirscan@1.4.0`. The newest
alias becomes the demo's main Tapirscan and earlier ones move under
"Previous releases"; the `-next` readers always show the current repository build.
Rebuild and test `../tapirscan-web/demo/dist`, then deploy to your selected Netlify site:

```sh
pnpm --dir ../tapirscan-web/demo build
pnpm --dir ../tapirscan-web/demo test
cd ../tapirscan-web/demo
netlify deploy --prod --dir dist --site YOUR_SITE_ID
```

The maintainer’s existing deployment details are in the optional, ignored
`MAINTAINER.local.md`. The demo includes only explicitly authorized photos. Its assets and comparison
engines stay out of npm and Python wheels. Do not introduce research datasets or
unapproved photographs during a release.

## Web application repository

The demo is maintained and built in `../../tapirscan-web/demo`. Library release
checks do not require the demo and do not change its application version. Follow
the web repository README for app validation. Deployment remains a separate,
explicitly authorized operation. Run demo commands from the web repository.
