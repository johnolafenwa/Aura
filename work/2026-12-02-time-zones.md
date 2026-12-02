# Named IANA Time Zones (`tz` Module)

Date: 2026-12-02
Branch: `gemini/time-zones`

## Goal

Add named IANA time zone support to Aura in a dedicated `tz` module with explicit daylight saving time disambiguation, `%Z` formatting and parsing, RFC 9557 output, cross-platform support (Linux, macOS, Windows), and zero binary size overhead for programs that do not import `tz`.

## Work Completed

- **Design records**:
  - `architecture_docs/57-named-time-zones-design-checkpoint.md`
  - `architecture_docs/decisions/0192-named-time-zones.md`
- **Runtime (`crates/aura-runtime`)**:
  - Added `jiff` 1.1 (`Unlicense OR MIT`, pure Rust, `std`, `tz-system`, `tz-fat`, `tzdb-zoneinfo`, `tzdb-concatenated`, `tzdb-bundle-always`) to `crates/aura-runtime/Cargo.toml`. Uses system zoneinfo first on Linux and macOS and falls back to the 207 KiB bundled `jiff-tzdb` archive on Windows and minimal containers.
  - Added `crates/aura-runtime/src/tz_host.rs` implementing 9 stateless `owned` host builtins (`tz::__aura_lookup`, `__aura_local`, `__aura_name`, `__aura_available`, `__aura_offset_info`, `__aura_resolve`, `__aura_format`, `__aura_iso_string`, `__aura_parse`), interned `TimeZone` handles (`0` permanently `"UTC"`), exact DST gap/fold detection, `%Z` formatting/parsing, and RFC 9557 output.
  - Wired `tz_host` into `crates/aura-runtime/src/lib.rs`, `host_builtins.rs`, and `native_runtime.rs` (`host_builtin_entries!`). Left `time_host.rs` and `std/time.au` completely untouched.
  - Added unit tests in `crates/aura-runtime/src/tz_host_tests.rs`.
- **Compiler & Stdlib (`crates/aura-compiler`)**:
  - Added `crates/aura-compiler/std/tz.au` defining `tz.get`, `tz.local`, `tz.utc`, `tz.available`, `tz.Error`, `tz.TimeZone` (`copy class`), `tz.ZonedDateTime`, and `Display` impls.
  - Declared `tz` host builtins and `tz.Disambiguation` (`Strict`, `Earlier`, `Later`, `Compatible`) in `crates/aura-compiler/src/builtin_modules.rs`.
  - Registered `std/tz.au` in `crates/aura-compiler/src/builtin_sources.rs` with transitive `time` merge when importing `tz` alone and zero `tz` merge when importing `time` alone.
  - Added compiler unit tests in `crates/aura-compiler/src/builtin_modules_tests.rs` and fixtures under `crates/aura-compiler/tests/fixtures/` (`check-pass/tz_api.au`, `check-fail/tz_internal_helper_rejected.au/.diag`, `run-pass/tz_zones_and_dst.au/.stdout`).
- **Examples, CLI Tests, LSP, and Docs**:
  - Added `examples/time/time_zones.au` and `crates/aura/tests/stdlib_time_zones.rs` (testing both MIR and direct native backends, including `TZ` environment variable handling for `tz.local()`).
  - Added LSP completion and analysis regression test in `tools/aura-language-server/test/compiler_bridge.test.js`.
  - Added `docs/manual/tz.md` and updated `docs/manual/time.md`, `docs/manual/index.md`, `docs/.vitepress/config.mts`, `docs/manual/api-index.md`, `docs/manual/current-limits.md`, `CHANGELOG.md`, and `work/task-board.md`.

## Verification

- `cargo test -p aura-runtime --lib -- tz`: 9 passed, 0 failed.
- `cargo test -p aura-runtime --lib host_builtin`: 32 passed, 0 failed (including `every_host_builtin_entry_checks_its_argument_count`).
- `cargo test -p aura-compiler --lib -- tz_`: 2 passed, 0 failed; `builtin_modules` and `builtin_sources` suites passed.
- `cargo test -p aura-compiler --test fixtures -- check_pass_fixtures_type_check check_fail_fixtures_match_expected_diagnostics run_pass_fixtures_match_expected_stdout`: 3/3 suites passed.
- `cargo test -p aura --test stdlib_time_zones`: 2/2 passed on both MIR and direct native backend.
- `npm run check:format`: passed.
- `npm run check:clippy`: passed with `-D warnings`.
- `npm run check:audit`: passed (0 vulnerabilities).
- `npm run check:hygiene`: passed.
- `python3 scripts/check_doc_examples.py --aura target/debug/aura`: all 1,231 doc examples passed.
- `node --test ./test/*.test.js` in `tools/aura-language-server`: 190/190 passed.
- `python3 -m unittest scripts/test_bench_binary_size.py`: 8/8 passed.
- `npm run test:docs-site`: 11/11 passed; `npm run docs:build`: passed.
- `python3 scripts/check-aura-libraries.py target/release/aura`: passed (system libraries only).
- `python3 scripts/check-native-binaries.py`: all 5 subjects passed within budget.

### Binary Size Measurements (`linux-x86_64`, release direct backend)

- `examples/basics/hello_world.au`: 1,211,336 bytes (0 `jiff`/`tz_host` symbols)
- `examples/time/timestamps.au` (`import time` only): 1,838,936 bytes (0 `jiff`/`tz_host` symbols)
- `examples/time/time_zones.au` (`import time`, `import tz`): 2,468,392 bytes (114 `jiff`/`tz_host` symbols; +629,456 bytes vs `timestamps.au`)

### Coverage

- `crates/aura-runtime/src/tz_host.rs`: 98.71% lines, 100.00% functions, 96.33% regions.
- `crates/aura-compiler/src/builtin_modules.rs`: 99.21% lines, 97.48% functions, 99.23% regions (100% on added `tz` lines).
- `crates/aura-compiler/src/builtin_sources.rs`: 96.63% lines (100% on added `tz` lines).
- Ran `cargo llvm-cov clean --workspace` afterward.

## Follow-Up

- Regenerate `docs/public/llms.txt` and `docs/public/llms-full.txt` (`npm run docs:llms`) during branch integration once all parallel stdlib manual pages are merged.
- Optional future work: `mir.rs` type inference for unannotated locals initialized from `match` expressions so method default arguments resolve without a typed helper or annotation.
