//! The host implementation of Aura's builtin `sqlite` module.
//!
//! Each open database connection lives in a process-wide registry keyed by a
//! monotonically increasing `int64` handle that is never reused. Prepared
//! statements live inside their parent connection's `Mutex<ConnectionInner>`,
//! guaranteeing that every `sqlite3_stmt` is finalized before `sqlite3_close`
//! runs and that all SQLite calls on a connection are serialized.
//!
//! Host functions exchange only primitive values, lists, and tuples with
//! `crates/aura-compiler/std/sqlite.au`. `sqlite.Value` and `sqlite.Error` are
//! ordinary Aura enums in `std/sqlite.au`, so MIR and the direct native backend
//! share identical layouts without compiler special cases.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr, CString};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration as StdDuration;

use aura_core::types::Type;
use rusqlite::{ffi, Connection, OpenFlags};

use crate::bytes_codec::MAX_CODEC_OUTPUT_LEN;
use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::list_elements::ListElements;
use crate::runtime_value::host_builtins::HostBuiltinFn;
use crate::runtime_value::{
    run_blocking_io, SharedType, TupleValue, Value, VecValue, MAX_STRING_BYTES,
};

const OPEN_READ_WRITE_CREATE: i64 = 0;
const OPEN_READ_ONLY: i64 = 1;
const OPEN_MEMORY: i64 = 2;

const TX_DEFERRED: i64 = 0;
const TX_IMMEDIATE: i64 = 1;

const SQLITE_BUSY: i64 = 5;
const SQLITE_LOCKED: i64 = 6;
const SQLITE_CONSTRAINT: i64 = 19;

const STATUS_DONE: i64 = -1;
const STATUS_OK: i64 = 0;
const STATUS_SQLITE: i64 = 1;
const STATUS_CONSTRAINT: i64 = 2;
const STATUS_BUSY: i64 = 3;
const STATUS_INVALID_ARGUMENT: i64 = 4;
const STATUS_CLOSED: i64 = 5;

const TAG_NULL: i64 = 0;
const TAG_INT: i64 = 1;
const TAG_FLOAT: i64 = 2;
const TAG_TEXT: i64 = 3;
const TAG_BLOB: i64 = 4;

static NEXT_HANDLE_ID: AtomicI64 = AtomicI64::new(1);

fn next_handle_id() -> i64 {
    NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug, PartialEq)]
enum SqlValue {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Blob(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SqliteHostError {
    Sqlite {
        code: i64,
        extended_code: i64,
        message: String,
    },
    Constraint {
        code: i64,
        extended_code: i64,
        message: String,
    },
    Busy {
        code: i64,
        extended_code: i64,
        message: String,
    },
    InvalidArgument(String),
    Closed,
}

impl SqliteHostError {
    fn from_sqlite_code(code: i64, extended_code: i64, message: String) -> Self {
        match code {
            SQLITE_CONSTRAINT => Self::Constraint {
                code,
                extended_code,
                message,
            },
            SQLITE_BUSY | SQLITE_LOCKED => Self::Busy {
                code,
                extended_code,
                message,
            },
            _ => Self::Sqlite {
                code,
                extended_code,
                message,
            },
        }
    }

    fn from_rusqlite(error: rusqlite::Error) -> Self {
        match error {
            rusqlite::Error::SqliteFailure(ffi_err, message) => {
                let extended = i64::from(ffi_err.extended_code);
                let primary = if extended != 0 { extended & 0xFF } else { 1 };
                let text = message.unwrap_or_else(|| ffi_err.to_string());
                Self::from_sqlite_code(primary, if extended != 0 { extended } else { 1 }, text)
            }
            other => Self::Sqlite {
                code: 1,
                extended_code: 1,
                message: other.to_string(),
            },
        }
    }

    fn invalid_argument(message: impl Into<String>) -> Self {
        Self::InvalidArgument(message.into())
    }

    fn wire_parts(self) -> (i64, i64, i64, String) {
        match self {
            Self::Sqlite {
                code,
                extended_code,
                message,
            } => (STATUS_SQLITE, code, extended_code, message),
            Self::Constraint {
                code,
                extended_code,
                message,
            } => (STATUS_CONSTRAINT, code, extended_code, message),
            Self::Busy {
                code,
                extended_code,
                message,
            } => (STATUS_BUSY, code, extended_code, message),
            Self::InvalidArgument(message) => (STATUS_INVALID_ARGUMENT, 0, 0, message),
            Self::Closed => (STATUS_CLOSED, 0, 0, String::new()),
        }
    }
}

struct PreparedStmt {
    raw: *mut ffi::sqlite3_stmt,
    finished: bool,
}

// SAFETY: Every `PreparedStmt` is exclusively owned inside `ConnectionInner`
// behind its `Mutex`. Bundled SQLite is compiled with `SQLITE_THREADSAFE=1`,
// so transferring a `sqlite3_stmt` across threads under external mutex
// synchronization is sound.
unsafe impl Send for PreparedStmt {}

impl Drop for PreparedStmt {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            // SAFETY: `self.raw` was created by `sqlite3_prepare_v2` on the
            // owning `ConnectionInner::conn` and `ConnectionInner::drop`
            // drops all statements before dropping `conn`.
            unsafe {
                ffi::sqlite3_finalize(self.raw);
            }
            self.raw = std::ptr::null_mut();
        }
    }
}

struct ConnectionInner {
    // Field order matters: `active_stmts` is dropped before `conn`.
    active_stmts: HashMap<i64, PreparedStmt>,
    active_tx_id: Option<i64>,
    conn: Connection,
}

impl ConnectionInner {
    fn new(conn: Connection) -> Self {
        Self {
            active_stmts: HashMap::new(),
            active_tx_id: None,
            conn,
        }
    }

    fn raw_db(&self) -> *mut ffi::sqlite3 {
        // SAFETY: The returned handle is used only while holding the
        // `ConnectionInner` mutex, and never outlives `self.conn`.
        unsafe { self.conn.handle() }
    }

    fn verify_tx(&self, tx_id: i64) -> std::result::Result<(), SqliteHostError> {
        if tx_id == 0 {
            return Ok(());
        }
        if self.active_tx_id == Some(tx_id) && !self.conn.is_autocommit() {
            Ok(())
        } else {
            Err(SqliteHostError::Closed)
        }
    }

