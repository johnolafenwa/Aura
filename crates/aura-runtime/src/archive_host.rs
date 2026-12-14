//! Streaming host implementation for the `zip` and `tar` archive modules.
//!
//! File-backed readers and writers stream payloads in 64 KiB chunks instead of
//! loading entire archives or entries into memory. Extraction enforces path
//! traversal checks, symlink and hardlink policies, `O_NOFOLLOW` writes on
//! Unix, and streaming entry-count and byte-count limits.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use flate2::read::{DeflateDecoder, MultiGzDecoder};
use flate2::write::GzEncoder;
use flate2::{Compression, Crc};
use tar::{Builder as TarBuilder, EntryType, Header as TarHeader};
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::list_elements::ListElements;
use crate::runtime_value::{SharedType, TupleValue, Value, VecValue};
use aura_core::types::Type;

#[path = "zstd_host.rs"]
pub(crate) mod zstd_host;

const STREAM_CHUNK_BYTES: usize = 64 * 1024;
const MAX_CHUNK_REQUEST: i64 = 64 * 1024 * 1024;
const MAX_TAR_METADATA_BYTES: u64 = 1024 * 1024;
const MAX_SYMLINK_TARGET_BYTES: u64 = 4096;

/// Typed archive host function signature matching `host_builtins::HostBuiltinFn`.
pub type ArchiveHostFn = fn(Vec<Value>, Option<&[String]>) -> Result<Value>;

#[derive(Debug)]
enum ArchiveError {
    Io(String),
    InvalidArchive(String),
    NotFound(String),
    UnsafePath(String),
    UnsafeLink { path: String, target: String },
    TooLarge(i64),
    TooManyEntries(i64),
    Unsupported(String),
    Closed,
}

impl ArchiveError {
    fn parts(self) -> (i64, i64, String, String) {
        match self {
            Self::Io(message) => (1, 0, message, String::new()),
            Self::InvalidArchive(message) => (2, 0, message, String::new()),
            Self::NotFound(name) => (3, 0, name, String::new()),
            Self::UnsafePath(path) => (4, 0, path, String::new()),
            Self::UnsafeLink { path, target } => (5, 0, path, target),
            Self::TooLarge(limit) => (6, limit, String::new(), String::new()),
            Self::TooManyEntries(limit) => (7, limit, String::new(), String::new()),
            Self::Unsupported(message) => (8, 0, message, String::new()),
            Self::Closed => (9, 0, String::new(), String::new()),
        }
    }
}

impl From<io::Error> for ArchiveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

fn map_zip_error(error: ZipError, missing_name: Option<&str>) -> ArchiveError {
    match error {
        ZipError::Io(io_err) => ArchiveError::Io(io_err.to_string()),
        ZipError::InvalidArchive(msg) => ArchiveError::InvalidArchive(msg.to_string()),
        ZipError::UnsupportedArchive(msg) => ArchiveError::Unsupported(msg.to_string()),
        ZipError::FileNotFound => {
            ArchiveError::NotFound(missing_name.unwrap_or_default().to_string())
        }
        ZipError::InvalidPassword => {
            ArchiveError::Unsupported("encrypted zip entries are not supported".to_string())
        }
        other => ArchiveError::InvalidArchive(other.to_string()),
    }
}

fn zip_err_unnamed(error: ZipError) -> ArchiveError {
    map_zip_error(error, None)
}

fn invalid_archive_err(error: impl std::fmt::Display) -> ArchiveError {
    ArchiveError::InvalidArchive(error.to_string())
}

fn lock_mutex<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// Value helpers
// ---------------------------------------------------------------------------

fn domain_error(name: &str, message: impl AsRef<str>) -> Diagnostic {
    Diagnostic::coded(
        "AU4001",
        format!("`{}` {}", name.replace("::", "."), message.as_ref()),
    )
}

fn expect_arity(name: &str, args: &[Value], expected: usize) -> Result<()> {
    if args.len() == expected {
        Ok(())
    } else {
        Err(domain_error(
            name,
            format!("expects {expected} arguments, found {}", args.len()),
        ))
    }
}

fn str_arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a str> {
    match &args[index] {
        Value::String(text) => Ok(text.as_str()),
        _ => Err(domain_error(
            name,
            format!("expects argument {} to be `str`", index + 1),
        )),
    }
}

fn int_arg(args: &[Value], index: usize, name: &str) -> Result<i64> {
    match &args[index] {
        Value::Int(number) => number.as_i128().and_then(|value| i64::try_from(value).ok()),
        _ => None,
    }
    .ok_or_else(|| {
        domain_error(
            name,
            format!("expects argument {} to be `int64`", index + 1),
        )
    })
}

fn bool_arg(args: &[Value], index: usize, name: &str) -> Result<bool> {
    match &args[index] {
        Value::Bool(flag) => Ok(*flag),
        _ => Err(domain_error(
            name,
            format!("expects argument {} to be `bool`", index + 1),
        )),
    }
}

fn bytes_arg(args: &[Value], index: usize, name: &str) -> Result<Vec<u8>> {
    match &args[index] {
        Value::Vec(list) => {
            if let Some(bytes) = list.elements.as_uint8() {
                return Ok(bytes.to_vec());
            }
            let mut out = Vec::with_capacity(list.elements.len());
            for item in list.elements.iter() {
                match &*item {
                    Value::Int(number) => {
                        let byte = number
                            .as_i128()
                            .and_then(|value| u8::try_from(value).ok())
                            .ok_or_else(|| {
                                domain_error(
                                    name,
                                    format!("expects argument {} to be `list[uint8]`", index + 1),
                                )
                            })?;
                        out.push(byte);
                    }
                    _ => {
                        return Err(domain_error(
                            name,
                            format!("expects argument {} to be `list[uint8]`", index + 1),
                        ));
                    }
                }
            }
            Ok(out)
        }
        _ => Err(domain_error(
            name,
            format!("expects argument {} to be `list[uint8]`", index + 1),
        )),
    }
}

fn non_negative_limit(value: i64, name: &str, what: &str) -> Result<u64> {
    if value < 0 {
        return Err(domain_error(
            name,
            format!("requires non-negative {what}, found `{value}`"),
        ));
    }
    Ok(value as u64)
}

fn chunk_size_arg(value: i64, name: &str) -> Result<usize> {
    if !(1..=MAX_CHUNK_REQUEST).contains(&value) {
        return Err(domain_error(
            name,
            format!("requires `max_bytes` between 1 and {MAX_CHUNK_REQUEST}, found `{value}`"),
        ));
    }
    Ok(value as usize)
}

fn int_val(v: i64) -> Value {
    Value::Int(IntegerValue::from_i64(v))
}

fn bytes_val(bytes: Vec<u8>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::from_uint8(bytes),
        str_view: Default::default(),
    })
}

fn str_list_val(items: Vec<String>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements: ListElements::from(items.into_iter().map(Value::string).collect::<Vec<_>>()),
        str_view: Default::default(),
    })
}

fn int_list_val(items: Vec<i64>) -> Value {
    let elements = if items.is_empty() {
        ListElements::new()
    } else {
        ListElements::Int64(items.into())
    };
    Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements,
        str_view: Default::default(),
    })
}

fn tuple(types: Vec<Type>, elements: Vec<Value>) -> Value {
    Value::Tuple(TupleValue {
        element_types: types,
        elements,
    })
}

fn bytes_ty() -> Type {
    Type::Named("list".to_string(), vec![Type::named("uint8")])
}

fn str_list_ty() -> Type {
    Type::Named("list".to_string(), vec![Type::named("str")])
}

fn int_list_ty() -> Type {
    Type::Named("list".to_string(), vec![Type::named("int64")])
}

fn status_handle_tuple(result: std::result::Result<i64, ArchiveError>) -> Value {
    let (status, handle_or_limit, msg, detail) = match result {
        Ok(handle) => (0, handle, String::new(), String::new()),
        Err(err) => err.parts(),
    };
    tuple(
        vec![
            Type::named("int64"),
            Type::named("int64"),
            Type::named("str"),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            int_val(handle_or_limit),
            Value::string(msg),
            Value::string(detail),
        ],
    )
}

fn status_unit_tuple(result: std::result::Result<(), ArchiveError>) -> Value {
    status_handle_tuple(result.map(|()| 0))
}

fn status_bytes_tuple(result: std::result::Result<Vec<u8>, ArchiveError>) -> Value {
    let (status, bytes, limit, msg) = match result {
        Ok(bytes) => (0, bytes, 0, String::new()),
        Err(err) => {
            let (status, limit, msg, _) = err.parts();
            (status, Vec::new(), limit, msg)
        }
    };
    tuple(
        vec![
            Type::named("int64"),
            bytes_ty(),
            Type::named("int64"),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            bytes_val(bytes),
            int_val(limit),
            Value::string(msg),
        ],
    )
}

