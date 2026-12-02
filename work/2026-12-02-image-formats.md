# Image Formats: GIF, WebP, And BMP

Date: 2026-12-02

## Goal

Extend the built-in `image` module with GIF reading including animated GIF
frames, static lossy VP8 and lossless VP8L WebP reading, and common uncompressed
BMP reading and writing, using pure Rust dependencies with explicit pixel and
frame caps.

## Work Completed

- Design note and ADR:
  - Added `architecture_docs/59-image-formats-design-checkpoint.md`.
  - Added `architecture_docs/decisions/0194-image-gif-webp-bmp.md`.
- Pure Rust dependencies and BMP codec:
  - Added `gif` 0.14.2 with `default-features = false` and features `std` and
    `raii_no_panic`, plus `image-webp` 0.2.5 to `crates/aura-runtime/Cargo.toml`.
    All five added lockfile crates use MIT, Apache-2.0, or Unlicense licenses
    and pass `cargo audit` with zero advisories.
  - Added `crates/aura-runtime/src/bmp_codec.rs` for reading 1-, 4-, and 8-bit
    palette BMPs, 24-bit BGR BMPs, and 32-bit BGRX and BGRA BMPs under `BI_RGB`,
    `BI_BITFIELDS`, and `BI_ALPHABITFIELDS`, in both bottom-up and top-down row
    order, and for writing 24-bit BGR BMPs for 1 or 3 channels and 32-bit BGRA
    `BITMAPV4HEADER` BMPs for 2 or 4 channels.
- Extended `image` runtime and stdlib surface:
  - Extended `image.Format` with `Format.Gif`, `Format.Webp`, and `Format.Bmp`.
  - Added `image.Frame` with public fields `image: Image` and `delay_ms: int64`.
  - Added `image.decode_gif_frames`, `image.decode_gif_frames_up_to`,
    `image.read_gif_frames`, and `image.encode_bmp`.
  - Extended `image.info`, `image.decode`, `image.decode_up_to`, `image.read`,
    `image.encode`, `image.write`, `image.write_as`, and `image.format_of`.
  - Registered `image::__aura_decode_gif_frames` in
    `crates/aura-compiler/src/builtin_modules.rs`,
    `crates/aura-runtime/src/image_host.rs`, and
    `crates/aura-runtime/src/native_runtime.rs`.
  - Enforced pre-allocation header dimension checks for GIF, WebP, and BMP,
    cumulative decoded pixel caps across animated GIF frames, and frame count
    caps defaulting to 1,024 with a hard ceiling of 65,536.
  - Composited multi-frame GIF animations onto the logical screen canvas with
    frame offsets, transparency index, and `Keep`, `Background`, and `Previous`
    disposal methods.
  - Returned `image.Error.Unsupported` for GIF encoding, WebP encoding, and
    animated WebP inputs.
- Tests, fixtures, example, and documentation:
  - Added unit tests in `crates/aura-runtime/src/image_codec_tests.rs` and
    `crates/aura-runtime/src/image_host_tests.rs` covering static and animated
    GIFs, lossy VP8 and lossless VP8L WebP, animated WebP rejection, 1/4/8/24/32-bit
    BMPs, BMP round-trips, malformed and oversized files, memory allowances, and
    byte-flip fuzzing without panics.
  - Extended `crates/aura-compiler/src/builtin_modules_tests.rs` and added
    compiler fixtures `check-pass/image_formats_api.au`,
    `check-fail/image_decode_gif_frames_rejects_str.au`, and
    `run-pass/image_formats_roundtrip.au`.
  - Added runnable example `examples/io/image_formats.au` and CLI integration
    test `crates/aura/tests/stdlib_image_formats.rs` covering both MIR and
    direct native backends.
  - Added LSP completion coverage in
    `tools/aura-language-server/test/compiler_bridge.test.js`.
  - Updated `docs/manual/image.md`, `docs/manual/index.md`,
    `docs/manual/api-index.md`, `docs/manual/current-limits.md`,
    `examples/README.md`, and `CHANGELOG.md`.

## Verification

- `cargo test -p aura-runtime --lib -- image`: 63 passed, 0 failed.
- `cargo test -p aura-runtime --lib -- host_builtin`: 32 passed, 0 failed.
- `cargo llvm-cov` on new and modified files:
  - `crates/aura-runtime/src/bmp_codec.rs`: 99.01% lines, 100.00% functions, 98.53% regions.
  - `crates/aura-runtime/src/image_codec.rs`: 98.34% lines, 97.44% functions, 96.20% regions.
  - `crates/aura-runtime/src/image_host.rs`: 100.00% functions, 95.43% lines, 100% of new and modified lines covered.
  - `crates/aura-compiler/src/builtin_modules.rs`: 99.89% lines, 99.56% functions, 99.89% regions.
- `aura-compiler` `builtin_modules::tests`: 42 passed, 0 failed.
- `aura-compiler` fixtures: `check_pass_fixtures_type_check`,
  `check_fail_fixtures_match_expected_diagnostics`, and
  `image_formats_roundtrip.au` on MIR and direct backends pass.
- `cargo test -p aura --test stdlib_image_formats -- --test-threads=1`: 2 passed
  across MIR and direct native backends.
- `tools/aura-language-server` `node --test ./test/*.test.js`: 190 passed, 0 failed.
- `npm run check:format`, `npm run check:clippy`, `npm run check:audit`,
  `npm run check:hygiene`, `npm run check:doc-examples` for all 1,230 examples,
  `npm run test:docs-site`, and `npm run docs:build` pass.
- Release build and binary hygiene:
  - `cargo build --release -p aura -p aura-runtime` succeeds.
  - `npm run check:native-binaries` passes with `hello_world` at 1,211,336 bytes.
  - `python3 scripts/check-aura-libraries.py target/release/aura` reports only
    standard system libraries.
  - Symbol inspection of `hello_world` built with `AURA_NATIVE_KEEP_SYMBOLS=1`
    confirms zero symbols from `gif`, `image_webp`, `bmp_codec`, `image_codec`,
    or `image_host`.
  - Release direct native binary for `examples/io/image_formats.au` is 3,186,536
    bytes and produces the expected output.

## Follow-Up

- GIF encoding, WebP encoding, animated WebP decoding, and 16-bit, RLE, and OS/2
  BMP variants remain outside the current surface and return
  `image.Error.Unsupported`.
- While writing `examples/io/image_formats.au`, indexing a `list[image.Frame]`
  twice in one f-string and calling `.image.get(...)` on each indexed element
  triggered a direct-backend `AU4001` moved-value trap, while iterating with
  `for frame in gif_frames:` works on both MIR and direct backends. Investigate
  direct-backend borrow lowering for nested field method calls on indexed class
  elements in a separate compiler fix.