    fn shutdown(&mut self) {
        self.active_stmts.clear();
        if self.active_tx_id.take().is_some() && !self.conn.is_autocommit() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

impl Drop for ConnectionInner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

type ConnectionEntry = Arc<Mutex<Option<ConnectionInner>>>;

fn connection_registry() -> &'static RwLock<HashMap<i64, ConnectionEntry>> {
    static REGISTRY: OnceLock<RwLock<HashMap<i64, ConnectionEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

fn insert_connection(conn: Connection) -> i64 {
    let id = next_handle_id();
    let entry = Arc::new(Mutex::new(Some(ConnectionInner::new(conn))));
    let mut table = connection_registry()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    table.insert(id, entry);
    id
}

fn lookup_connection(conn_id: i64) -> Option<ConnectionEntry> {
    if conn_id <= 0 {
        return None;
    }
    let table = connection_registry()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    table.get(&conn_id).cloned()
}

fn remove_connection(conn_id: i64) -> Option<ConnectionEntry> {
    if conn_id <= 0 {
        return None;
    }
    let mut table = connection_registry()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    table.remove(&conn_id)
}

fn run_sqlite_blocking<T: Send + 'static>(
    op: impl FnOnce() -> std::result::Result<T, SqliteHostError> + Send + 'static,
) -> std::result::Result<T, SqliteHostError> {
    match run_blocking_io(move || Ok(op()), None) {
        Ok(result) => result,
        Err(error) => Err(SqliteHostError::Sqlite {
            code: 1,
            extended_code: 1,
            message: error.to_string(),
        }),
    }
}

fn with_open_connection<T: Send + 'static>(
    conn_id: i64,
    op: impl FnOnce(&mut ConnectionInner) -> std::result::Result<T, SqliteHostError> + Send + 'static,
) -> std::result::Result<T, SqliteHostError> {
    let Some(entry) = lookup_connection(conn_id) else {
        return Err(SqliteHostError::Closed);
    };
    run_sqlite_blocking(move || {
        let mut guard = entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(inner) = guard.as_mut() else {
            return Err(SqliteHostError::Closed);
        };
        op(inner)
    })
}

/// Returns true if `tail` contains any SQL tokens after skipping ASCII
/// whitespace and SQL comments (`-- ...` and `/* ... */`).
fn tail_has_sql(tail: &str) -> bool {
    let bytes = tail.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            let mut closed = false;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return true;
            }
            continue;
        }
        return true;
    }
    false
}

unsafe fn last_sqlite_error(db: *mut ffi::sqlite3, fallback_rc: c_int) -> SqliteHostError {
    let primary = ffi::sqlite3_errcode(db);
    let extended = ffi::sqlite3_extended_errcode(db);
    let msg_ptr = ffi::sqlite3_errmsg(db);
    let message = if msg_ptr.is_null() {
        format!("sqlite error {fallback_rc}")
    } else {
        CStr::from_ptr(msg_ptr).to_string_lossy().into_owned()
    };
    let extended_code = if extended != 0 {
        i64::from(extended)
    } else if primary != 0 {
        i64::from(primary)
    } else {
        i64::from(fallback_rc)
    };
    let primary_code = extended_code & 0xFF;
    SqliteHostError::from_sqlite_code(primary_code, extended_code, message)
}

fn prepare_single_stmt(
    db: *mut ffi::sqlite3,
    sql: &str,
) -> std::result::Result<PreparedStmt, SqliteHostError> {
    if sql.contains('\0') {
        return Err(SqliteHostError::invalid_argument(
            "SQL string must not contain NUL bytes",
        ));
    }
    let len = c_int::try_from(sql.len())
        .map_err(|_| SqliteHostError::invalid_argument("SQL string exceeds SQLite length limit"))?;
    let mut raw: *mut ffi::sqlite3_stmt = std::ptr::null_mut();
    let mut tail: *const c_char = std::ptr::null();
    // SAFETY: `db` is a valid open connection handle, `sql` bytes live for
    // the call and have length `len`.
    let rc = unsafe {
        ffi::sqlite3_prepare_v2(db, sql.as_ptr().cast::<c_char>(), len, &mut raw, &mut tail)
    };
    if rc != ffi::SQLITE_OK {
        // SAFETY: `db` is valid and just failed `sqlite3_prepare_v2`.
        return Err(unsafe { last_sqlite_error(db, rc) });
    }
    let stmt = PreparedStmt {
        raw,
        finished: false,
    };
    if stmt.raw.is_null() {
        return Err(SqliteHostError::invalid_argument("SQL string is empty"));
    }
    if !tail.is_null() {
        let start = sql.as_ptr() as usize;
        let tail_addr = tail as usize;
        if tail_addr >= start && tail_addr <= start + sql.len() {
            let offset = tail_addr - start;
            if tail_has_sql(&sql[offset..]) {
                return Err(SqliteHostError::invalid_argument(
                    "SQL string contains multiple statements; use execute_batch for multiple statements",
                ));
            }
        }
    }
    Ok(stmt)
}

fn bind_value_at(
    db: *mut ffi::sqlite3,
    stmt: *mut ffi::sqlite3_stmt,
    index: c_int,
    value: &SqlValue,
) -> std::result::Result<(), SqliteHostError> {
    // SAFETY: `stmt` is a live prepared statement on `db` and `index` is
    // 1-based within the statement's parameter range.
    let rc = unsafe {
        match value {
            SqlValue::Null => ffi::sqlite3_bind_null(stmt, index),
            SqlValue::Int(v) => ffi::sqlite3_bind_int64(stmt, index, *v),
            SqlValue::Float(v) => ffi::sqlite3_bind_double(stmt, index, *v),
            SqlValue::Text(s) => {
                let len = c_int::try_from(s.len()).map_err(|_| {
                    SqliteHostError::invalid_argument("text parameter exceeds SQLite length limit")
                })?;
                // Non-null pointer is required even when len == 0 so SQLite
                // binds an empty string instead of SQL NULL.
                ffi::sqlite3_bind_text(
                    stmt,
                    index,
                    s.as_ptr().cast::<c_char>(),
                    len,
                    ffi::SQLITE_TRANSIENT(),
                )
            }
            SqlValue::Blob(bytes) => {
                let len = c_int::try_from(bytes.len()).map_err(|_| {
                    SqliteHostError::invalid_argument("blob parameter exceeds SQLite length limit")
                })?;
                // `bytes.as_ptr()` is guaranteed non-null in Rust even for
                // empty slices, so SQLite binds an empty BLOB, not NULL.
                ffi::sqlite3_bind_blob(
                    stmt,
                    index,
                    bytes.as_ptr().cast(),
                    len,
                    ffi::SQLITE_TRANSIENT(),
                )
            }
        }
    };
    if rc != ffi::SQLITE_OK {
        // SAFETY: `db` is valid and just failed bind.
        return Err(unsafe { last_sqlite_error(db, rc) });
    }
    Ok(())
}