fn status_string_tuple(result: std::result::Result<String, ArchiveError>) -> Value {
    let (status, text, limit, msg) = match result {
        Ok(text) => (0, text, 0, String::new()),
        Err(err) => {
            let (status, limit, msg, _) = err.parts();
            (status, String::new(), limit, msg)
        }
    };
    tuple(
        vec![
            Type::named("int64"),
            Type::named("str"),
            Type::named("int64"),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            Value::string(text),
            int_val(limit),
            Value::string(msg),
        ],
    )
}

fn status_chunk_tuple(result: std::result::Result<Option<Vec<u8>>, ArchiveError>) -> Value {
    let (status, has_chunk, bytes, limit, msg) = match result {
        Ok(Some(bytes)) => (0, true, bytes, 0, String::new()),
        Ok(None) => (0, false, Vec::new(), 0, String::new()),
        Err(err) => {
            let (status, limit, msg, _) = err.parts();
            (status, false, Vec::new(), limit, msg)
        }
    };
    tuple(
        vec![
            Type::named("int64"),
            Type::named("bool"),
            bytes_ty(),
            Type::named("int64"),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            Value::Bool(has_chunk),
            bytes_val(bytes),
            int_val(limit),
            Value::string(msg),
        ],
    )
}

fn status_extract_tuple(result: std::result::Result<ExtractCounts, ArchiveError>) -> Value {
    let (status, counts, limit, msg, detail) = match result {
        Ok(report) => (
            0,
            vec![
                report.entries,
                report.files,
                report.dirs,
                report.symlinks,
                report.bytes_written,
            ],
            0,
            String::new(),
            String::new(),
        ),
        Err(err) => {
            let (status, limit, msg, detail) = err.parts();
            (status, Vec::new(), limit, msg, detail)
        }
    };
    tuple(
        vec![
            Type::named("int64"),
            int_list_ty(),
            Type::named("int64"),
            Type::named("str"),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            int_list_val(counts),
            int_val(limit),
            Value::string(msg),
            Value::string(detail),
        ],
    )
}

// ---------------------------------------------------------------------------
// Extraction security and bounded streaming helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct ExtractLimits {
    max_total_bytes: u64,
    max_entries: u64,
    max_entry_bytes: u64,
    allow_symlinks: bool,
}

#[derive(Default, Debug)]
struct ExtractCounts {
    entries: i64,
    files: i64,
    dirs: i64,
    symlinks: i64,
    bytes_written: i64,
}

fn has_windows_drive_prefix(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn validate_write_name(name: &str) -> std::result::Result<(), ArchiveError> {
    if name.is_empty() || name.contains('\0') {
        return Err(ArchiveError::UnsafePath(name.to_string()));
    }
    Ok(())
}

/// Validates and normalizes an archive entry path for extraction.
/// Returns `Ok(None)` only for a `.` / `./` root directory entry.
fn validate_extract_path(
    raw: &str,
    is_dir: bool,
) -> std::result::Result<Option<Vec<String>>, ArchiveError> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || has_windows_drive_prefix(raw)
    {
        return Err(ArchiveError::UnsafePath(raw.to_string()));
    }

    let mut components = Vec::new();
    let mut saw_dot = false;
    for part in raw.split(['/', '\\']) {
        if part.is_empty() {
            continue;
        }
        if part == "." {
            saw_dot = true;
            continue;
        }
        if part == ".." {
            return Err(ArchiveError::UnsafePath(raw.to_string()));
        }
        let mut parsed = Path::new(part).components();
        match (parsed.next(), parsed.next()) {
            (Some(Component::Normal(_)), None) => components.push(part.to_string()),
            _ => return Err(ArchiveError::UnsafePath(raw.to_string())),
        }
    }

    if components.is_empty() {
        if is_dir && saw_dot {
            return Ok(None);
        }
        return Err(ArchiveError::UnsafePath(raw.to_string()));
    }
    Ok(Some(components))
}

fn validate_symlink_target(
    entry_path: &str,
    parent_depth: usize,
    target: &str,
) -> std::result::Result<(), ArchiveError> {
    if target.is_empty()
        || target.contains('\0')
        || target.starts_with('/')
        || target.starts_with('\\')
        || has_windows_drive_prefix(target)
    {
        return Err(ArchiveError::UnsafeLink {
            path: entry_path.to_string(),
            target: target.to_string(),
        });
    }

    let mut depth = parent_depth;
    for part in target.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if depth == 0 {
                return Err(ArchiveError::UnsafeLink {
                    path: entry_path.to_string(),
                    target: target.to_string(),
                });
            }
            depth -= 1;
        } else {
            depth += 1;
        }
    }
    Ok(())
}

fn prepare_target_root(target_dir: &str) -> std::result::Result<PathBuf, ArchiveError> {
    if target_dir.is_empty() || target_dir.contains('\0') {
        return Err(ArchiveError::UnsafePath(target_dir.to_string()));
    }
    let root = PathBuf::from(target_dir);
    fs::create_dir_all(&root)?;
    let meta = fs::metadata(&root)?;
    if !meta.is_dir() {
        return Err(ArchiveError::Io(format!(
            "target path `{target_dir}` is not a directory"
        )));
    }
    Ok(root)
}

/// Ensures every ancestor component inside `root` exists as a real directory
/// (never traversing a symlink) and returns the full leaf path.
fn ensure_safe_parent_dirs(
    root: &Path,
    components: &[String],
    raw_entry: &str,
) -> std::result::Result<PathBuf, ArchiveError> {
    let mut current = root.to_path_buf();
    for component in &components[..components.len() - 1] {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ArchiveError::UnsafePath(raw_entry.to_string()));
                }
                if !meta.is_dir() {
                    return Err(ArchiveError::Io(format!(
                        "parent component `{}` is not a directory",
                        current.display()
                    )));
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
            }
            Err(err) => return Err(ArchiveError::Io(err.to_string())),
        }
    }
    current.push(&components[components.len() - 1]);
    Ok(current)
}

fn ensure_safe_directory(
    root: &Path,
    components: &[String],
    raw_entry: &str,
) -> std::result::Result<(), ArchiveError> {
    let dest = ensure_safe_parent_dirs(root, components, raw_entry)?;
    match fs::symlink_metadata(&dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ArchiveError::UnsafePath(raw_entry.to_string()));
            }
            if !meta.is_dir() {
                return Err(ArchiveError::Io(format!(
                    "directory destination `{}` already exists as a file",
                    dest.display()
                )));
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(&dest)?;
            Ok(())
        }
        Err(err) => Err(ArchiveError::Io(err.to_string())),
    }
}

fn ensure_leaf_not_symlink(dest: &Path, raw_entry: &str) -> std::result::Result<(), ArchiveError> {
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ArchiveError::UnsafePath(raw_entry.to_string()));
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(ArchiveError::Io(err.to_string())),
    }
}

fn open_output_file_nofollow(
    dest: &Path,
    raw_entry: &str,
) -> std::result::Result<File, ArchiveError> {
    ensure_leaf_not_symlink(dest, raw_entry)?;
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(dest).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(libc::ELOOP) {
            return ArchiveError::UnsafePath(raw_entry.to_string());
        }
        ArchiveError::Io(err.to_string())
    })
}

fn create_symlink_on_disk(link_path: &Path, target: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link_path)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link_path)
    }
}

fn stream_reader_to_file_bounded<R: Read>(
    mut source: R,
    dest: &Path,
    raw_entry: &str,
    limits: ExtractLimits,
    total_written: &mut u64,
) -> std::result::Result<u64, ArchiveError> {
    let mut file = open_output_file_nofollow(dest, raw_entry)?;
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    let mut entry_written: u64 = 0;

    loop {
        let read = match source.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) => {
                drop(file);
                let _ = fs::remove_file(dest);
                return Err(ArchiveError::InvalidArchive(err.to_string()));
            }
        };
        let n = read as u64;
        entry_written = entry_written.saturating_add(n);
        if entry_written > limits.max_entry_bytes {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err(ArchiveError::TooLarge(limits.max_entry_bytes as i64));
        }
        *total_written = total_written.saturating_add(n);
        if *total_written > limits.max_total_bytes {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err(ArchiveError::TooLarge(limits.max_total_bytes as i64));
        }
        if let Err(err) = file.write_all(&buf[..read]) {
            drop(file);
            let _ = fs::remove_file(dest);
            return Err(ArchiveError::Io(err.to_string()));
        }
    }
    file.flush()?;
    Ok(entry_written)
}

