# SQLite Module Design Checkpoint

This note defines the design of Aura's builtin `sqlite` module before implementation. [ADR-0190](decisions/0190-sqlite-module.md) records the library-visible design decisions.

## Scope

The `sqlite` module embeds SQLite inside Aura's runtime so programs can open, query, and update SQLite databases without installing a system library or writing FFI bindings.

The module covers:

- Opening file-backed databases (`sqlite.open`, `sqlite.open_read_only`) and in-memory databases (`sqlite.open_memory`).
- Dynamic SQLite values through the `sqlite.Value` enum (`Null`, `Int`, `Float`, `Text`, `Blob`).
- Typed error reporting through `sqlite.Error`, preserving primary and extended SQLite numeric error codes on every SQLite engine failure.
- Single-statement execution (`execute`, `execute_named`) and multi-statement script execution (`execute_batch`).
- Prepared statements (`sqlite.Statement`) with positional (`?`, `?N`) and named (`:name`, `@name`, `$name`) parameter binding, statement reuse, and row-by-row streaming (`next_row`).
- Typed row reading (`sqlite.Row`) by index and by column name, optional reads for nullable columns, conversion to `dict[str, sqlite.Value]`, and fixed-arity tuple helpers (`as_tuple2`, `as_tuple3`, `as_tuple4`).
- Scoped transactions (`sqlite.Transaction`) with explicit `commit` and `rollback`, plus automatic rollback when leaving a `with` block or dropping an uncommitted transaction.
- Scoped cleanup on `Connection` and `Statement` via both `with` (`close`) and `__drop__`.
- Connection configuration (`busy_timeout`) and metadata (`last_insert_rowid`, `changes`, `in_transaction`, `sqlite.version`).

## Bundled SQLite Choice

The runtime depends on `rusqlite` with `default-features = false` and `features = ["bundled"]`.

- Bundled compilation builds the SQLite amalgamation into `aura-runtime` through `cc`, so neither the `aura` CLI nor user binaries depend on a system `libsqlite3.so` or `libsqlite3.dylib`.
- `rusqlite` and `libsqlite3-sys` are MIT licensed and compile under `x86_64-unknown-linux-musl` with `musl-gcc`.
- Each host builtin has its own exported entry in `host_builtin_entries!`. Programs that do not import `sqlite` link no SQLite or `rusqlite` symbols.

## API Surface

### Enums

```aura fragment
enum Value:
    Null
    Int(int64)
    Float(float64)
    Text(str)
    Blob(list[uint8])

enum Error:
    Sqlite(code: int64, extended_code: int64, message: str)
    Constraint(code: int64, extended_code: int64, message: str)
    Busy(code: int64, extended_code: int64, message: str)
    TypeMismatch(column: str, expected: str, found: str)
    InvalidArgument(message: str)
    Closed
```

### Module Functions

| Function | Signature | Behavior |
| --- | --- | --- |
| `sqlite.open` | `open(path: str) -> Result[Connection, Error]` | Opens a database file for reading and writing, creating it if missing. |
| `sqlite.open_read_only` | `open_read_only(path: str) -> Result[Connection, Error]` | Opens an existing database file in read-only mode. |
| `sqlite.open_memory` | `open_memory() -> Result[Connection, Error]` | Opens a private in-memory database. |
| `sqlite.version` | `version() -> str` | Returns the bundled SQLite version string. |
| `sqlite.error_code` | `error_code(error: Error) -> int64 \| None` | Returns the primary SQLite numeric error code, or `None` for non-engine errors. |
| `sqlite.extended_error_code` | `extended_error_code(error: Error) -> int64 \| None` | Returns the extended SQLite numeric error code, or `None` for non-engine errors. |
| `sqlite.error_message` | `error_message(error: Error) -> str` | Formats any `sqlite.Error` as a readable message. |

### `Connection`, `Statement`, `Transaction`, And `Row`