fn bind_positional(
    db: *mut ffi::sqlite3,
    stmt: &mut PreparedStmt,
    params: &[SqlValue],
) -> std::result::Result<(), SqliteHostError> {
    // SAFETY: `stmt.raw` is a live prepared statement on `db`.
    unsafe {
        ffi::sqlite3_reset(stmt.raw);
        ffi::sqlite3_clear_bindings(stmt.raw);
    }
    stmt.finished = false;
    // SAFETY: `stmt.raw` is valid.
    let expected = unsafe { ffi::sqlite3_bind_parameter_count(stmt.raw) } as usize;
    if params.len() != expected {
        return Err(SqliteHostError::invalid_argument(format!(
            "statement expects {expected} positional parameters, got {}",
            params.len()
        )));
    }
    for (i, value) in params.iter().enumerate() {
        let index = c_int::try_from(i + 1).map_err(|_| {
            SqliteHostError::invalid_argument("parameter index exceeds SQLite limit")
        })?;
        bind_value_at(db, stmt.raw, index, value)?;
    }
    Ok(())
}

fn resolve_named_param_index(
    stmt: *mut ffi::sqlite3_stmt,
    key: &str,
) -> std::result::Result<c_int, SqliteHostError> {
    if key.is_empty() || key.contains('\0') {
        return Err(SqliteHostError::invalid_argument(format!(
            "invalid named parameter `{key}`"
        )));
    }
    let exact = CString::new(key).map_err(|_| {
        SqliteHostError::invalid_argument(format!("invalid named parameter `{key}`"))
    })?;
    // SAFETY: `stmt` is valid and `exact` is NUL-terminated.
    let idx = unsafe { ffi::sqlite3_bind_parameter_index(stmt, exact.as_ptr()) };
    if idx > 0 {
        return Ok(idx);
    }
    if key.starts_with(':') || key.starts_with('@') || key.starts_with('$') {
        return Err(SqliteHostError::invalid_argument(format!(
            "unknown named parameter `{key}`"
        )));
    }
    let mut matched: Option<c_int> = None;
    for prefix in [':', '@', '$'] {
        let prefixed = format!("{prefix}{key}");
        let c_name = CString::new(prefixed).map_err(|_| {
            SqliteHostError::invalid_argument(format!("invalid named parameter `{key}`"))
        })?;
        // SAFETY: `stmt` is valid and `c_name` is NUL-terminated.
        let candidate = unsafe { ffi::sqlite3_bind_parameter_index(stmt, c_name.as_ptr()) };
        if candidate > 0 {
            if matched.is_some() {
                return Err(SqliteHostError::invalid_argument(format!(
                    "ambiguous bare parameter name `{key}`; use an explicit `:`, `@`, or `$` prefix"
                )));
            }
            matched = Some(candidate);
        }
    }
    matched.ok_or_else(|| {
        SqliteHostError::invalid_argument(format!("unknown named parameter `{key}`"))
    })
}

fn bind_named(
    db: *mut ffi::sqlite3,
    stmt: &mut PreparedStmt,
    params: &[(String, SqlValue)],
) -> std::result::Result<(), SqliteHostError> {
    // SAFETY: `stmt.raw` is a live prepared statement on `db`.
    unsafe {
        ffi::sqlite3_reset(stmt.raw);
        ffi::sqlite3_clear_bindings(stmt.raw);
    }
    stmt.finished = false;
    // SAFETY: `stmt.raw` is valid.
    let param_count = unsafe { ffi::sqlite3_bind_parameter_count(stmt.raw) } as usize;
    let mut bound = vec![false; param_count];
    for (key, value) in params {
        let index = resolve_named_param_index(stmt.raw, key)?;
        let slot = (index - 1) as usize;
        if bound[slot] {
            return Err(SqliteHostError::invalid_argument(format!(
                "duplicate binding for parameter `{key}`"
            )));
        }
        bind_value_at(db, stmt.raw, index, value)?;
        bound[slot] = true;
    }
    for (slot, was_bound) in bound.iter().enumerate() {
        if !*was_bound {
            // SAFETY: `stmt.raw` is valid and `slot + 1` is in `1..=param_count`.
            let name_ptr =
                unsafe { ffi::sqlite3_bind_parameter_name(stmt.raw, (slot + 1) as c_int) };
            let name = if name_ptr.is_null() {
                format!("?{}", slot + 1)
            } else {
                // SAFETY: `name_ptr` is a valid C string returned by SQLite.
                unsafe { CStr::from_ptr(name_ptr) }
                    .to_string_lossy()
                    .into_owned()
            };
            return Err(SqliteHostError::invalid_argument(format!(
                "missing parameter `{name}`"
            )));
        }
    }
    Ok(())
}

fn read_current_row(
    stmt: *mut ffi::sqlite3_stmt,
) -> std::result::Result<Vec<SqlValue>, SqliteHostError> {
    // SAFETY: `stmt` currently points to a valid row returned by `sqlite3_step`.
    let col_count = unsafe { ffi::sqlite3_column_count(stmt) };
    let mut cells = Vec::with_capacity(col_count.max(0) as usize);
    for col in 0..col_count {
        // SAFETY: `col` is in `0..col_count`.
        let col_type = unsafe { ffi::sqlite3_column_type(stmt, col) };
        let value = match col_type {
            ffi::SQLITE_NULL => SqlValue::Null,
            ffi::SQLITE_INTEGER => {
                // SAFETY: `col` is valid.
                SqlValue::Int(unsafe { ffi::sqlite3_column_int64(stmt, col) })
            }
            ffi::SQLITE_FLOAT => {
                // SAFETY: `col` is valid.
                SqlValue::Float(unsafe { ffi::sqlite3_column_double(stmt, col) })
            }
            ffi::SQLITE_TEXT => {
                // SAFETY: `col` is valid.
                let ptr = unsafe { ffi::sqlite3_column_text(stmt, col) };
                let len = unsafe { ffi::sqlite3_column_bytes(stmt, col) }.max(0) as usize;
                if len > MAX_STRING_BYTES {
                    return Err(SqliteHostError::invalid_argument(format!(
                        "text column exceeds Aura's {MAX_STRING_BYTES}-byte string limit"
                    )));
                }
                let text = if len == 0 || ptr.is_null() {
                    String::new()
                } else {
                    // SAFETY: `ptr` points to `len` readable bytes owned by SQLite for this row.
                    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
                    String::from_utf8_lossy(slice).into_owned()
                };
                SqlValue::Text(text)
            }
            ffi::SQLITE_BLOB => {
                // SAFETY: `col` is valid.
                let ptr = unsafe { ffi::sqlite3_column_blob(stmt, col) };
                let len = unsafe { ffi::sqlite3_column_bytes(stmt, col) }.max(0) as usize;
                if len > MAX_CODEC_OUTPUT_LEN {
                    return Err(SqliteHostError::invalid_argument(format!(
                        "blob column exceeds Aura's {MAX_CODEC_OUTPUT_LEN}-byte limit"
                    )));
                }
                let bytes = if len == 0 || ptr.is_null() {
                    Vec::new()
                } else {
                    // SAFETY: `ptr` points to `len` readable bytes owned by SQLite for this row.
                    unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }.to_vec()
                };
                SqlValue::Blob(bytes)
            }
            _ => SqlValue::Null,
        };
        cells.push(value);
    }
    Ok(cells)
}