fn read_all_bounded<R: Read>(
    mut source: R,
    max_bytes: u64,
) -> std::result::Result<Vec<u8>, ArchiveError> {
    let mut out = Vec::new();
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    let mut total: u64 = 0;
    loop {
        let read = source.read(&mut buf).map_err(invalid_archive_err)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > max_bytes {
            return Err(ArchiveError::TooLarge(max_bytes as i64));
        }
        out.extend_from_slice(&buf[..read]);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// ZIP streaming reader, entry reader, and writer
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum ZipBacking {
    File { file: Arc<Mutex<File>>, len: u64 },
    Bytes(Arc<Vec<u8>>),
}

struct ZipBackingReader {
    backing: ZipBacking,
    pos: u64,
}

impl ZipBacking {
    fn reader_at(&self, pos: u64) -> ZipBackingReader {
        ZipBackingReader {
            backing: self.clone(),
            pos,
        }
    }

    fn len(&self) -> u64 {
        match self {
            Self::File { len, .. } => *len,
            Self::Bytes(bytes) => bytes.len() as u64,
        }
    }
}

impl Read for ZipBackingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &self.backing {
            ZipBacking::File { file, len } => {
                if self.pos >= *len {
                    return Ok(0);
                }
                let mut guard = lock_mutex(file);
                guard.seek(SeekFrom::Start(self.pos))?;
                let remaining = (*len - self.pos).min(buf.len() as u64) as usize;
                let n = guard.read(&mut buf[..remaining])?;
                self.pos += n as u64;
                Ok(n)
            }
            ZipBacking::Bytes(bytes) => {
                if self.pos >= bytes.len() as u64 {
                    return Ok(0);
                }
                let start = self.pos as usize;
                let available = &bytes[start..];
                let n = available.len().min(buf.len());
                buf[..n].copy_from_slice(&available[..n]);
                self.pos += n as u64;
                Ok(n)
            }
        }
    }
}

impl Seek for ZipBackingReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let len = self.backing.len() as i128;
        let next = match pos {
            SeekFrom::Start(offset) => offset as i128,
            SeekFrom::End(offset) => len + i128::from(offset),
            SeekFrom::Current(offset) => self.pos as i128 + i128::from(offset),
        };
        if next < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before start of archive",
            ));
        }
        self.pos = next as u64;
        Ok(self.pos)
    }
}

#[allow(deprecated)]
fn zip_method_code(method: CompressionMethod) -> i64 {
    match method {
        CompressionMethod::Stored => 0,
        CompressionMethod::Deflated => 8,
        CompressionMethod::Unsupported(code) => i64::from(code),
        _ => -1,
    }
}

fn zip_method_from_code(code: i64) -> std::result::Result<CompressionMethod, ArchiveError> {
    match code {
        0 => Ok(CompressionMethod::Stored),
        8 => Ok(CompressionMethod::Deflated),
        other => Err(ArchiveError::Unsupported(format!(
            "unsupported zip compression method `{other}`"
        ))),
    }
}

struct ZipReaderState {
    backing: ZipBacking,
    archive: ZipArchive<ZipBackingReader>,
}

enum ZipEntryDecoder {
    Stored(io::Take<ZipBackingReader>),
    Deflate(DeflateDecoder<io::Take<ZipBackingReader>>),
}

impl Read for ZipEntryDecoder {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Stored(reader) => reader.read(buf),
            Self::Deflate(decoder) => decoder.read(buf),
        }
    }
}

struct ZipEntryStream {
    decoder: ZipEntryDecoder,
    crc: Crc,
    expected_crc: u32,
    expected_size: u64,
    bytes_read: u64,
    finished: bool,
}

impl ZipEntryStream {
    fn read_chunk(
        &mut self,
        max_bytes: usize,
    ) -> std::result::Result<Option<Vec<u8>>, ArchiveError> {
        if self.finished {
            return Ok(None);
        }
        let mut buf = vec![0u8; max_bytes];
        let n = self.decoder.read(&mut buf).map_err(invalid_archive_err)?;
        if n == 0 {
            self.finished = true;
            if self.bytes_read != self.expected_size || self.crc.sum() != self.expected_crc {
                return Err(ArchiveError::InvalidArchive(
                    "zip entry CRC-32 or uncompressed size mismatch".to_string(),
                ));
            }
            return Ok(None);
        }
        buf.truncate(n);
        self.crc.update(&buf);
        self.bytes_read = self.bytes_read.saturating_add(n as u64);
        Ok(Some(buf))
    }

