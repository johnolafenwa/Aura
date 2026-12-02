# ADR-0190: SQLite Module

- Status: Accepted
- Date: 2026-12-02
- Builds on: ADR-0057, ADR-0073, ADR-0078

## Context

Aura provides JSON, TOML, filesystem, and network modules, but no embedded relational database. Programs that need transactional local storage had to manage flat files by hand or bind an external SQLite shared library through FFI. An embedded SQLite module lets standalone Aura programs store structured data in a single portable file or in memory with ACID transactions and parameterized queries.

## Decision

### Bundled SQLite Through `rusqlite`

The `aura-runtime` crate links SQLite statically through `rusqlite` with `default-features = false` and `features = ["bundled"]`.

- Neither `aura` nor compiled Aura executables load a system `libsqlite3` shared library.
- The bundled amalgamation compiles with `cc` on Linux glibc, Linux musl (`musl-gcc`), macOS, and Windows.
- Every SQLite host builtin is registered as its own entry in `host_builtin_entries!`, so executables that do not import `sqlite` do not link SQLite or `rusqlite`.

### Builtin-Source Split

The internal `sqlite.__aura_*` host functions are declared in `crates/aura-compiler/src/builtin_modules.rs` and exchange only primitive values, lists, and tuples across the runtime boundary. The public enums (`Value`, `Error`), `Display` implementation for `Error`, classes (`Connection`, `Statement`, `Transaction`, `Row`), and top-level helpers (`open`, `open_read_only`, `open_memory`, `version`, `error_code`, `extended_error_code`, `error_message`) live in `crates/aura-compiler/std/sqlite.au`.

This matches the pattern used by `regex`, `time`, and `image` and requires no compiler special cases on either MIR or the direct native backend.

### Parameter Binding Safety

All user-facing SQL execution APIs accept explicit parameter collections:

- Positional parameters as `list[sqlite.Value]`.
- Named parameters as `dict[str, sqlite.Value]`, accepting prefixed SQLite names (`:name`, `@name`, `$name`) and unambiguous bare names (`name`).

Single-statement APIs (`execute`, `execute_named`, `prepare`) reject empty SQL strings and trailing statements after the first statement with `Error.InvalidArgument`. Multi-statement DDL scripts use `execute_batch`. Positional count mismatches, unknown named parameters, and unbound named parameters return `Error.InvalidArgument`.

### Typed Values And Strict Row Reads

`sqlite.Value` represents SQLite's five storage classes directly: `Null`, `Int(int64)`, `Float(float64)`, `Text(str)`, and `Blob(list[uint8])`.

`Row` typed readers (`get_int`, `get_float`, `get_str`, `get_bytes`, and `*_opt` nullable variants) match the exact storage class and return `Error.TypeMismatch` on mismatch. No implicit numeric or text coercion happens at read time. Because Aura tuples have fixed static arity, `Row` provides `as_tuple2`, `as_tuple3`, and `as_tuple4` in addition to `values()`, `to_dict()`, and per-column typed readers.

### Typed Errors With SQLite Codes

`sqlite.Error` separates common operational conditions (`Constraint`, `Busy`) from general SQLite failures (`Sqlite`) while preserving both `code: int64` (primary SQLite error code) and `extended_code: int64` (extended SQLite error code) plus `message: str` on every SQLite engine failure. Library-level errors use `TypeMismatch`, `InvalidArgument`, and `Closed`.

### Opaque Handles And RAII Cleanup

`Connection`, `Statement`, and `Transaction` are non-Copy classes holding opaque `int64` handle IDs backed by a synchronized runtime table.

- Each connection owns its open prepared statements behind its `Mutex`, guaranteeing that every `sqlite3_stmt` is finalized before `sqlite3_close` runs.
- `Connection` and `Statement` implement both `close(mut self) -> None` (enabling `with`) and `def __drop__(mut self):`.
- `Transaction` implements `commit`, `rollback`, `__exit__(mut self) -> None`, and `def __drop__(mut self):`. Exiting a `with` scope without calling `commit()` rolls back automatically, including on `try` error propagation and traps.
- `__exit__` returns `None` rather than `Result[None, Error]` so callers can use `with tx = try db.transaction():` inside functions with any return type while checking commit failures explicitly with `try tx.commit()`.
- Blocking SQLite calls run via `run_blocking_io` so multi-task programs do not stall scheduler workers.

## Consequences

- Programs using `sqlite` get portable single-file and in-memory SQL databases with deterministic cleanup and identical behavior across the MIR interpreter and the direct native backend.
- Programs that do not import `sqlite` pay zero binary size cost.
- `aura` itself grows by the bundled SQLite amalgamation because `aura` links `aura-runtime` for the MIR interpreter.
- Text and blob values read from SQLite respect Aura's existing 64 MiB string and byte codec limits.

## Not Decided Here

- Savepoints and nested transactions.
- Custom SQL functions, collations, virtual tables, and loadable extensions.
- Incremental BLOB I/O and backup APIs.
- Connection pooling.
