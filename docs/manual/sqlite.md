# SQLite Module

The `sqlite` module embeds SQLite in the Aura runtime. A program opens a file-backed or in-memory database, runs parameterized SQL statements, reads typed columns, and groups writes inside scoped transactions without installing a system SQLite library.

```aura
import sqlite
```

## Public API

### Module Functions

| API | Signature | Behavior |
| --- | --- | --- |
| `sqlite.open` | `open(path: str) -> Result[sqlite.Connection, sqlite.Error]` | Opens a database file for reading and writing and creates it if missing. |
| `sqlite.open_read_only` | `open_read_only(path: str) -> Result[sqlite.Connection, sqlite.Error]` | Opens an existing database file in read-only mode. |
| `sqlite.open_memory` | `open_memory() -> Result[sqlite.Connection, sqlite.Error]` | Opens a private in-memory database. |
| `sqlite.version` | `version() -> str` | Returns the bundled SQLite library version string. |
| `sqlite.error_code` | `error_code(error: sqlite.Error) -> int64 \| None` | Returns the primary SQLite numeric error code, or `None` for non-engine errors. |
| `sqlite.extended_error_code` | `extended_error_code(error: sqlite.Error) -> int64 \| None` | Returns the extended SQLite numeric error code, or `None` for non-engine errors. |
| `sqlite.error_message` | `error_message(error: sqlite.Error) -> str` | Formats any `sqlite.Error` as a readable string. |

### `Connection` Methods

| API | Signature | Behavior |
| --- | --- | --- |
| `Connection.close` | `close(mut self) -> None` | Closes the connection, finalizes remaining statements, and rolls back any open transaction. |
| `Connection.is_closed` | `is_closed(self) -> bool` | Reports whether the connection is closed. |
| `Connection.busy_timeout` | `busy_timeout(self, timeout: Duration) -> Result[None, sqlite.Error]` | Sets how long SQLite waits on a locked database before returning `Error.Busy`. |
| `Connection.execute` | `execute(self, sql: str, params: list[sqlite.Value]) -> Result[int64, sqlite.Error]` | Runs one SQL statement with positional parameters and returns rows changed. |
| `Connection.execute_named` | `execute_named(self, sql: str, params: dict[str, sqlite.Value]) -> Result[int64, sqlite.Error]` | Runs one SQL statement with named parameters and returns rows changed. |
| `Connection.execute_batch` | `execute_batch(self, sql: str) -> Result[None, sqlite.Error]` | Runs one or more semicolon-separated SQL statements without parameters. |
| `Connection.prepare` | `prepare(self, sql: str) -> Result[sqlite.Statement, sqlite.Error]` | Prepares one SQL statement for reuse or row-by-row streaming. |
| `Connection.query` | `query(self, sql: str, params: list[sqlite.Value]) -> Result[list[sqlite.Row], sqlite.Error]` | Runs a query with positional parameters and collects all rows. |
| `Connection.query_named` | `query_named(self, sql: str, params: dict[str, sqlite.Value]) -> Result[list[sqlite.Row], sqlite.Error]` | Runs a query with named parameters and collects all rows. |
| `Connection.query_row` | `query_row(self, sql: str, params: list[sqlite.Value]) -> Result[sqlite.Row \| None, sqlite.Error]` | Runs a query with positional parameters and returns the first row or `None`. |
| `Connection.query_row_named` | `query_row_named(self, sql: str, params: dict[str, sqlite.Value]) -> Result[sqlite.Row \| None, sqlite.Error]` | Runs a query with named parameters and returns the first row or `None`. |
| `Connection.query_dicts` | `query_dicts(self, sql: str, params: list[sqlite.Value]) -> Result[list[dict[str, sqlite.Value]], sqlite.Error]` | Runs a query with positional parameters and returns each row as a dictionary. |
| `Connection.query_dicts_named` | `query_dicts_named(self, sql: str, params: dict[str, sqlite.Value]) -> Result[list[dict[str, sqlite.Value]], sqlite.Error]` | Runs a query with named parameters and returns each row as a dictionary. |
| `Connection.transaction` | `transaction(self) -> Result[sqlite.Transaction, sqlite.Error]` | Starts a deferred transaction with `BEGIN DEFERRED`. |
| `Connection.transaction_immediate` | `transaction_immediate(self) -> Result[sqlite.Transaction, sqlite.Error]` | Starts an immediate write transaction with `BEGIN IMMEDIATE`. |
| `Connection.last_insert_rowid` | `last_insert_rowid(self) -> Result[int64, sqlite.Error]` | Returns the rowid of the most recent successful `INSERT`. |
| `Connection.changes` | `changes(self) -> Result[int64, sqlite.Error]` | Returns the number of rows changed by the most recent DML statement. |
| `Connection.in_transaction` | `in_transaction(self) -> Result[bool, sqlite.Error]` | Reports whether the connection is inside an active transaction. |