    fn read_all(&mut self, max_bytes: u64) -> std::result::Result<Vec<u8>, ArchiveError> {
        let mut out = Vec::new();
        let mut total: u64 = 0;
        while let Some(chunk) = self.read_chunk(STREAM_CHUNK_BYTES)? {
            total = total.saturating_add(chunk.len() as u64);
            if total > max_bytes {
                return Err(ArchiveError::TooLarge(max_bytes as i64));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

impl ZipReaderState {
    fn open_entry_stream(
        &mut self,
        name: &str,
    ) -> std::result::Result<ZipEntryStream, ArchiveError> {
        let file = self
            .archive
            .by_name(name)
            .map_err(|err| map_zip_error(err, Some(name)))?;
        if file.encrypted() {
            return Err(ArchiveError::Unsupported(
                "encrypted zip entries are not supported".to_string(),
            ));
        }
        let method = file.compression();
        let Some(data_start) = file.data_start() else {
            return Err(ArchiveError::InvalidArchive(format!(
                "missing payload offset for `{name}`"
            )));
        };
        let compressed_size = file.compressed_size();
        let expected_size = file.size();
        let expected_crc = file.crc32();
        drop(file);

        let limited = self.backing.reader_at(data_start).take(compressed_size);
        let decoder = match method {
            CompressionMethod::Stored => ZipEntryDecoder::Stored(limited),
            CompressionMethod::Deflated => ZipEntryDecoder::Deflate(DeflateDecoder::new(limited)),
            other => {
                return Err(ArchiveError::Unsupported(format!(
                    "unsupported zip compression method `{}`",
                    zip_method_code(other)
                )));
            }
        };
        Ok(ZipEntryStream {
            decoder,
            crc: Crc::new(),
            expected_crc,
            expected_size,
            bytes_read: 0,
            finished: false,
        })
    }

    fn entries_wire(&self) -> std::result::Result<(Vec<String>, Vec<i64>), ArchiveError> {
        let count = self.archive.len();
        let mut names = Vec::with_capacity(count);
        let mut meta = Vec::with_capacity(count * 4);
        for index in 0..count {
            let entry = self.archive.by_index_data(index).map_err(zip_err_unnamed)?;
            let name = entry.name().map_err(zip_err_unnamed)?.into_owned();
            let is_dir = entry.is_dir();
            let is_symlink = entry.is_symlink();
            let flags = i64::from(is_dir) | (i64::from(is_symlink) << 1);
            names.push(name);
            meta.push(entry.size() as i64);
            meta.push(entry.compressed_size() as i64);
            meta.push(flags);
            meta.push(zip_method_code(entry.compression()));
        }
        Ok((names, meta))
    }

    fn extract_all(
        &mut self,
        target_dir: &str,
        limits: ExtractLimits,
    ) -> std::result::Result<ExtractCounts, ArchiveError> {
        let root = prepare_target_root(target_dir)?;
        let mut report = ExtractCounts::default();
        let mut total_written: u64 = 0;
        let entry_count = self.archive.len();

        for index in 0..entry_count {
            if report.entries as u64 >= limits.max_entries {
                return Err(ArchiveError::TooManyEntries(limits.max_entries as i64));
            }
            let mut file = self.archive.by_index(index).map_err(zip_err_unnamed)?;
            if file.encrypted() {
                return Err(ArchiveError::Unsupported(
                    "encrypted zip entries are not supported".to_string(),
                ));
            }
            let raw_name = file.name().map_err(zip_err_unnamed)?.into_owned();
            let is_dir = file.is_dir();
            let is_symlink = file.is_symlink();

            let Some(components) = validate_extract_path(&raw_name, is_dir)? else {
                continue;
            };

            report.entries += 1;

            if is_symlink {
                let target_bytes = read_all_bounded(&mut file, MAX_SYMLINK_TARGET_BYTES)?;
                let target = String::from_utf8(target_bytes).map_err(invalid_archive_err)?;
                if !limits.allow_symlinks {
                    return Err(ArchiveError::UnsafeLink {
                        path: raw_name,
                        target,
                    });
                }
                validate_symlink_target(&raw_name, components.len() - 1, &target)?;
                let dest = ensure_safe_parent_dirs(&root, &components, &raw_name)?;
                ensure_leaf_not_symlink(&dest, &raw_name)?;
                if dest.exists() {
                    fs::remove_file(&dest)?;
                }
                create_symlink_on_disk(&dest, &target)?;
                report.symlinks += 1;
                continue;
            }

            if is_dir {
                ensure_safe_directory(&root, &components, &raw_name)?;
                report.dirs += 1;
                continue;
            }

            let dest = ensure_safe_parent_dirs(&root, &components, &raw_name)?;
            let written = stream_reader_to_file_bounded(
                &mut file,
                &dest,
                &raw_name,
                limits,
                &mut total_written,
            )?;
            report.files += 1;
            report.bytes_written += written as i64;
        }
        Ok(report)
    }
}

struct ZipWriterState {
    writer: Option<ZipWriter<BufWriter<File>>>,
}

impl ZipWriterState {
    fn active(&mut self) -> std::result::Result<&mut ZipWriter<BufWriter<File>>, ArchiveError> {
        self.writer.as_mut().ok_or(ArchiveError::Closed)
    }

    fn add_bytes(
        &mut self,
        name: &str,
        data: &[u8],
        method_code: i64,
    ) -> std::result::Result<(), ArchiveError> {
        validate_write_name(name)?;
        let method = zip_method_from_code(method_code)?;
        let writer = self.active()?;
        let options = SimpleFileOptions::default().compression_method(method);
        writer.start_file(name, options).map_err(zip_err_unnamed)?;
        writer.write_all(data)?;
        Ok(())
    }

    fn add_file(
        &mut self,
        archive_name: &str,
        source_path: &str,
        method_code: i64,
    ) -> std::result::Result<(), ArchiveError> {
        validate_write_name(archive_name)?;
        let method = zip_method_from_code(method_code)?;
        let mut source = File::open(source_path)?;
        let writer = self.active()?;
        let options = SimpleFileOptions::default().compression_method(method);
        writer
            .start_file(archive_name, options)
            .map_err(zip_err_unnamed)?;
        let mut buf = [0u8; STREAM_CHUNK_BYTES];
        loop {
            let n = source.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
        }
        Ok(())
    }

    fn add_dir(&mut self, name: &str) -> std::result::Result<(), ArchiveError> {
        validate_write_name(name)?;
        let dir_name = if name.ends_with('/') {
            name.to_string()
        } else {
            format!("{name}/")
        };
        let writer = self.active()?;
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer
            .add_directory(dir_name, options)
            .map_err(zip_err_unnamed)?;
        Ok(())
    }

    fn finish(&mut self) -> std::result::Result<(), ArchiveError> {
        let writer = self.writer.take().ok_or(ArchiveError::Closed)?;
        let mut buf_writer = writer.finish().map_err(zip_err_unnamed)?;
        buf_writer.flush()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// TAR streaming reader, entry stream, and writer
// ---------------------------------------------------------------------------

#[derive(Default, Clone)]
struct PaxOverrides {
    path: Option<String>,
    linkpath: Option<String>,
    size: Option<u64>,
}

struct TarEntryMeta {
    path: String,
    size: u64,
    entry_type: EntryType,
    link_target: String,
}

impl TarEntryMeta {
    fn is_dir(&self) -> bool {
        self.entry_type.is_dir()
    }

    fn is_symlink(&self) -> bool {
        self.entry_type.is_symlink()
    }

    fn is_hardlink(&self) -> bool {
        self.entry_type.is_hard_link()
    }

    fn is_file(&self) -> bool {
        self.entry_type.is_file()
    }

    fn flags(&self) -> i64 {
        i64::from(self.is_dir()) | (i64::from(self.is_symlink()) << 1)
    }
}

struct TarStreamState {
    validate_trailer: bool,
    reader: Box<dyn Read + Send>,
    current_entry_id: Option<i64>,
    remaining_payload: u64,
    remaining_padding: u64,
    global_pax: PaxOverrides,
    eof: bool,
}

fn verify_tar_header_checksum(
    block: &[u8; 512],
    header: &TarHeader,
) -> std::result::Result<(), ArchiveError> {
    let expected = header.cksum().map_err(invalid_archive_err)?;
    let mut unsigned_sum: u32 = 0;
    let mut signed_sum: i32 = 0;
    for (idx, &byte) in block.iter().enumerate() {
        let effective = if (148..156).contains(&idx) {
            b' '
        } else {
            byte
        };
        unsigned_sum += u32::from(effective);
        signed_sum += i32::from(effective as i8);
    }
    if expected == unsigned_sum || (signed_sum >= 0 && expected == signed_sum as u32) {
        Ok(())
    } else {
        Err(ArchiveError::InvalidArchive(
            "tar header checksum mismatch".to_string(),
        ))
    }
}

fn read_exact_or_eof(
    reader: &mut dyn Read,
    buf: &mut [u8],
) -> std::result::Result<bool, ArchiveError> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader
            .read(&mut buf[filled..])
            .map_err(invalid_archive_err)?;
        if n == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err(ArchiveError::InvalidArchive(
                "truncated tar archive header".to_string(),
            ));
        }
        filled += n;
    }
    Ok(true)
}

fn skip_exact(reader: &mut dyn Read, mut remaining: u64) -> std::result::Result<(), ArchiveError> {
    let mut discard = [0u8; STREAM_CHUNK_BYTES];
    while remaining > 0 {
        let to_read = remaining.min(discard.len() as u64) as usize;
        let n = reader
            .read(&mut discard[..to_read])
            .map_err(invalid_archive_err)?;
        if n == 0 {
            return Err(ArchiveError::InvalidArchive(
                "unexpected end of tar archive".to_string(),
            ));
        }
        remaining -= n as u64;
    }
    Ok(())
}

fn read_tar_metadata_block(
    reader: &mut dyn Read,
    size: u64,
) -> std::result::Result<Vec<u8>, ArchiveError> {
    if size > MAX_TAR_METADATA_BYTES {
        return Err(ArchiveError::TooLarge(MAX_TAR_METADATA_BYTES as i64));
    }
    let mut data = vec![0u8; size as usize];
    let mut filled = 0;
    while filled < data.len() {
        let n = reader
            .read(&mut data[filled..])
            .map_err(invalid_archive_err)?;
        if n == 0 {
            return Err(ArchiveError::InvalidArchive(
                "truncated tar extended metadata".to_string(),
            ));
        }
        filled += n;
    }
    let padding = (512 - (size % 512)) % 512;
    skip_exact(reader, padding)?;
    Ok(data)
}

fn parse_pax_records(
    data: &[u8],
    target: &mut PaxOverrides,
) -> std::result::Result<(), ArchiveError> {
    let mut pos = 0;
    while pos < data.len() {
        let Some(space_rel) = data[pos..].iter().position(|&b| b == b' ') else {
            return Err(ArchiveError::InvalidArchive(
                "malformed PAX extended header".to_string(),
            ));
        };
        let len_str =
            std::str::from_utf8(&data[pos..pos + space_rel]).map_err(invalid_archive_err)?;
        let record_len: usize = len_str.parse().map_err(invalid_archive_err)?;
        if record_len == 0 || pos + record_len > data.len() || space_rel + 1 >= record_len {
            return Err(ArchiveError::InvalidArchive(
                "out-of-range PAX record length".to_string(),
            ));
        }
        let body = &data[pos + space_rel + 1..pos + record_len];
        let body = body.strip_suffix(b"\n").unwrap_or(body);
        if let Some(eq) = body.iter().position(|&b| b == b'=') {
            let key = &body[..eq];
            let val = &body[eq + 1..];
            match key {
                b"path" => {
                    target.path = Some(String::from_utf8_lossy(val).into_owned());
                }
                b"linkpath" => {
                    target.linkpath = Some(String::from_utf8_lossy(val).into_owned());
                }
                b"size" => {
                    if let Ok(text) = std::str::from_utf8(val) {
                        if let Ok(parsed) = text.parse::<u64>() {
                            target.size = Some(parsed);
                        }
                    }
                }
                _ => {}
            }
        }
        pos += record_len;
    }
    Ok(())
}

impl TarStreamState {
    fn skip_current_entry(&mut self) -> std::result::Result<(), ArchiveError> {
        let to_skip = self
            .remaining_payload
            .saturating_add(self.remaining_padding);
        self.remaining_payload = 0;
        self.remaining_padding = 0;
        self.current_entry_id = None;
        if to_skip > 0 {
            skip_exact(&mut *self.reader, to_skip)?;
        }
        Ok(())
    }

    fn next_entry_meta(&mut self) -> std::result::Result<Option<TarEntryMeta>, ArchiveError> {
        self.skip_current_entry()?;
        if self.eof {
            return Ok(None);
        }

        let mut gnu_long_name: Option<String> = None;
        let mut gnu_long_link: Option<String> = None;
        let mut next_pax = PaxOverrides::default();
        let mut block = [0u8; 512];

        loop {
            let got_block = read_exact_or_eof(&mut *self.reader, &mut block)?;
            if !got_block || block.iter().all(|&b| b == 0) {
                // A tar end block can precede the compressed frame trailer.
                // Validate the checksum and count all remaining padding.
                if self.validate_trailer {
                    io::copy(&mut self.reader, &mut io::sink()).map_err(invalid_archive_err)?;
                }
                self.eof = true;
                return Ok(None);
            }
            let header = TarHeader::from_byte_slice(&block);
            verify_tar_header_checksum(&block, header)?;
            let entry_type = header.entry_type();
            let header_size = header.entry_size().map_err(invalid_archive_err)?;

            match entry_type {
                EntryType::GNULongName => {
                    let bytes = read_tar_metadata_block(&mut *self.reader, header_size)?;
                    let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
                    gnu_long_name = Some(String::from_utf8_lossy(trimmed).into_owned());
                    continue;
                }
                EntryType::GNULongLink => {
                    let bytes = read_tar_metadata_block(&mut *self.reader, header_size)?;
                    let trimmed = bytes.strip_suffix(&[0]).unwrap_or(&bytes);
                    gnu_long_link = Some(String::from_utf8_lossy(trimmed).into_owned());
                    continue;
                }
                EntryType::XHeader => {
                    let bytes = read_tar_metadata_block(&mut *self.reader, header_size)?;
                    parse_pax_records(&bytes, &mut next_pax)?;
                    continue;
                }
                EntryType::XGlobalHeader => {
                    let bytes = read_tar_metadata_block(&mut *self.reader, header_size)?;
                    let mut global = self.global_pax.clone();
                    parse_pax_records(&bytes, &mut global)?;
                    self.global_pax = global;
                    continue;
                }
                _ => {}
            }

            let path = next_pax
                .path
                .take()
                .or_else(|| gnu_long_name.take())
                .or_else(|| self.global_pax.path.clone())
                .unwrap_or_else(|| String::from_utf8_lossy(&header.path_bytes()).into_owned());

            let link_target = next_pax
                .linkpath
                .take()
                .or_else(|| gnu_long_link.take())
                .or_else(|| self.global_pax.linkpath.clone())
                .or_else(|| {
                    header
                        .link_name_bytes()
                        .map(|raw| String::from_utf8_lossy(&raw).into_owned())
                })
                .unwrap_or_default();

            let size = next_pax
                .size
                .take()
                .or(self.global_pax.size)
                .unwrap_or(header_size);

            self.remaining_payload = size;
            self.remaining_padding = (512 - (size % 512)) % 512;

            return Ok(Some(TarEntryMeta {
                path,
                size,
                entry_type,
                link_target,
            }));
        }
    }

    fn read_entry_chunk(
        &mut self,
        entry_id: i64,
        max_bytes: usize,
    ) -> std::result::Result<Option<Vec<u8>>, ArchiveError> {
        if self.current_entry_id != Some(entry_id) {
            return Err(ArchiveError::Closed);
        }
        if self.remaining_payload == 0 {
            return Ok(None);
        }
        let want = (max_bytes as u64).min(self.remaining_payload) as usize;
        let mut buf = vec![0u8; want];
        let n = self.reader.read(&mut buf).map_err(invalid_archive_err)?;
        if n == 0 {
            return Err(ArchiveError::InvalidArchive(
                "unexpected end of tar entry payload".to_string(),
            ));
        }
        self.remaining_payload -= n as u64;
        buf.truncate(n);
        Ok(Some(buf))
    }

    fn read_entry_all(
        &mut self,
        entry_id: i64,
        max_bytes: u64,
    ) -> std::result::Result<Vec<u8>, ArchiveError> {
        if self.current_entry_id != Some(entry_id) {
            return Err(ArchiveError::Closed);
        }
        let mut out = Vec::new();
        let mut total: u64 = 0;
        while let Some(chunk) = self.read_entry_chunk(entry_id, STREAM_CHUNK_BYTES)? {
            total = total.saturating_add(chunk.len() as u64);
            if total > max_bytes {
                return Err(ArchiveError::TooLarge(max_bytes as i64));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    fn extract_all(
        &mut self,
        target_dir: &str,
        limits: ExtractLimits,
    ) -> std::result::Result<ExtractCounts, ArchiveError> {
        let root = prepare_target_root(target_dir)?;
        let mut report = ExtractCounts::default();
        let mut total_written: u64 = 0;

        while let Some(meta) = self.next_entry_meta()? {
            if report.entries as u64 >= limits.max_entries {
                return Err(ArchiveError::TooManyEntries(limits.max_entries as i64));
            }

            let Some(components) = validate_extract_path(&meta.path, meta.is_dir())? else {
                continue;
            };

            report.entries += 1;

            if meta.is_symlink() {
                if !limits.allow_symlinks {
                    return Err(ArchiveError::UnsafeLink {
                        path: meta.path,
                        target: meta.link_target,
                    });
                }
                validate_symlink_target(&meta.path, components.len() - 1, &meta.link_target)?;
                let dest = ensure_safe_parent_dirs(&root, &components, &meta.path)?;
                ensure_leaf_not_symlink(&dest, &meta.path)?;
                if dest.exists() {
                    fs::remove_file(&dest)?;
                }
                create_symlink_on_disk(&dest, &meta.link_target)?;
                report.symlinks += 1;
                continue;
            }

            if meta.is_hardlink() {
                if !limits.allow_symlinks {
                    return Err(ArchiveError::UnsafeLink {
                        path: meta.path,
                        target: meta.link_target,
                    });
                }
                let Some(target_components) = validate_extract_path(&meta.link_target, false)
                    .map_err(|_| ArchiveError::UnsafeLink {
                        path: meta.path.clone(),
                        target: meta.link_target.clone(),
                    })?
                else {
                    return Err(ArchiveError::UnsafeLink {
                        path: meta.path,
                        target: meta.link_target,
                    });
                };
                let link_target_path =
                    ensure_safe_parent_dirs(&root, &target_components, &meta.link_target)?;
                ensure_leaf_not_symlink(&link_target_path, &meta.link_target)?;
                let dest = ensure_safe_parent_dirs(&root, &components, &meta.path)?;
                ensure_leaf_not_symlink(&dest, &meta.path)?;
                if dest.exists() {
                    fs::remove_file(&dest)?;
                }
                fs::hard_link(&link_target_path, &dest)?;
                report.files += 1;
                continue;
            }

            if meta.is_dir() {
                ensure_safe_directory(&root, &components, &meta.path)?;
                report.dirs += 1;
                continue;
            }

            if !meta.is_file() {
                return Err(ArchiveError::Unsupported(format!(
                    "unsupported tar entry type for `{}`",
                    meta.path
                )));
            }

            let dest = ensure_safe_parent_dirs(&root, &components, &meta.path)?;
            let expected = self.remaining_payload;
            let mut limited = TarBoundedPayload {
                reader: &mut *self.reader,
                remaining: &mut self.remaining_payload,
            };
            let written = stream_reader_to_file_bounded(
                &mut limited,
                &dest,
                &meta.path,
                limits,
                &mut total_written,
            )?;
            if written != expected {
                let _ = fs::remove_file(&dest);
                return Err(ArchiveError::InvalidArchive(
                    "unexpected end of tar entry payload".to_string(),
                ));
            }
            report.files += 1;
            report.bytes_written += written as i64;
        }
        Ok(report)
    }
}

struct TarBoundedPayload<'a> {
    reader: &'a mut dyn Read,
    remaining: &'a mut u64,
}

impl Read for TarBoundedPayload<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if *self.remaining == 0 {
            return Ok(0);
        }
        let want = (*self.remaining).min(buf.len() as u64) as usize;
        let n = self.reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected end of tar entry payload",
            ));
        }
        *self.remaining -= n as u64;
        Ok(n)
    }
}