fn step_stmt_to_completion(
    db: *mut ffi::sqlite3,
    stmt: &mut PreparedStmt,
) -> std::result::Result<i64, SqliteHostError> {
    loop {
        // SAFETY: `stmt.raw` is a live prepared statement on `db`.
        let rc = unsafe { ffi::sqlite3_step(stmt.raw) };
        match rc {
            ffi::SQLITE_ROW => continue,
            ffi::SQLITE_DONE => {
                // SAFETY: `db` is valid; read changes before reset.
                let changes = unsafe { ffi::sqlite3_changes64(db) };
                unsafe {
                    ffi::sqlite3_reset(stmt.raw);
                }
                stmt.finished = false;
                return Ok(changes);
            }
            _ => {
                // SAFETY: `db` is valid and just returned an error code.
                let err = unsafe { last_sqlite_error(db, rc) };
                unsafe {
                    ffi::sqlite3_reset(stmt.raw);
                }
                stmt.finished = true;
                return Err(err);
            }
        }
    }
}

fn query_stmt_all_rows(
    db: *mut ffi::sqlite3,
    stmt: &mut PreparedStmt,
) -> std::result::Result<Vec<Vec<SqlValue>>, SqliteHostError> {
    let mut rows = Vec::new();
    loop {
        // SAFETY: `stmt.raw` is a live prepared statement on `db`.
        let rc = unsafe { ffi::sqlite3_step(stmt.raw) };
        match rc {
            ffi::SQLITE_ROW => match read_current_row(stmt.raw) {
                Ok(row) => rows.push(row),
                Err(err) => {
                    unsafe {
                        ffi::sqlite3_reset(stmt.raw);
                    }
                    stmt.finished = true;
                    return Err(err);
                }
            },
            ffi::SQLITE_DONE => {
                unsafe {
                    ffi::sqlite3_reset(stmt.raw);
                }
                stmt.finished = false;
                return Ok(rows);
            }
            _ => {
                // SAFETY: `db` is valid and just returned an error code.
                let err = unsafe { last_sqlite_error(db, rc) };
                unsafe {
                    ffi::sqlite3_reset(stmt.raw);
                }
                stmt.finished = true;
                return Err(err);
            }
        }
    }
}

fn step_stmt_one_row(
    db: *mut ffi::sqlite3,
    stmt: &mut PreparedStmt,
) -> std::result::Result<Option<Vec<SqlValue>>, SqliteHostError> {
    if stmt.finished {
        return Ok(None);
    }
    // SAFETY: `stmt.raw` is a live prepared statement on `db`.
    let rc = unsafe { ffi::sqlite3_step(stmt.raw) };
    match rc {
        ffi::SQLITE_ROW => read_current_row(stmt.raw).map(Some),
        ffi::SQLITE_DONE => {
            stmt.finished = true;
            unsafe {
                ffi::sqlite3_reset(stmt.raw);
            }
            Ok(None)
        }
        _ => {
            // SAFETY: `db` is valid and just returned an error code.
            let err = unsafe { last_sqlite_error(db, rc) };
            stmt.finished = true;
            unsafe {
                ffi::sqlite3_reset(stmt.raw);
            }
            Err(err)
        }
    }
}

fn stmt_column_names(stmt: *mut ffi::sqlite3_stmt) -> Vec<String> {
    // SAFETY: `stmt` is a live prepared statement.
    let count = unsafe { ffi::sqlite3_column_count(stmt) };
    let mut names = Vec::with_capacity(count.max(0) as usize);
    for col in 0..count {
        // SAFETY: `col` is in `0..count`.
        let ptr = unsafe { ffi::sqlite3_column_name(stmt, col) };
        let name = if ptr.is_null() {
            String::new()
        } else {
            // SAFETY: `ptr` is a valid C string owned by SQLite.
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        };
        names.push(name);
    }
    names
}

// ---------------------------------------------------------------------------
// Wire decoding / encoding helpers (pure primitive/list/tuple boundary)
// ---------------------------------------------------------------------------

fn domain(message: impl Into<String>) -> Diagnostic {
    Diagnostic::coded("AU4001", message)
}

fn expect_arity(name: &str, args: &[Value], count: usize) -> Result<()> {
    if args.len() == count {
        Ok(())
    } else {
        Err(domain(format!(
            "`{name}` expects {count} arguments, found {}",
            args.len()
        )))
    }
}

fn int64_arg(name: &str, args: &[Value], index: usize) -> Result<i64> {
    match args.get(index) {
        Some(Value::Int(value)) => value.as_i128().and_then(|v| i64::try_from(v).ok()),
        _ => None,
    }
    .ok_or_else(|| {
        domain(format!(
            "`{name}` expects argument {} to be `int64`",
            index + 1
        ))
    })
}

fn string_arg(name: &str, args: &[Value], index: usize) -> Result<String> {
    match args.get(index) {
        Some(Value::String(text)) => Ok(text.to_string()),
        _ => Err(domain(format!(
            "`{name}` expects argument {} to be `str`",
            index + 1
        ))),
    }
}

fn duration_arg(name: &str, args: &[Value], index: usize) -> Result<i128> {
    match args.get(index) {
        Some(Value::Duration(nanos)) => Ok(*nanos),
        _ => Err(domain(format!(
            "`{name}` expects argument {} to be `Duration`",
            index + 1
        ))),
    }
}