### `Statement` Methods

| API | Signature | Behavior |
| --- | --- | --- |
| `Statement.close` | `close(mut self) -> None` | Finalizes the prepared statement immediately. |
| `Statement.column_count` | `column_count(self) -> Result[int64, sqlite.Error]` | Returns the number of result columns. |
| `Statement.column_names` | `column_names(self) -> Result[list[str], sqlite.Error]` | Returns the result column names in order. |
| `Statement.parameter_count` | `parameter_count(self) -> Result[int64, sqlite.Error]` | Returns the number of bind parameters. |
| `Statement.bind` | `bind(mut self, params: list[sqlite.Value]) -> Result[None, sqlite.Error]` | Resets the statement, clears prior bindings, and binds positional parameters. |
| `Statement.bind_named` | `bind_named(mut self, params: dict[str, sqlite.Value]) -> Result[None, sqlite.Error]` | Resets the statement, clears prior bindings, and binds named parameters. |
| `Statement.reset` | `reset(mut self) -> Result[None, sqlite.Error]` | Resets the cursor to the start of the statement. |
| `Statement.next_row` | `next_row(mut self) -> Result[sqlite.Row \| None, sqlite.Error]` | Steps one row forward and returns `None` after the last row. |
| `Statement.execute` | `execute(mut self, params: list[sqlite.Value]) -> Result[int64, sqlite.Error]` | Binds positional parameters, runs to completion, and returns rows changed. |
| `Statement.execute_named` | `execute_named(mut self, params: dict[str, sqlite.Value]) -> Result[int64, sqlite.Error]` | Binds named parameters, runs to completion, and returns rows changed. |
| `Statement.query` | `query(mut self, params: list[sqlite.Value]) -> Result[list[sqlite.Row], sqlite.Error]` | Binds positional parameters and returns all rows. |
| `Statement.query_named` | `query_named(mut self, params: dict[str, sqlite.Value]) -> Result[list[sqlite.Row], sqlite.Error]` | Binds named parameters and returns all rows. |
| `Statement.query_row` | `query_row(mut self, params: list[sqlite.Value]) -> Result[sqlite.Row \| None, sqlite.Error]` | Binds positional parameters and returns the first row or `None`. |
| `Statement.query_row_named` | `query_row_named(mut self, params: dict[str, sqlite.Value]) -> Result[sqlite.Row \| None, sqlite.Error]` | Binds named parameters and returns the first row or `None`. |
| `Statement.query_dicts` | `query_dicts(mut self, params: list[sqlite.Value]) -> Result[list[dict[str, sqlite.Value]], sqlite.Error]` | Binds positional parameters and returns rows as dictionaries. |
| `Statement.query_dicts_named` | `query_dicts_named(mut self, params: dict[str, sqlite.Value]) -> Result[list[dict[str, sqlite.Value]], sqlite.Error]` | Binds named parameters and returns rows as dictionaries. |

### `Transaction` Methods

`Transaction` provides `commit(mut self) -> Result[None, sqlite.Error]`, `rollback(mut self) -> Result[None, sqlite.Error]`, `is_active(self) -> bool`, and `__exit__(mut self) -> None`. It also provides `execute`, `execute_named`, `execute_batch`, `prepare`, `query`, `query_named`, `query_row`, `query_row_named`, `query_dicts`, `query_dicts_named`, `last_insert_rowid`, and `changes` with the same signatures as `Connection`. Calling any method on a committed or rolled-back transaction returns `Error.Closed`.