// Keep concrete codec code reachable only from the constructor that uses it.
trait TarEncoder: Write + Send {
    fn finish_file(self: Box<Self>) -> io::Result<()>;
}

enum TarWriterSink {
    Compressed(TarBuilder<Box<dyn TarEncoder>>),
    Plain(TarBuilder<BufWriter<File>>),
    Gzip(Box<TarBuilder<GzEncoder<BufWriter<File>>>>),
}

struct TarWriterState {
    sink: Option<TarWriterSink>,
}

impl TarWriterState {
    fn append_header_and_data<R: Read>(
        &mut self,
        header: &mut TarHeader,
        path: &str,
        data: R,
    ) -> std::result::Result<(), ArchiveError> {
        let sink = self.sink.as_mut().ok_or(ArchiveError::Closed)?;
        match sink {
            TarWriterSink::Compressed(builder) => builder.append_data(header, path, data)?,
            TarWriterSink::Plain(builder) => builder.append_data(header, path, data)?,
            TarWriterSink::Gzip(builder) => builder.append_data(header, path, data)?,
        }
        Ok(())
    }

    fn add_bytes(&mut self, name: &str, data: &[u8]) -> std::result::Result<(), ArchiveError> {
        validate_extract_path(name, false)?;
        let mut header = TarHeader::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        self.append_header_and_data(&mut header, name, Cursor::new(data))
    }