fn int64_list_arg(name: &str, args: &[Value], index: usize) -> Result<Vec<i64>> {
    let Some(Value::Vec(list)) = args.get(index) else {
        return Err(domain(format!(
            "`{name}` expects argument {} to be `list[int64]`",
            index + 1
        )));
    };
    let mut out = Vec::with_capacity(list.elements.len());
    for item in list.elements.iter() {
        match &*item {
            Value::Int(v) => {
                let n = v
                    .as_i128()
                    .and_then(|x| i64::try_from(x).ok())
                    .ok_or_else(|| {
                        domain(format!(
                            "`{name}` expects `int64` elements in argument {}",
                            index + 1
                        ))
                    })?;
                out.push(n);
            }
            _ => {
                return Err(domain(format!(
                    "`{name}` expects `int64` elements in argument {}",
                    index + 1
                )));
            }
        }
    }
    Ok(out)
}

fn float64_list_arg(name: &str, args: &[Value], index: usize) -> Result<Vec<f64>> {
    let Some(Value::Vec(list)) = args.get(index) else {
        return Err(domain(format!(
            "`{name}` expects argument {} to be `list[float64]`",
            index + 1
        )));
    };
    let mut out = Vec::with_capacity(list.elements.len());
    for item in list.elements.iter() {
        match &*item {
            Value::Float(v) => out.push(*v),
            _ => {
                return Err(domain(format!(
                    "`{name}` expects `float64` elements in argument {}",
                    index + 1
                )));
            }
        }
    }
    Ok(out)
}

fn string_list_arg(name: &str, args: &[Value], index: usize) -> Result<Vec<String>> {
    let Some(Value::Vec(list)) = args.get(index) else {
        return Err(domain(format!(
            "`{name}` expects argument {} to be `list[str]`",
            index + 1
        )));
    };
    let mut out = Vec::with_capacity(list.elements.len());
    for item in list.elements.iter() {
        match &*item {
            Value::String(s) => out.push(s.to_string()),
            _ => {
                return Err(domain(format!(
                    "`{name}` expects `str` elements in argument {}",
                    index + 1
                )));
            }
        }
    }
    Ok(out)
}

fn bytes_from_value(name: &str, value: &Value) -> Result<Vec<u8>> {
    let Value::Vec(list) = value else {
        return Err(domain(format!("`{name}` expects `list[uint8]` blob")));
    };
    if let Some(slice) = list.elements.as_uint8() {
        return Ok(slice.to_vec());
    }
    let mut out = Vec::with_capacity(list.elements.len());
    for element in list.elements.iter() {
        match &*element {
            Value::Int(v) => {
                let byte = v
                    .as_i128()
                    .and_then(|n| u8::try_from(n).ok())
                    .ok_or_else(|| domain(format!("`{name}` expects `uint8` blob elements")))?;
                out.push(byte);
            }
            _ => return Err(domain(format!("`{name}` expects `uint8` blob elements"))),
        }
    }
    Ok(out)
}

fn blob_list_arg(name: &str, args: &[Value], index: usize) -> Result<Vec<Vec<u8>>> {
    let Some(Value::Vec(list)) = args.get(index) else {
        return Err(domain(format!(
            "`{name}` expects argument {} to be `list[list[uint8]]`",
            index + 1
        )));
    };
    let mut out = Vec::with_capacity(list.elements.len());
    for item in list.elements.iter() {
        out.push(bytes_from_value(name, &item)?);
    }
    Ok(out)
}

fn decode_packed_values(name: &str, args: &[Value], start: usize) -> Result<Vec<SqlValue>> {
    let tags = int64_list_arg(name, args, start)?;
    let ints = int64_list_arg(name, args, start + 1)?;
    let floats = float64_list_arg(name, args, start + 2)?;
    let texts = string_list_arg(name, args, start + 3)?;
    let blobs = blob_list_arg(name, args, start + 4)?;

    let mut int_idx = 0usize;
    let mut float_idx = 0usize;
    let mut text_idx = 0usize;
    let mut blob_idx = 0usize;
    let mut out = Vec::with_capacity(tags.len());
    for tag in tags {
        match tag {
            TAG_NULL => out.push(SqlValue::Null),
            TAG_INT => {
                let value = *ints
                    .get(int_idx)
                    .ok_or_else(|| domain(format!("`{name}` received malformed int payload")))?;
                int_idx += 1;
                out.push(SqlValue::Int(value));
            }
            TAG_FLOAT => {
                let value = *floats
                    .get(float_idx)
                    .ok_or_else(|| domain(format!("`{name}` received malformed float payload")))?;
                float_idx += 1;
                out.push(SqlValue::Float(value));
            }
            TAG_TEXT => {
                let value = texts
                    .get(text_idx)
                    .ok_or_else(|| domain(format!("`{name}` received malformed text payload")))?
                    .clone();
                text_idx += 1;
                out.push(SqlValue::Text(value));
            }
            TAG_BLOB => {
                let value = blobs
                    .get(blob_idx)
                    .ok_or_else(|| domain(format!("`{name}` received malformed blob payload")))?
                    .clone();
                blob_idx += 1;
                out.push(SqlValue::Blob(value));
            }
            other => {
                return Err(domain(format!(
                    "`{name}` received unknown sqlite value tag `{other}`"
                )));
            }
        }
    }
    Ok(out)
}

fn decode_packed_named(
    name: &str,
    args: &[Value],
    start: usize,
) -> Result<Vec<(String, SqlValue)>> {
    let names = string_list_arg(name, args, start)?;
    let values = decode_packed_values(name, args, start + 1)?;
    if names.len() != values.len() {
        return Err(domain(format!(
            "`{name}` received mismatched parameter names and values"
        )));
    }
    Ok(names.into_iter().zip(values).collect())
}

fn int_val(n: i64) -> Value {
    Value::Int(IntegerValue::from_i64(n))
}

fn int64_list_val(values: Vec<i64>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements: values.into_iter().map(int_val).collect(),
        str_view: Default::default(),
    })
}

fn float64_list_val(values: Vec<f64>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("float64"),
        elements: values.into_iter().map(Value::Float).collect(),
        str_view: Default::default(),
    })
}

fn string_list_val(values: Vec<String>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements: values.into_iter().map(Value::string).collect(),
        str_view: Default::default(),
    })
}

fn blob_type() -> Type {
    Type::Named("list".to_string(), vec![Type::named("uint8")])
}

fn blob_shared_type() -> SharedType {
    static TYPE: OnceLock<SharedType> = OnceLock::new();
    TYPE.get_or_init(|| SharedType::from(blob_type())).clone()
}