### `Row` Methods

| API | Signature | Behavior |
| --- | --- | --- |
| `Row.len` | `len(self) -> int64` | Returns the column count. |
| `Row.column_names` | `column_names(self) -> list[str]` | Returns all column names in order. |
| `Row.column_name` | `column_name(self, index: int64) -> str \| None` | Returns the name of column `index`, or `None` if out of range. |
| `Row.column_index` | `column_index(self, name: str) -> int64 \| None` | Returns the index of the first column named `name`, or `None`. |
| `Row.values` | `values(self) -> list[sqlite.Value]` | Returns all column values in order. |
| `Row.to_dict` | `to_dict(self) -> dict[str, sqlite.Value]` | Returns a dictionary mapping each column name to its value. |
| `Row.get`, `Row.get_by_name` | `get(self, index: int64) -> Result[sqlite.Value, sqlite.Error]` | Returns the raw `sqlite.Value` at an index or column name. |
| `Row.is_null`, `Row.is_null_by_name` | `is_null(self, index: int64) -> Result[bool, sqlite.Error]` | Reports whether the column holds SQL `NULL`. |
| `Row.get_int`, `Row.get_float`, `Row.get_str`, `Row.get_bytes` | `get_int(self, index: int64) -> Result[int64, sqlite.Error]` | Reads an exact SQLite storage class by index, or returns `Error.TypeMismatch`. |
| `Row.get_int_opt`, `Row.get_float_opt`, `Row.get_str_opt`, `Row.get_bytes_opt` | `get_int_opt(self, index: int64) -> Result[int64 \| None, sqlite.Error]` | Reads a nullable column by index, mapping SQL `NULL` to `None`. |
| `Row.get_*_by_name`, `Row.get_*_opt_by_name` | `get_str_by_name(self, name: str) -> Result[str, sqlite.Error]` | Performs the same typed and nullable reads by column name. |
| `Row.as_tuple2`, `Row.as_tuple3`, `Row.as_tuple4` | `as_tuple2(self) -> Result[(sqlite.Value, sqlite.Value), sqlite.Error]` | Unpacks a two-, three-, or four-column row as a fixed-arity tuple. |

## Example

<<< ../../examples/sqlite/tasks_db.au{aura}

Running this example prints:

```text
rolled back on constraint code 19
task 1: design schema (p1, hours=1.5, note_bytes=2, done=1)
task 2: write tests (p2, hours=none, note_bytes=0, done=0)
task 3: ship release (p3, hours=2.25, note_bytes=0, done=0)
tuple: (1, design schema, 1)
tuple: (2, write tests, 0)
tuple: (3, ship release, 0)
done dict: design schema
```

## Values And Parameter Binding

Always bind dynamic inputs with parameters instead of building SQL strings.

`sqlite.Value` models SQLite's five storage classes:

| Variant | Payload | SQLite Storage Class |
| --- | --- | --- |
| `sqlite.Value.Null` | none | `NULL` |
| `sqlite.Value.Int(v)` | `int64` | `INTEGER` |
| `sqlite.Value.Float(v)` | `float64` | `REAL` |
| `sqlite.Value.Text(v)` | `str` | `TEXT` |
| `sqlite.Value.Blob(v)` | `list[uint8]` | `BLOB` |

- Positional parameters use `?` or `?N` placeholders with `list[sqlite.Value]`. The argument count must match the statement's parameter count.
- Named parameters use `:name`, `@name`, or `$name` placeholders with `dict[str, sqlite.Value]`. Dictionary keys accept the exact prefixed SQLite name or an unambiguous bare name. Every parameter in the statement must be bound, and unknown names return `Error.InvalidArgument`.
- Empty strings `""` and empty byte lists `b""` bind and read back as `Value.Text("")` and `Value.Blob(b"")`, not `Value.Null`.
- Per SQLite semantics, binding an IEEE 754 `NaN` float stores SQL `NULL`.
- `execute`, `execute_named`, and `prepare` accept one SQL statement and reject trailing statements with `Error.InvalidArgument`. Use `execute_batch` for multi-statement schema scripts.