    fn add_file(
        &mut self,
        archive_name: &str,
        source_path: &str,
    ) -> std::result::Result<(), ArchiveError> {
        validate_extract_path(archive_name, false)?;
        let mut file = File::open(source_path)?;
        let metadata = file.metadata()?;
        let mut header = TarHeader::new_gnu();
        header.set_entry_type(EntryType::Regular);
        header.set_size(metadata.len());
        header.set_mode(0o644);
        header.set_cksum();
        self.append_header_and_data(&mut header, archive_name, &mut file)
    }

    fn add_dir(&mut self, name: &str) -> std::result::Result<(), ArchiveError> {
        validate_extract_path(name, true)?;
        let dir_name = if name.ends_with('/') {
            name.to_string()
        } else {
            format!("{name}/")
        };
        let mut header = TarHeader::new_gnu();
        header.set_entry_type(EntryType::Directory);
        header.set_size(0);
        header.set_mode(0o755);
        header.set_cksum();
        self.append_header_and_data(&mut header, &dir_name, io::empty())
    }

    fn finish(&mut self) -> std::result::Result<(), ArchiveError> {
        let sink = self.sink.take().ok_or(ArchiveError::Closed)?;
        match sink {
            TarWriterSink::Compressed(builder) => builder.into_inner()?.finish_file()?,
            TarWriterSink::Plain(builder) => {
                let mut writer = builder.into_inner()?;
                writer.flush()?;
            }
            TarWriterSink::Gzip(builder) => {
                let encoder = builder.into_inner()?;
                let mut writer = encoder.finish()?;
                writer.flush()?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Global handle table
// ---------------------------------------------------------------------------

struct TarEntryRef {
    reader: Arc<Mutex<TarStreamState>>,
    entry_id: i64,
}

struct ArchiveTable {
    next_id: i64,
    zip_readers: HashMap<i64, Arc<Mutex<ZipReaderState>>>,
    zip_entries: HashMap<i64, Arc<Mutex<ZipEntryStream>>>,
    zip_writers: HashMap<i64, Arc<Mutex<ZipWriterState>>>,
    tar_readers: HashMap<i64, Arc<Mutex<TarStreamState>>>,
    tar_entries: HashMap<i64, TarEntryRef>,
    tar_writers: HashMap<i64, Arc<Mutex<TarWriterState>>>,
}

impl ArchiveTable {
    fn new() -> Self {
        Self {
            next_id: 1,
            zip_readers: HashMap::new(),
            zip_entries: HashMap::new(),
            zip_writers: HashMap::new(),
            tar_readers: HashMap::new(),
            tar_entries: HashMap::new(),
            tar_writers: HashMap::new(),
        }
    }

    fn alloc_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }
}

fn table() -> &'static Mutex<ArchiveTable> {
    static TABLE: OnceLock<Mutex<ArchiveTable>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(ArchiveTable::new()))
}

fn lock_table() -> std::sync::MutexGuard<'static, ArchiveTable> {
    lock_mutex(table())
}

// ---------------------------------------------------------------------------
// ZIP host builtins
// ---------------------------------------------------------------------------

pub fn host_zip_open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_open";
    expect_arity(name, &args, 1)?;
    let path = str_arg(&args, 0, name)?;
    let outcome = (|| -> std::result::Result<i64, ArchiveError> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let backing = ZipBacking::File {
            file: Arc::new(Mutex::new(file)),
            len,
        };
        let archive = ZipArchive::new(backing.reader_at(0)).map_err(zip_err_unnamed)?;
        let mut tbl = lock_table();
        let id = tbl.alloc_id();
        tbl.zip_readers.insert(
            id,
            Arc::new(Mutex::new(ZipReaderState { backing, archive })),
        );
        Ok(id)
    })();
    Ok(status_handle_tuple(outcome))
}

pub fn host_zip_open_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_open_bytes";
    expect_arity(name, &args, 1)?;
    let bytes = bytes_arg(&args, 0, name)?;
    let outcome = (|| -> std::result::Result<i64, ArchiveError> {
        let backing = ZipBacking::Bytes(Arc::new(bytes));
        let archive = ZipArchive::new(backing.reader_at(0)).map_err(zip_err_unnamed)?;
        let mut tbl = lock_table();
        let id = tbl.alloc_id();
        tbl.zip_readers.insert(
            id,
            Arc::new(Mutex::new(ZipReaderState { backing, archive })),
        );
        Ok(id)
    })();
    Ok(status_handle_tuple(outcome))
}

pub fn host_zip_entries(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_entries";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let reader = lock_table().zip_readers.get(&handle).cloned();
    let outcome = match reader {
        None => Err(ArchiveError::Closed),
        Some(reader) => lock_mutex(&reader).entries_wire(),
    };
    let (status, names, meta, msg) = match outcome {
        Ok((names, meta)) => (0, names, meta, String::new()),
        Err(err) => {
            let (status, _, msg, _) = err.parts();
            (status, Vec::new(), Vec::new(), msg)
        }
    };
    Ok(tuple(
        vec![
            Type::named("int64"),
            str_list_ty(),
            int_list_ty(),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            str_list_val(names),
            int_list_val(meta),
            Value::string(msg),
        ],
    ))
}

pub fn host_zip_read_entry(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_read_entry";
    expect_arity(name, &args, 3)?;
    let handle = int_arg(&args, 0, name)?;
    let entry_name = str_arg(&args, 1, name)?;
    let max_bytes = non_negative_limit(int_arg(&args, 2, name)?, name, "`max_bytes`")?;
    let reader = lock_table().zip_readers.get(&handle).cloned();
    let outcome = (|| -> std::result::Result<Vec<u8>, ArchiveError> {
        let reader = reader.ok_or(ArchiveError::Closed)?;
        let mut guard = lock_mutex(&reader);
        let mut stream = guard.open_entry_stream(entry_name)?;
        stream.read_all(max_bytes)
    })();
    Ok(status_bytes_tuple(outcome))
}

pub fn host_zip_read_entry_string(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_read_entry_string";
    expect_arity(name, &args, 3)?;
    let handle = int_arg(&args, 0, name)?;
    let entry_name = str_arg(&args, 1, name)?;
    let max_bytes = non_negative_limit(int_arg(&args, 2, name)?, name, "`max_bytes`")?;
    let reader = lock_table().zip_readers.get(&handle).cloned();
    let outcome = (|| -> std::result::Result<String, ArchiveError> {
        let reader = reader.ok_or(ArchiveError::Closed)?;
        let mut guard = lock_mutex(&reader);
        let mut stream = guard.open_entry_stream(entry_name)?;
        let bytes = stream.read_all(max_bytes)?;
        String::from_utf8(bytes).map_err(invalid_archive_err)
    })();
    Ok(status_string_tuple(outcome))
}

pub fn host_zip_open_entry(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_open_entry";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let entry_name = str_arg(&args, 1, name)?;
    let reader = lock_table().zip_readers.get(&handle).cloned();
    let outcome = (|| -> std::result::Result<i64, ArchiveError> {
        let reader = reader.ok_or(ArchiveError::Closed)?;
        let stream = {
            let mut guard = lock_mutex(&reader);
            guard.open_entry_stream(entry_name)?
        };
        let mut tbl = lock_table();
        let id = tbl.alloc_id();
        tbl.zip_entries.insert(id, Arc::new(Mutex::new(stream)));
        Ok(id)
    })();
    Ok(status_handle_tuple(outcome))
}

pub fn host_zip_entry_read_chunk(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_entry_read_chunk";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let max_bytes = chunk_size_arg(int_arg(&args, 1, name)?, name)?;
    let entry = lock_table().zip_entries.get(&handle).cloned();
    let outcome = match entry {
        None => Err(ArchiveError::Closed),
        Some(entry) => lock_mutex(&entry).read_chunk(max_bytes),
    };
    Ok(status_chunk_tuple(outcome))
}

pub fn host_zip_entry_read_all(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_entry_read_all";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let max_bytes = non_negative_limit(int_arg(&args, 1, name)?, name, "`max_bytes`")?;
    let entry = lock_table().zip_entries.get(&handle).cloned();
    let outcome = match entry {
        None => Err(ArchiveError::Closed),
        Some(entry) => lock_mutex(&entry).read_all(max_bytes),
    };
    Ok(status_bytes_tuple(outcome))
}

pub fn host_zip_entry_close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_entry_close";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    lock_table().zip_entries.remove(&handle);
    Ok(Value::Unit)
}