fn blob_list_val(blobs: Vec<Vec<u8>>) -> Value {
    Value::Vec(VecValue {
        element_type: blob_shared_type(),
        elements: blobs
            .into_iter()
            .map(|bytes| {
                Value::Vec(VecValue {
                    element_type: SharedType::named("uint8"),
                    elements: ListElements::from_uint8(bytes),
                    str_view: Default::default(),
                })
            })
            .collect(),
        str_view: Default::default(),
    })
}

fn unit_outcome(outcome: std::result::Result<(), SqliteHostError>) -> Value {
    let (status, code, extended_code, message) = match outcome {
        Ok(()) => (STATUS_OK, 0, 0, String::new()),
        Err(error) => error.wire_parts(),
    };
    Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("int64"),
            Type::named("int64"),
            Type::named("int64"),
            Type::named("str"),
        ]
        .into(),
        elements: vec![
            int_val(status),
            int_val(code),
            int_val(extended_code),
            Value::string(message),
        ],
    })
}

fn int_outcome(outcome: std::result::Result<i64, SqliteHostError>) -> Value {
    let (status, code, extended_code, value, message) = match outcome {
        Ok(value) => (STATUS_OK, 0, 0, value, String::new()),
        Err(error) => {
            let (status, code, extended_code, message) = error.wire_parts();
            (status, code, extended_code, 0, message)
        }
    };
    Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("int64"),
            Type::named("int64"),
            Type::named("int64"),
            Type::named("int64"),
            Type::named("str"),
        ]
        .into(),
        elements: vec![
            int_val(status),
            int_val(code),
            int_val(extended_code),
            int_val(value),
            Value::string(message),
        ],
    })
}

fn string_list_outcome(outcome: std::result::Result<Vec<String>, SqliteHostError>) -> Value {
    let (status, code, extended_code, items, message) = match outcome {
        Ok(items) => (STATUS_OK, 0, 0, items, String::new()),
        Err(error) => {
            let (status, code, extended_code, message) = error.wire_parts();
            (status, code, extended_code, Vec::new(), message)
        }
    };
    Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("int64"),
            Type::named("int64"),
            Type::named("int64"),
            Type::Named("list".to_string(), vec![Type::named("str")]),
            Type::named("str"),
        ]
        .into(),
        elements: vec![
            int_val(status),
            int_val(code),
            int_val(extended_code),
            string_list_val(items),
            Value::string(message),
        ],
    })
}

fn pack_rows_tuple(
    status: i64,
    code: i64,
    extended_code: i64,
    message: String,
    rows: Vec<Vec<SqlValue>>,
) -> Value {
    let row_count = rows.len() as i64;
    let mut tags = Vec::new();
    let mut ints = Vec::new();
    let mut floats = Vec::new();
    let mut texts = Vec::new();
    let mut blobs = Vec::new();
    for row in rows {
        for cell in row {
            match cell {
                SqlValue::Null => tags.push(TAG_NULL),
                SqlValue::Int(v) => {
                    tags.push(TAG_INT);
                    ints.push(v);
                }
                SqlValue::Float(v) => {
                    tags.push(TAG_FLOAT);
                    floats.push(v);
                }
                SqlValue::Text(s) => {
                    tags.push(TAG_TEXT);
                    texts.push(s);
                }
                SqlValue::Blob(b) => {
                    tags.push(TAG_BLOB);
                    blobs.push(b);
                }
            }
        }
    }
    Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("int64"),
            Type::named("int64"),
            Type::named("int64"),
            Type::named("str"),
            Type::named("int64"),
            Type::Named("list".to_string(), vec![Type::named("int64")]),
            Type::Named("list".to_string(), vec![Type::named("int64")]),
            Type::Named("list".to_string(), vec![Type::named("float64")]),
            Type::Named("list".to_string(), vec![Type::named("str")]),
            Type::Named("list".to_string(), vec![blob_type()]),
        ]
        .into(),
        elements: vec![
            int_val(status),
            int_val(code),
            int_val(extended_code),
            Value::string(message),
            int_val(row_count),
            int64_list_val(tags),
            int64_list_val(ints),
            float64_list_val(floats),
            string_list_val(texts),
            blob_list_val(blobs),
        ],
    })
}

fn step_outcome(outcome: std::result::Result<Option<Vec<SqlValue>>, SqliteHostError>) -> Value {
    match outcome {
        Ok(Some(row)) => pack_rows_tuple(STATUS_OK, 0, 0, String::new(), vec![row]),
        Ok(None) => pack_rows_tuple(STATUS_DONE, 0, 0, String::new(), Vec::new()),
        Err(error) => {
            let (status, code, extended_code, message) = error.wire_parts();
            pack_rows_tuple(status, code, extended_code, message, Vec::new())
        }
    }
}

fn rows_outcome(outcome: std::result::Result<Vec<Vec<SqlValue>>, SqliteHostError>) -> Value {
    match outcome {
        Ok(rows) => pack_rows_tuple(STATUS_OK, 0, 0, String::new(), rows),
        Err(error) => {
            let (status, code, extended_code, message) = error.wire_parts();
            pack_rows_tuple(status, code, extended_code, message, Vec::new())
        }
    }
}

// ---------------------------------------------------------------------------
// Host builtin entry points
// ---------------------------------------------------------------------------

pub fn host_sqlite_version(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_version";
    expect_arity(name, &args, 1)?;
    let _ = int64_arg(name, &args, 0)?;
    Ok(Value::string(rusqlite::version().to_string()))
}