## Iterating Rows As Tuples Or Dictionaries

Aura tuples have fixed static arity. Choose the iteration form that fits the query:

- Stream rows one at a time with `with stmt = try db.prepare(sql):` and `stmt.next_row()`, then extract typed columns with `get_int`, `get_str`, `get_float_opt`, or `get_bytes_opt`.
- Collect typed fixed-arity tuples in a `list[(int64, str)]` when you want static column types across a loop.
- Use `row.as_tuple2()`, `row.as_tuple3()`, or `row.as_tuple4()` to unpack two- to four-column rows into `sqlite.Value` tuples.
- Use `query_dicts` or `row.to_dict()` to inspect rows as `dict[str, sqlite.Value]`.

`Row` typed getters perform no implicit conversion between SQLite storage classes. Reading an `INTEGER` column with `get_str` or `get_float` returns `Error.TypeMismatch`.

## Transactions And Scoped Cleanup

`Connection`, `Statement`, and `Transaction` are non-Copy handles that release their SQLite resources when closed or dropped.

- Use `with db = try sqlite.open(path):` to close a connection deterministically. Closing a connection finalizes all remaining prepared statements and rolls back any active transaction.
- Use `with stmt = try db.prepare(sql):` to finalize a statement when a query finishes.
- Use `with tx = try db.transaction():` or `with tx = try db.transaction_immediate():` to scope a transaction. Call `try tx.commit()` to persist changes, or `try tx.rollback()` to discard them explicitly. Leaving the `with` block without committing rolls the transaction back automatically, including on `try` error propagation and runtime traps.

## Error Model

| Variant | Fields | Meaning |
| --- | --- | --- |
| `Error.Constraint` | `code: int64`, `extended_code: int64`, `message: str` | SQLite constraint violation, primary code `19` (`SQLITE_CONSTRAINT`). |
| `Error.Busy` | `code: int64`, `extended_code: int64`, `message: str` | Database file or table lock contention, primary code `5` (`SQLITE_BUSY`) or `6` (`SQLITE_LOCKED`). |
| `Error.Sqlite` | `code: int64`, `extended_code: int64`, `message: str` | Any other SQLite engine error, such as syntax error (`1`), read-only write (`8`), or open failure (`14`). |
| `Error.TypeMismatch` | `column: str`, `expected: str`, `found: str` | A `Row` typed accessor encountered a different SQLite storage class. |
| `Error.InvalidArgument` | `message: str` | Invalid SQL shape, parameter mismatch, bad column index or name, or negative busy timeout. |
| `Error.Closed` | none | Operation called on a closed connection, closed statement, or finished transaction. |

`sqlite.Error` implements `Display`. Use `sqlite.error_code(err)` and `sqlite.extended_error_code(err)` to inspect numeric SQLite codes without matching each engine variant separately. Use `sqlite.error_message(err)` to format any `sqlite.Error` as a human-readable message.

## Backend Support

The MIR interpreter and the direct native backend use the same bundled SQLite implementation. Blocking SQLite operations run on Aura's blocking-I/O pool when multiple lightweight tasks are active, and run inline when only one task exists. A program that does not import `sqlite` links no SQLite code.

## Limits

- Nested savepoint transactions are not implemented. Calling `transaction()` while a transaction is active returns a SQLite error.
- User-defined SQL functions, collations, virtual tables, loadable extensions, online backups, and incremental BLOB streaming are not implemented.
- Foreign key enforcement follows SQLite's default and is disabled on a new connection until `PRAGMA foreign_keys = ON` runs.
- Text columns are capped at Aura's 64 MiB string limit, and blob columns are capped at Aura's 64 MiB byte-codec limit.
- `as_tuple2`, `as_tuple3`, and `as_tuple4` cover rows up to four columns. Wider rows use typed column accessors or `to_dict()`.

Design record: [ADR-0190: SQLite module](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0190-sqlite-module.md).