- `Connection` is a non-Copy handle holding an opaque `int64` connection ID. It defines `close(mut self) -> None` for `with` blocks and `def __drop__(mut self):` for automatic cleanup.
- `Statement` is a non-Copy handle holding a connection ID, a statement ID, and the statement's column names. It defines `close(mut self) -> None` and `def __drop__(mut self):`.
- `Transaction` is a non-Copy handle holding a connection ID and a transaction ID. It defines `commit(mut self) -> Result[None, Error]`, `rollback(mut self) -> Result[None, Error]`, `__exit__(mut self) -> None`, and `def __drop__(mut self):`. It also exposes query, execute, prepare, `last_insert_rowid`, and `changes` methods that verify the transaction is still active before running.
- `Row` is an owned Aura value holding column names (`list[str]`) and cell values (`list[Value]`). It supports indexed and named typed reads (`get_int`, `get_float`, `get_str`, `get_bytes`, plus `*_opt` nullable variants), `is_null`, `get`, `values`, `column_names`, `to_dict`, and `as_tuple2` / `as_tuple3` / `as_tuple4`.

## Error Cases And SQLite Codes

- Primary SQLite code `19` (`SQLITE_CONSTRAINT`) maps to `Error.Constraint(code, extended_code, message)`.
- Primary SQLite codes `5` (`SQLITE_BUSY`) and `6` (`SQLITE_LOCKED`) map to `Error.Busy(code, extended_code, message)`.
- All other SQLite engine error codes map to `Error.Sqlite(code, extended_code, message)`, keeping the exact numeric `code` and `extended_code`.
- Column type mismatches on `Row` typed accessors return `Error.TypeMismatch(column, expected, found)`. No implicit conversion occurs between SQLite storage classes.
- Passing multiple SQL statements to `execute`, `execute_named`, or `prepare` returns `Error.InvalidArgument`. Multi-statement scripts must use `execute_batch`.
- Passing an empty SQL string to `execute`, `execute_named`, or `prepare` returns `Error.InvalidArgument`.
- Positional parameter count mismatches, unknown named parameters, ambiguous bare parameter names, missing named parameters, out-of-range column indices, unknown column names, and negative `busy_timeout` durations return `Error.InvalidArgument`.
- Operating on a closed `Connection`, a closed `Statement`, a `Statement` whose parent `Connection` was closed, or a committed or rolled-back `Transaction` returns `Error.Closed`.

## Transaction And Handle Semantics

- The runtime keeps open connections in a process-wide synchronized registry keyed by monotonically increasing `int64` handle IDs starting at `1`. IDs are never reused.
- Each connection entry holds a `Mutex<ConnectionInner>` containing the `rusqlite::Connection`, a map of live prepared statement handles, and the active transaction ID if any.
- Every prepared statement belongs to its parent `ConnectionInner`. Closing a connection finalizes all remaining prepared statements and rolls back any uncommitted transaction before closing the underlying SQLite handle, so `sqlite3_close` never leaks or fails with `SQLITE_BUSY`.
- Closing a connection, statement, or transaction is idempotent.
- Blocking SQLite operations run through `run_blocking_io`, which executes inline when only one Aura task exists and offloads to the blocking-I/O worker pool when multiple tasks are active.
- Leaving a `with tx = try db.transaction():` block by fallthrough, `return`, `break`, `continue`, `try` error propagation, or a trap runs `tx.__exit__()`, which rolls back the transaction unless `tx.commit()` or `tx.rollback()` already finished it.

## What Is Left Out

- Nested savepoint transactions (`SAVEPOINT` / `RELEASE` API). A second `transaction()` while one is active fails with SQLite's own error.
- User-defined SQL functions, collations, virtual tables, and loadable extensions.
- Incremental BLOB streaming (`sqlite3_blob_open`), online backup API, and SQLite hooks (`update_hook`, `authorizer`, `progress_handler`).
- Connection pools and async SQLite drivers.
- ORM or compile-time SQL macro generation.
- Static-arity row unpacking beyond four columns (`as_tuple2` through `as_tuple4`); wider rows use typed `Row.get_*` reads or `Row.to_dict()`.