pub fn host_sqlite_open(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_open";
    expect_arity(name, &args, 2)?;
    let path = string_arg(name, &args, 0)?;
    let mode = int64_arg(name, &args, 1)?;
    let outcome = run_sqlite_blocking(move || {
        let conn = match mode {
            OPEN_READ_WRITE_CREATE => Connection::open_with_flags(
                &path,
                OpenFlags::SQLITE_OPEN_READ_WRITE
                    | OpenFlags::SQLITE_OPEN_CREATE
                    | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ),
            OPEN_READ_ONLY => Connection::open_with_flags(
                &path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ),
            OPEN_MEMORY => Connection::open_in_memory(),
            _ => {
                return Err(SqliteHostError::invalid_argument(format!(
                    "invalid SQLite open mode `{mode}`"
                )));
            }
        }
        .map_err(SqliteHostError::from_rusqlite)?;
        Ok(insert_connection(conn))
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_close(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_close";
    expect_arity(name, &args, 1)?;
    let conn_id = int64_arg(name, &args, 0)?;
    if let Some(entry) = remove_connection(conn_id) {
        let mut guard = entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(mut inner) = guard.take() {
            inner.shutdown();
        }
    }
    Ok(Value::Unit)
}

pub fn host_sqlite_is_closed(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_is_closed";
    expect_arity(name, &args, 1)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let closed = match lookup_connection(conn_id) {
        None => true,
        Some(entry) => entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none(),
    };
    Ok(Value::Bool(closed))
}

pub fn host_sqlite_busy_timeout(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_busy_timeout";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let nanos = duration_arg(name, &args, 1)?;
    if nanos < 0 {
        return Ok(unit_outcome(Err(SqliteHostError::invalid_argument(
            "busy timeout must be non-negative",
        ))));
    }
    let millis = nanos / 1_000_000;
    let Ok(millis_u64) = u64::try_from(millis) else {
        return Ok(unit_outcome(Err(SqliteHostError::invalid_argument(
            "busy timeout exceeds supported range",
        ))));
    };
    if millis_u64 > i32::MAX as u64 {
        return Ok(unit_outcome(Err(SqliteHostError::invalid_argument(
            "busy timeout exceeds SQLite's millisecond limit",
        ))));
    }
    let duration = StdDuration::from_millis(millis_u64);
    let outcome = with_open_connection(conn_id, move |inner| {
        inner
            .conn
            .busy_timeout(duration)
            .map_err(SqliteHostError::from_rusqlite)
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_last_insert_rowid(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_last_insert_rowid";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        Ok(inner.conn.last_insert_rowid())
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_changes(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_changes";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        // SAFETY: `raw_db` is valid while the mutex is held.
        Ok(unsafe { ffi::sqlite3_changes64(inner.raw_db()) })
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_in_transaction(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_in_transaction";
    expect_arity(name, &args, 1)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let outcome = with_open_connection(conn_id, |inner| Ok(i64::from(!inner.conn.is_autocommit())));
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_execute(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_execute";
    expect_arity(name, &args, 8)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let sql = string_arg(name, &args, 2)?;
    let params = decode_packed_values(name, &args, 3)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        let db = inner.raw_db();
        let mut stmt = prepare_single_stmt(db, &sql)?;
        bind_positional(db, &mut stmt, &params)?;
        step_stmt_to_completion(db, &mut stmt)
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_execute_named(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_execute_named";
    expect_arity(name, &args, 9)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let sql = string_arg(name, &args, 2)?;
    let params = decode_packed_named(name, &args, 3)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        let db = inner.raw_db();
        let mut stmt = prepare_single_stmt(db, &sql)?;
        bind_named(db, &mut stmt, &params)?;
        step_stmt_to_completion(db, &mut stmt)
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_execute_batch(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_execute_batch";
    expect_arity(name, &args, 3)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let sql = string_arg(name, &args, 2)?;
    if sql.contains('\0') {
        return Ok(unit_outcome(Err(SqliteHostError::invalid_argument(
            "SQL string must not contain NUL bytes",
        ))));
    }
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        inner
            .conn
            .execute_batch(&sql)
            .map_err(SqliteHostError::from_rusqlite)
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_prepare(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_prepare";
    expect_arity(name, &args, 3)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let sql = string_arg(name, &args, 2)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        let db = inner.raw_db();
        let stmt = prepare_single_stmt(db, &sql)?;
        let stmt_id = next_handle_id();
        inner.active_stmts.insert(stmt_id, stmt);
        Ok(stmt_id)
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_stmt_close(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_stmt_close";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    if let Some(entry) = lookup_connection(conn_id) {
        let mut guard = entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(inner) = guard.as_mut() {
            inner.active_stmts.remove(&stmt_id);
        }
    }
    Ok(Value::Unit)
}

fn with_open_stmt<T: Send + 'static>(
    conn_id: i64,
    stmt_id: i64,
    op: impl FnOnce(*mut ffi::sqlite3, &mut PreparedStmt) -> std::result::Result<T, SqliteHostError>
        + Send
        + 'static,
) -> std::result::Result<T, SqliteHostError> {
    with_open_connection(conn_id, move |inner| {
        let db = inner.raw_db();
        let Some(stmt) = inner.active_stmts.get_mut(&stmt_id) else {
            return Err(SqliteHostError::Closed);
        };
        op(db, stmt)
    })
}

pub fn host_sqlite_stmt_column_count(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_column_count";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_stmt(conn_id, stmt_id, |_db, stmt| {
        // SAFETY: `stmt.raw` is valid.
        Ok(i64::from(unsafe { ffi::sqlite3_column_count(stmt.raw) }))
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_stmt_column_names(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_column_names";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_stmt(conn_id, stmt_id, |_db, stmt| {
        Ok(stmt_column_names(stmt.raw))
    });
    Ok(string_list_outcome(outcome))
}

pub fn host_sqlite_stmt_parameter_count(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_parameter_count";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_stmt(conn_id, stmt_id, |_db, stmt| {
        // SAFETY: `stmt.raw` is valid.
        Ok(i64::from(unsafe {
            ffi::sqlite3_bind_parameter_count(stmt.raw)
        }))
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_stmt_bind(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_stmt_bind";
    expect_arity(name, &args, 7)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let params = decode_packed_values(name, &args, 2)?;
    let outcome = with_open_stmt(conn_id, stmt_id, move |db, stmt| {
        bind_positional(db, stmt, &params)
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_stmt_bind_named(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_bind_named";
    expect_arity(name, &args, 8)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let params = decode_packed_named(name, &args, 2)?;
    let outcome = with_open_stmt(conn_id, stmt_id, move |db, stmt| {
        bind_named(db, stmt, &params)
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_stmt_reset(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_stmt_reset";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_stmt(conn_id, stmt_id, |_db, stmt| {
        // SAFETY: `stmt.raw` is valid.
        unsafe {
            ffi::sqlite3_reset(stmt.raw);
        }
        stmt.finished = false;
        Ok(())
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_stmt_step(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_stmt_step";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_stmt(conn_id, stmt_id, step_stmt_one_row);
    Ok(step_outcome(outcome))
}

pub fn host_sqlite_stmt_execute(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_execute";
    expect_arity(name, &args, 7)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let params = decode_packed_values(name, &args, 2)?;
    let outcome = with_open_stmt(conn_id, stmt_id, move |db, stmt| {
        bind_positional(db, stmt, &params)?;
        step_stmt_to_completion(db, stmt)
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_stmt_execute_named(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_execute_named";
    expect_arity(name, &args, 8)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let params = decode_packed_named(name, &args, 2)?;
    let outcome = with_open_stmt(conn_id, stmt_id, move |db, stmt| {
        bind_named(db, stmt, &params)?;
        step_stmt_to_completion(db, stmt)
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_stmt_query(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_stmt_query";
    expect_arity(name, &args, 7)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let params = decode_packed_values(name, &args, 2)?;
    let outcome = with_open_stmt(conn_id, stmt_id, move |db, stmt| {
        bind_positional(db, stmt, &params)?;
        query_stmt_all_rows(db, stmt)
    });
    Ok(rows_outcome(outcome))
}

pub fn host_sqlite_stmt_query_named(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_stmt_query_named";
    expect_arity(name, &args, 8)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let stmt_id = int64_arg(name, &args, 1)?;
    let params = decode_packed_named(name, &args, 2)?;
    let outcome = with_open_stmt(conn_id, stmt_id, move |db, stmt| {
        bind_named(db, stmt, &params)?;
        query_stmt_all_rows(db, stmt)
    });
    Ok(rows_outcome(outcome))
}

pub fn host_sqlite_tx_begin(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_tx_begin";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let mode = int64_arg(name, &args, 1)?;
    let sql = match mode {
        TX_DEFERRED => "BEGIN DEFERRED",
        TX_IMMEDIATE => "BEGIN IMMEDIATE",
        _ => {
            return Ok(int_outcome(Err(SqliteHostError::invalid_argument(
                format!("invalid transaction mode `{mode}`"),
            ))));
        }
    };
    let outcome = with_open_connection(conn_id, move |inner| {
        inner
            .conn
            .execute_batch(sql)
            .map_err(SqliteHostError::from_rusqlite)?;
        let tx_id = next_handle_id();
        inner.active_tx_id = Some(tx_id);
        Ok(tx_id)
    });
    Ok(int_outcome(outcome))
}

pub fn host_sqlite_tx_commit(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let name = "sqlite::__aura_tx_commit";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        match inner.conn.execute_batch("COMMIT") {
            Ok(()) => {
                inner.active_tx_id = None;
                Ok(())
            }
            Err(error) => {
                if inner.conn.is_autocommit() {
                    inner.active_tx_id = None;
                }
                Err(SqliteHostError::from_rusqlite(error))
            }
        }
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_tx_rollback(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_tx_rollback";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let outcome = with_open_connection(conn_id, move |inner| {
        inner.verify_tx(tx_id)?;
        inner.active_tx_id = None;
        if !inner.conn.is_autocommit() {
            inner
                .conn
                .execute_batch("ROLLBACK")
                .map_err(SqliteHostError::from_rusqlite)?;
        }
        Ok(())
    });
    Ok(unit_outcome(outcome))
}

pub fn host_sqlite_tx_finish_drop(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_tx_finish_drop";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    if let Some(entry) = lookup_connection(conn_id) {
        let mut guard = entry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(inner) = guard.as_mut() {
            if inner.active_tx_id == Some(tx_id) {
                inner.active_tx_id = None;
                if !inner.conn.is_autocommit() {
                    let _ = inner.conn.execute_batch("ROLLBACK");
                }
            }
        }
    }
    Ok(Value::Unit)
}

pub fn host_sqlite_tx_is_active(
    args: Vec<Value>,
    _program_args: Option<&[String]>,
) -> Result<Value> {
    let name = "sqlite::__aura_tx_is_active";
    expect_arity(name, &args, 2)?;
    let conn_id = int64_arg(name, &args, 0)?;
    let tx_id = int64_arg(name, &args, 1)?;
    let active = match lookup_connection(conn_id) {
        None => false,
        Some(entry) => {
            let guard = entry
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.as_ref().is_some_and(|inner| {
                inner.active_tx_id == Some(tx_id) && !inner.conn.is_autocommit()
            })
        }
    };
    Ok(Value::Bool(active))
}

pub fn sqlite_host_function(name: &str) -> Option<HostBuiltinFn> {
    let function: HostBuiltinFn = match name {
        "sqlite::__aura_version" => host_sqlite_version,
        "sqlite::__aura_open" => host_sqlite_open,
        "sqlite::__aura_close" => host_sqlite_close,
        "sqlite::__aura_is_closed" => host_sqlite_is_closed,
        "sqlite::__aura_busy_timeout" => host_sqlite_busy_timeout,
        "sqlite::__aura_last_insert_rowid" => host_sqlite_last_insert_rowid,
        "sqlite::__aura_changes" => host_sqlite_changes,
        "sqlite::__aura_in_transaction" => host_sqlite_in_transaction,
        "sqlite::__aura_execute" => host_sqlite_execute,
        "sqlite::__aura_execute_named" => host_sqlite_execute_named,
        "sqlite::__aura_execute_batch" => host_sqlite_execute_batch,
        "sqlite::__aura_prepare" => host_sqlite_prepare,
        "sqlite::__aura_stmt_close" => host_sqlite_stmt_close,
        "sqlite::__aura_stmt_column_count" => host_sqlite_stmt_column_count,
        "sqlite::__aura_stmt_column_names" => host_sqlite_stmt_column_names,
        "sqlite::__aura_stmt_parameter_count" => host_sqlite_stmt_parameter_count,
        "sqlite::__aura_stmt_bind" => host_sqlite_stmt_bind,
        "sqlite::__aura_stmt_bind_named" => host_sqlite_stmt_bind_named,
        "sqlite::__aura_stmt_reset" => host_sqlite_stmt_reset,
        "sqlite::__aura_stmt_step" => host_sqlite_stmt_step,
        "sqlite::__aura_stmt_execute" => host_sqlite_stmt_execute,
        "sqlite::__aura_stmt_execute_named" => host_sqlite_stmt_execute_named,
        "sqlite::__aura_stmt_query" => host_sqlite_stmt_query,
        "sqlite::__aura_stmt_query_named" => host_sqlite_stmt_query_named,
        "sqlite::__aura_tx_begin" => host_sqlite_tx_begin,
        "sqlite::__aura_tx_commit" => host_sqlite_tx_commit,
        "sqlite::__aura_tx_rollback" => host_sqlite_tx_rollback,
        "sqlite::__aura_tx_finish_drop" => host_sqlite_tx_finish_drop,
        "sqlite::__aura_tx_is_active" => host_sqlite_tx_is_active,
        _ => return None,
    };
    Some(function)
}

#[cfg(test)]
#[path = "sqlite_host_tests.rs"]
mod tests;