pub fn host_zip_extract_all(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_extract_all";
    expect_arity(name, &args, 6)?;
    let handle = int_arg(&args, 0, name)?;
    let target_dir = str_arg(&args, 1, name)?;
    let limits = ExtractLimits {
        max_total_bytes: non_negative_limit(int_arg(&args, 2, name)?, name, "`max_total_bytes`")?,
        max_entries: non_negative_limit(int_arg(&args, 3, name)?, name, "`max_entries`")?,
        max_entry_bytes: non_negative_limit(int_arg(&args, 4, name)?, name, "`max_entry_bytes`")?,
        allow_symlinks: bool_arg(&args, 5, name)?,
    };
    let reader = lock_table().zip_readers.get(&handle).cloned();
    let outcome = match reader {
        None => Err(ArchiveError::Closed),
        Some(reader) => lock_mutex(&reader).extract_all(target_dir, limits),
    };
    Ok(status_extract_tuple(outcome))
}

pub fn host_zip_close_reader(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_close_reader";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    lock_table().zip_readers.remove(&handle);
    Ok(Value::Unit)
}

pub fn host_zip_create(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_create";
    expect_arity(name, &args, 1)?;
    let path = str_arg(&args, 0, name)?;
    let outcome = (|| -> std::result::Result<i64, ArchiveError> {
        let file = File::create(path)?;
        let writer = ZipWriter::new(BufWriter::new(file));
        let mut tbl = lock_table();
        let id = tbl.alloc_id();
        tbl.zip_writers.insert(
            id,
            Arc::new(Mutex::new(ZipWriterState {
                writer: Some(writer),
            })),
        );
        Ok(id)
    })();
    Ok(status_handle_tuple(outcome))
}

pub fn host_zip_writer_add_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_writer_add_bytes";
    expect_arity(name, &args, 4)?;
    let handle = int_arg(&args, 0, name)?;
    let entry_name = str_arg(&args, 1, name)?;
    let data = bytes_arg(&args, 2, name)?;
    let method = int_arg(&args, 3, name)?;
    let writer = lock_table().zip_writers.get(&handle).cloned();
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).add_bytes(entry_name, &data, method),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_zip_writer_add_file(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_writer_add_file";
    expect_arity(name, &args, 4)?;
    let handle = int_arg(&args, 0, name)?;
    let archive_name = str_arg(&args, 1, name)?;
    let source_path = str_arg(&args, 2, name)?;
    let method = int_arg(&args, 3, name)?;
    let writer = lock_table().zip_writers.get(&handle).cloned();
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).add_file(archive_name, source_path, method),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_zip_writer_add_dir(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_writer_add_dir";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let dir_name = str_arg(&args, 1, name)?;
    let writer = lock_table().zip_writers.get(&handle).cloned();
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).add_dir(dir_name),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_zip_writer_finish(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_writer_finish";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let writer = lock_table().zip_writers.remove(&handle);
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).finish(),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_zip_writer_close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "zip::__aura_writer_close";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    lock_table().zip_writers.remove(&handle);
    Ok(Value::Unit)
}

// ---------------------------------------------------------------------------
// TAR host builtins
// ---------------------------------------------------------------------------

pub fn host_tar_open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_open";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let gzip = bool_arg(&args, 1, name)?;
    let outcome = (|| -> std::result::Result<i64, ArchiveError> {
        let file = File::open(path)?;
        let buffered = BufReader::new(file);
        let reader: Box<dyn Read + Send> = if gzip {
            Box::new(MultiGzDecoder::new(buffered))
        } else {
            Box::new(buffered)
        };
        let state = TarStreamState {
            reader,
            current_entry_id: None,
            remaining_payload: 0,
            remaining_padding: 0,
            global_pax: PaxOverrides::default(),
            validate_trailer: false,
            eof: false,
        };
        let mut tbl = lock_table();
        let id = tbl.alloc_id();
        tbl.tar_readers.insert(id, Arc::new(Mutex::new(state)));
        Ok(id)
    })();
    Ok(status_handle_tuple(outcome))
}

pub fn host_tar_open_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_open_bytes";
    expect_arity(name, &args, 2)?;
    let bytes = bytes_arg(&args, 0, name)?;
    let gzip = bool_arg(&args, 1, name)?;
    let cursor = Cursor::new(bytes);
    let reader: Box<dyn Read + Send> = if gzip {
        Box::new(MultiGzDecoder::new(cursor))
    } else {
        Box::new(cursor)
    };
    let state = TarStreamState {
        reader,
        current_entry_id: None,
        remaining_payload: 0,
        remaining_padding: 0,
        global_pax: PaxOverrides::default(),
        validate_trailer: false,
        eof: false,
    };
    let mut tbl = lock_table();
    let id = tbl.alloc_id();
    tbl.tar_readers.insert(id, Arc::new(Mutex::new(state)));
    Ok(status_handle_tuple(Ok(id)))
}

pub fn host_tar_next_entry(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_next_entry";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let reader = lock_table().tar_readers.get(&handle).cloned();
    let outcome = (|| -> std::result::Result<Option<(i64, TarEntryMeta)>, ArchiveError> {
        let reader = reader.ok_or(ArchiveError::Closed)?;
        let mut guard = lock_mutex(&reader);
        let prev_entry = guard.current_entry_id.take();
        if let Some(old_id) = prev_entry {
            lock_table().tar_entries.remove(&old_id);
        }
        match guard.next_entry_meta()? {
            None => Ok(None),
            Some(meta) => {
                let mut tbl = lock_table();
                let entry_id = tbl.alloc_id();
                guard.current_entry_id = Some(entry_id);
                tbl.tar_entries.insert(
                    entry_id,
                    TarEntryRef {
                        reader: Arc::clone(&reader),
                        entry_id,
                    },
                );
                Ok(Some((entry_id, meta)))
            }
        }
    })();

    let (status, found, entry_id, path, size, flags, link_target, msg) = match outcome {
        Ok(Some((entry_id, meta))) => (
            0,
            true,
            entry_id,
            meta.path.clone(),
            meta.size as i64,
            meta.flags(),
            meta.link_target,
            String::new(),
        ),
        Ok(None) => (
            0,
            false,
            0,
            String::new(),
            0,
            0,
            String::new(),
            String::new(),
        ),
        Err(err) => {
            let (status, _, msg, _) = err.parts();
            (status, false, 0, String::new(), 0, 0, String::new(), msg)
        }
    };
    Ok(tuple(
        vec![
            Type::named("int64"),
            Type::named("bool"),
            Type::named("int64"),
            Type::named("str"),
            Type::named("int64"),
            Type::named("int64"),
            Type::named("str"),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            Value::Bool(found),
            int_val(entry_id),
            Value::string(path),
            int_val(size),
            int_val(flags),
            Value::string(link_target),
            Value::string(msg),
        ],
    ))
}

pub fn host_tar_entries(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_entries";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let reader = lock_table().tar_readers.get(&handle).cloned();
    type TarEntriesWire = (Vec<String>, Vec<String>, Vec<i64>);
    let outcome = (|| -> std::result::Result<TarEntriesWire, ArchiveError> {
        let reader = reader.ok_or(ArchiveError::Closed)?;
        let mut guard = lock_mutex(&reader);
        let mut paths = Vec::new();
        let mut targets = Vec::new();
        let mut meta = Vec::new();
        while let Some(entry) = guard.next_entry_meta()? {
            let flags = entry.flags();
            let size = entry.size as i64;
            paths.push(entry.path);
            targets.push(entry.link_target);
            meta.push(size);
            meta.push(flags);
        }
        Ok((paths, targets, meta))
    })();
    let (status, paths, targets, meta, msg) = match outcome {
        Ok((paths, targets, meta)) => (0, paths, targets, meta, String::new()),
        Err(err) => {
            let (status, _, msg, _) = err.parts();
            (status, Vec::new(), Vec::new(), Vec::new(), msg)
        }
    };
    Ok(tuple(
        vec![
            Type::named("int64"),
            str_list_ty(),
            str_list_ty(),
            int_list_ty(),
            Type::named("str"),
        ],
        vec![
            int_val(status),
            str_list_val(paths),
            str_list_val(targets),
            int_list_val(meta),
            Value::string(msg),
        ],
    ))
}

pub fn host_tar_entry_read_chunk(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_entry_read_chunk";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let max_bytes = chunk_size_arg(int_arg(&args, 1, name)?, name)?;
    let entry_ref = lock_table()
        .tar_entries
        .get(&handle)
        .map(|r| (Arc::clone(&r.reader), r.entry_id));
    let outcome = match entry_ref {
        None => Err(ArchiveError::Closed),
        Some((reader, entry_id)) => lock_mutex(&reader).read_entry_chunk(entry_id, max_bytes),
    };
    Ok(status_chunk_tuple(outcome))
}

