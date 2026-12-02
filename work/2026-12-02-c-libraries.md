# 2026-12-02: Aura as a C library

John approved the coordinator's plan item "Aura as a C library" with
"Start those 3". Hosted builds now export `export "C"` functions through
`aura build --lib` into a shared or static library that C and Python call.

## What landed

- CLI: `aura build --lib -o <file> [--name <c-name>] [--header <file.h>]`.
  The output extension picks shared (`.so`, `.dylib`, `.dll`) or static
  (`.a`, `.lib`). `--debug` and `--target` are refused with `--lib`.
- Checks (`AU2098`): a C-valid library name, at least one export, no
  top-level statements, no duplicate or reserved symbols, no `aura_` prefix.
- Header: `crates/aura-compiler/src/c_library.rs` writes the four library
  functions (`<name>_init`, `_shutdown`, `_last_error`, `_free`) and one
  declaration per export. For a static library it lists the system
  libraries to link.
- Codegen: `native_codegen_library.rs` reuses the callback entry and body
  code (`EntryGuard::Library`). An export may take a `str` (copied) and
  return a `str` (a `char *` the caller frees with `<name>_free`).
  Freestanding builds refuse text exports with `AU2052`.
- Runtime: `runtime_value_library.rs` keeps a worker coordinator that
  outlives its empty root task. `native_library.rs` runs each call as a
  task, waits with a short spin then a condition variable, and turns a
  trap into a zero result plus a thread-local last error. A call made on a
  task thread runs inline.
- Linking: Linux version script with `-Bsymbolic`, macOS
  `-exported_symbols_list`, Windows `/DLL` with `/EXPORT`; static archives
  through `ar -M`, `libtool -static` or `lib.exe`.

## Evidence

- `crates/aura/tests/c_library.rs`: C against a shared and a static
  library, Python through `ctypes`, the header, refusals, and eight C
  threads calling at once. Linux local run: all pass. macOS and Windows
  run in CI.
- Per-call overhead on the cloud machine (4 cores, release build, an
  `add` export called 200,000 times from C): 2.5 to 2.8 microseconds. A
  debug runtime took about 10, and 90 before calls picked an awake idle
  worker and spun briefly before sleeping, and before the stdout flush
  moved to shutdown.

## Contracts

`examples/c_library/stats.au` is written contract first, following the
proof-driven rules that landed on main during this work. `aura verify`
proves 12 of its 13 checks. The one left is the overflow check on
`total = total + value` in `sum_of_squares`: `value` comes from
`task.result()`, which the verifier does not model yet, so it stays a
runtime check. A `requires` on an export is checked at every call, since
C callers are outside what `aura verify` sees.

## Not done

Lists, dictionaries and records across the boundary, `--target` and
`--debug` for libraries, restarting after shutdown, generated Python
bindings.