pub fn host_tar_entry_read_all(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_entry_read_all";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let max_bytes = non_negative_limit(int_arg(&args, 1, name)?, name, "`max_bytes`")?;
    let entry_ref = lock_table()
        .tar_entries
        .get(&handle)
        .map(|r| (Arc::clone(&r.reader), r.entry_id));
    let outcome = match entry_ref {
        None => Err(ArchiveError::Closed),
        Some((reader, entry_id)) => lock_mutex(&reader).read_entry_all(entry_id, max_bytes),
    };
    Ok(status_bytes_tuple(outcome))
}

pub fn host_tar_entry_read_string(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_entry_read_string";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let max_bytes = non_negative_limit(int_arg(&args, 1, name)?, name, "`max_bytes`")?;
    let entry_ref = lock_table()
        .tar_entries
        .get(&handle)
        .map(|r| (Arc::clone(&r.reader), r.entry_id));
    let outcome = (|| -> std::result::Result<String, ArchiveError> {
        let (reader, entry_id) = entry_ref.ok_or(ArchiveError::Closed)?;
        let mut guard = lock_mutex(&reader);
        let bytes = guard.read_entry_all(entry_id, max_bytes)?;
        String::from_utf8(bytes).map_err(invalid_archive_err)
    })();
    Ok(status_string_tuple(outcome))
}

pub fn host_tar_entry_close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_entry_close";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    lock_table().tar_entries.remove(&handle);
    Ok(Value::Unit)
}

pub fn host_tar_extract_all(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_extract_all";
    expect_arity(name, &args, 6)?;
    let handle = int_arg(&args, 0, name)?;
    let target_dir = str_arg(&args, 1, name)?;
    let limits = ExtractLimits {
        max_total_bytes: non_negative_limit(int_arg(&args, 2, name)?, name, "`max_total_bytes`")?,
        max_entries: non_negative_limit(int_arg(&args, 3, name)?, name, "`max_entries`")?,
        max_entry_bytes: non_negative_limit(int_arg(&args, 4, name)?, name, "`max_entry_bytes`")?,
        allow_symlinks: bool_arg(&args, 5, name)?,
    };
    let reader = lock_table().tar_readers.get(&handle).cloned();
    let outcome = match reader {
        None => Err(ArchiveError::Closed),
        Some(reader) => lock_mutex(&reader).extract_all(target_dir, limits),
    };
    Ok(status_extract_tuple(outcome))
}

pub fn host_tar_close_reader(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_close_reader";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let removed = lock_table().tar_readers.remove(&handle);
    if let Some(reader) = removed {
        let mut guard = lock_mutex(&reader);
        if let Some(entry_id) = guard.current_entry_id.take() {
            lock_table().tar_entries.remove(&entry_id);
        }
    }
    Ok(Value::Unit)
}

pub fn host_tar_create(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_create";
    expect_arity(name, &args, 3)?;
    let path = str_arg(&args, 0, name)?;
    let gzip = bool_arg(&args, 1, name)?;
    let level = int_arg(&args, 2, name)?;
    if gzip && !(0..=9).contains(&level) {
        return Err(domain_error(
            name,
            format!("requires compression `level` between 0 and 9, found `{level}`"),
        ));
    }
    let outcome = (|| -> std::result::Result<i64, ArchiveError> {
        let file = File::create(path)?;
        let buffered = BufWriter::new(file);
        let sink = if gzip {
            let encoder = GzEncoder::new(buffered, Compression::new(level as u32));
            TarWriterSink::Gzip(Box::new(TarBuilder::new(encoder)))
        } else {
            TarWriterSink::Plain(TarBuilder::new(buffered))
        };
        let mut tbl = lock_table();
        let id = tbl.alloc_id();
        tbl.tar_writers.insert(
            id,
            Arc::new(Mutex::new(TarWriterState { sink: Some(sink) })),
        );
        Ok(id)
    })();
    Ok(status_handle_tuple(outcome))
}

pub fn host_tar_writer_add_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_writer_add_bytes";
    expect_arity(name, &args, 3)?;
    let handle = int_arg(&args, 0, name)?;
    let entry_name = str_arg(&args, 1, name)?;
    let data = bytes_arg(&args, 2, name)?;
    let writer = lock_table().tar_writers.get(&handle).cloned();
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).add_bytes(entry_name, &data),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_tar_writer_add_file(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_writer_add_file";
    expect_arity(name, &args, 3)?;
    let handle = int_arg(&args, 0, name)?;
    let archive_name = str_arg(&args, 1, name)?;
    let source_path = str_arg(&args, 2, name)?;
    let writer = lock_table().tar_writers.get(&handle).cloned();
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).add_file(archive_name, source_path),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_tar_writer_add_dir(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_writer_add_dir";
    expect_arity(name, &args, 2)?;
    let handle = int_arg(&args, 0, name)?;
    let dir_name = str_arg(&args, 1, name)?;
    let writer = lock_table().tar_writers.get(&handle).cloned();
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).add_dir(dir_name),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_tar_writer_finish(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_writer_finish";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    let writer = lock_table().tar_writers.remove(&handle);
    let outcome = match writer {
        None => Err(ArchiveError::Closed),
        Some(writer) => lock_mutex(&writer).finish(),
    };
    Ok(status_unit_tuple(outcome))
}

pub fn host_tar_writer_close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tar::__aura_writer_close";
    expect_arity(name, &args, 1)?;
    let handle = int_arg(&args, 0, name)?;
    lock_table().tar_writers.remove(&handle);
    Ok(Value::Unit)
}

/// Dispatches zip, tar and Zstandard calls for the MIR interpreter.
pub fn archive_host_function(name: &str) -> Option<ArchiveHostFn> {
    let function: ArchiveHostFn = match name {
        "zip::__aura_open" => host_zip_open,
        "zip::__aura_open_bytes" => host_zip_open_bytes,
        "zip::__aura_entries" => host_zip_entries,
        "zip::__aura_read_entry" => host_zip_read_entry,
        "zip::__aura_read_entry_string" => host_zip_read_entry_string,
        "zip::__aura_open_entry" => host_zip_open_entry,
        "zip::__aura_entry_read_chunk" => host_zip_entry_read_chunk,
        "zip::__aura_entry_read_all" => host_zip_entry_read_all,
        "zip::__aura_entry_close" => host_zip_entry_close,
        "zip::__aura_extract_all" => host_zip_extract_all,
        "zip::__aura_close_reader" => host_zip_close_reader,
        "zip::__aura_create" => host_zip_create,
        "zip::__aura_writer_add_bytes" => host_zip_writer_add_bytes,
        "zip::__aura_writer_add_file" => host_zip_writer_add_file,
        "zip::__aura_writer_add_dir" => host_zip_writer_add_dir,
        "zip::__aura_writer_finish" => host_zip_writer_finish,
        "zip::__aura_writer_close" => host_zip_writer_close,
        "tar::__aura_open" => host_tar_open,
        "tar::__aura_open_bytes" => host_tar_open_bytes,
        "tar::__aura_next_entry" => host_tar_next_entry,
        "tar::__aura_entries" => host_tar_entries,
        "tar::__aura_entry_read_chunk" => host_tar_entry_read_chunk,
        "tar::__aura_entry_read_all" => host_tar_entry_read_all,
        "tar::__aura_entry_read_string" => host_tar_entry_read_string,
        "tar::__aura_entry_close" => host_tar_entry_close,
        "tar::__aura_extract_all" => host_tar_extract_all,
        "tar::__aura_close_reader" => host_tar_close_reader,
        "tar::__aura_create" => host_tar_create,
        "tar::__aura_writer_add_bytes" => host_tar_writer_add_bytes,
        "tar::__aura_writer_add_file" => host_tar_writer_add_file,
        "tar::__aura_writer_add_dir" => host_tar_writer_add_dir,
        "tar::__aura_writer_finish" => host_tar_writer_finish,
        "tar::__aura_writer_close" => host_tar_writer_close,
        "zstd::compress" => zstd_host::compress,
        "zstd::__aura_decompress" => zstd_host::decompress,
        "zstd::__aura_open" => zstd_host::open,
        "zstd::__aura_read_chunk" => zstd_host::read_chunk,
        "zstd::__aura_create" => zstd_host::create,
        "zstd::__aura_write" => zstd_host::write,
        "zstd::__aura_finish" => zstd_host::finish,
        "zstd::__aura_close" => zstd_host::close,
        "tar::__aura_open_zst" => zstd_host::tar_open,
        "tar::__aura_create_zst" => zstd_host::tar_create,
        "tar::__aura_open_zst_bytes" => zstd_host::tar_open_bytes,
        _ => return None,
    };
    Some(function)
}

#[cfg(test)]
#[path = "archive_host_tests.rs"]
mod tests;
