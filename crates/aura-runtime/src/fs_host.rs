//! Host operations for the extended `fs` module.
//!
//! `crates/aura-compiler/std/fs.au` declares the public classes, enums, and
//! functions (`Metadata`, `Permissions`, `WalkEntry`, `Mmap`, `MmapMut`,
//! `Watcher`, and the directory and truncate helpers) and delegates OS work
//! to the `fs::__aura_*` builtins implemented here.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aura_core::types::Type;
use memmap2::{Mmap, MmapMut};
use notify::event::ModifyKind;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as NotifyWatcher};

use crate::collection_index::{ExternalStorage, SharedVec};
use crate::diag::{Diagnostic, Result};
use crate::integer::{IntegerKind, IntegerValue};
use crate::list_elements::ListElements;
use crate::runtime_value::host_builtins::HostBuiltinFn;
use crate::runtime_value::{
    current_lightweight_task_cancellation, flush_buffered_files, io_error, poll_cancellation,
    result_err, result_ok, run_blocking_io, CancellationContext, SharedType, TupleValue, Value,
    VecValue,
};

/// Same 256 MiB cap enforced by `fs.read_bytes` and `fs.File.read_bytes`.
const MAX_READ_BYTES: usize = 256 * 1024 * 1024;
const WATCHER_WAIT_SLICE: Duration = Duration::from_millis(50);

pub(crate) const FILE_KIND_FILE: i64 = 0;
pub(crate) const FILE_KIND_DIRECTORY: i64 = 1;
pub(crate) const FILE_KIND_SYMLINK: i64 = 2;
pub(crate) const FILE_KIND_OTHER: i64 = 3;

pub(crate) const WATCH_KIND_CREATE: i64 = 0;
pub(crate) const WATCH_KIND_MODIFY: i64 = 1;
pub(crate) const WATCH_KIND_REMOVE: i64 = 2;
pub(crate) const WATCH_KIND_RENAME: i64 = 3;
pub(crate) const WATCH_KIND_OTHER: i64 = 4;
// Negative codes encode Overflow as -1 - dropped, with -1 for an OS
// rescan request whose loss count is unknown. See fs.__watch_event.
const WATCH_KIND_RESCAN: i64 = -1;

static NEXT_HANDLE_ID: AtomicI64 = AtomicI64::new(1);

enum MmapStorage {
    ReadOnly(Mmap),
    ReadWrite(MmapMut),
    EmptyReadOnly,
    EmptyReadWrite,
    Closed,
}

impl MmapStorage {
    fn as_slice(&self) -> io::Result<&[u8]> {
        match self {
            Self::ReadOnly(map) => Ok(&map[..]),
            Self::ReadWrite(map) => Ok(&map[..]),
            Self::EmptyReadOnly | Self::EmptyReadWrite => Ok(&[]),
            Self::Closed => Err(closed_io_error()),
        }
    }

    fn as_mut_slice(&mut self) -> io::Result<&mut [u8]> {
        match self {
            Self::ReadWrite(map) => Ok(&mut map[..]),
            Self::EmptyReadWrite => Ok(&mut []),
            Self::ReadOnly(_) | Self::EmptyReadOnly => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "memory mapping is read-only",
            )),
            Self::Closed => Err(closed_io_error()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::ReadWrite(map) => map.flush(),
            Self::EmptyReadWrite => Ok(()),
            Self::ReadOnly(_) | Self::EmptyReadOnly => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "memory mapping is read-only",
            )),
            Self::Closed => Err(closed_io_error()),
        }
    }
}

struct WatcherQueue {
    events: VecDeque<io::Result<(i64, Vec<String>)>>,
    capacity: usize,
    dropped: i64,
    closed: bool,
}

impl WatcherQueue {
    fn pop_front(&mut self) -> Option<io::Result<(i64, Vec<String>)>> {
        // Evictions form a gap immediately before the oldest retained entry.
        // Keeping the count outside the deque lets a one-slot queue retain its newest event.
        if self.dropped > 0 {
            let code = WATCH_KIND_RESCAN - std::mem::take(&mut self.dropped);
            return Some(Ok((code, Vec::new())));
        }
        self.events.pop_front()
    }
}

struct WatcherShared {
    queue: Mutex<WatcherQueue>,
    condvar: Condvar,
}

impl WatcherShared {
    fn new(capacity: usize) -> Self {
        Self {
            queue: Mutex::new(WatcherQueue {
                events: VecDeque::new(),
                capacity,
                dropped: 0,
                closed: false,
            }),
            condvar: Condvar::new(),
        }
    }
}

struct WatcherEntry {
    _watcher: RecommendedWatcher,
    shared: Arc<WatcherShared>,
}

fn mmap_table() -> &'static Mutex<HashMap<i64, Arc<Mutex<MmapStorage>>>> {
    static TABLE: OnceLock<Mutex<HashMap<i64, Arc<Mutex<MmapStorage>>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn watcher_table() -> &'static Mutex<HashMap<i64, WatcherEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<i64, WatcherEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn next_handle_id() -> i64 {
    NEXT_HANDLE_ID.fetch_add(1, Ordering::Relaxed)
}

fn closed_io_error() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "resource is closed")
}

fn cancelled_io_error() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "operation cancelled")
}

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

fn str_arg(args: &[Value], index: usize, name: &str) -> Result<String> {
    match &args[index] {
        Value::String(text) => Ok(text.to_string()),
        _ => Err(domain(format!("`{name}` expects a `str` argument"))),
    }
}

fn i64_arg(args: &[Value], index: usize, name: &str) -> Result<i64> {
    match &args[index] {
        Value::Int(value) => value.as_i128().and_then(|v| i64::try_from(v).ok()),
        _ => None,
    }
    .ok_or_else(|| domain(format!("`{name}` expects an `int64` argument")))
}

fn u8_arg(args: &[Value], index: usize, name: &str) -> Result<u8> {
    match &args[index] {
        Value::Int(value) => value.as_i128().and_then(|v| u8::try_from(v).ok()),
        _ => None,
    }
    .ok_or_else(|| domain(format!("`{name}` expects a `uint8` argument")))
}

fn bool_arg(args: &[Value], index: usize, name: &str) -> Result<bool> {
    match &args[index] {
        Value::Bool(flag) => Ok(*flag),
        _ => Err(domain(format!("`{name}` expects a `bool` argument"))),
    }
}

fn duration_arg(args: &[Value], index: usize, name: &str) -> Result<i128> {
    match &args[index] {
        Value::Duration(nanos) => Ok(*nanos),
        _ => Err(domain(format!("`{name}` expects a `Duration` argument"))),
    }
}

fn bytes_arg(args: &[Value], index: usize, name: &str) -> Result<Vec<u8>> {
    let Value::Vec(list) = &args[index] else {
        return Err(domain(format!("`{name}` expects a `list[uint8]` argument")));
    };
    if let Some(bytes) = list.elements.as_uint8() {
        return Ok(bytes.to_vec());
    }
    let mut out = Vec::with_capacity(list.elements.len());
    for element in list.elements.iter() {
        match element.as_ref() {
            Value::Int(value) => {
                let byte = value
                    .as_i128()
                    .and_then(|v| u8::try_from(v).ok())
                    .ok_or_else(|| domain(format!("`{name}` expects a `list[uint8]` argument")))?;
                out.push(byte);
            }
            _ => {
                return Err(domain(format!("`{name}` expects a `list[uint8]` argument")));
            }
        }
    }
    Ok(out)
}

fn i64_val(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn u8_val(value: u8) -> Value {
    Value::Int(
        IntegerValue::from_typed_unsigned(u128::from(value), IntegerKind::Uint8)
            .expect("u8 fits uint8"),
    )
}

fn bytes_list_val(bytes: Vec<u8>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::from_uint8(bytes),
        str_view: Default::default(),
    })
}

fn str_list_val(items: Vec<String>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements: items.into_iter().map(Value::string).collect(),
        str_view: Default::default(),
    })
}

fn i64_list_val(items: Vec<i64>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements: items.into_iter().map(i64_val).collect(),
        str_view: Default::default(),
    })
}

fn bool_list_val(items: Vec<bool>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("bool"),
        elements: items.into_iter().map(Value::Bool).collect(),
        str_view: Default::default(),
    })
}

fn io_result_value(outcome: io::Result<Value>) -> Value {
    match outcome {
        Ok(value) => result_ok(value),
        Err(error) => result_err(io_error(error)),
    }
}

fn run_fs_io<T, F>(operation: F) -> io::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    let cancellation = current_lightweight_task_cancellation();
    run_blocking_io(operation, cancellation.as_ref())
}

fn file_kind_code(file_type: fs::FileType) -> i64 {
    if file_type.is_symlink() {
        FILE_KIND_SYMLINK
    } else if file_type.is_dir() {
        FILE_KIND_DIRECTORY
    } else if file_type.is_file() {
        FILE_KIND_FILE
    } else {
        FILE_KIND_OTHER
    }
}

pub(crate) fn system_time_to_unix_ms(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).ok(),
        Err(before) => {
            let millis = before.duration().as_millis();
            i64::try_from(millis).ok().and_then(i64::checked_neg)
        }
    }
}

fn permissions_mode_bits(perms: &fs::Permissions) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        i64::from(perms.mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = perms;
        -1
    }
}

fn apply_permissions(path: &Path, readonly: bool, has_mode: bool, mode: i64) -> io::Result<()> {
    if has_mode {
        if !(0..=0o7777).contains(&mode) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("permission mode must be in 0..=0o7777, found {mode}"),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = readonly;
            let perms = fs::Permissions::from_mode(mode as u32);
            return fs::set_permissions(path, perms);
        }
        #[cfg(not(unix))]
        {
            let derived_readonly = (mode & 0o222) == 0;
            let mut perms = fs::metadata(path)?.permissions();
            perms.set_readonly(derived_readonly);
            return fs::set_permissions(path, perms);
        }
    }
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_readonly(readonly);
    fs::set_permissions(path, perms)
}

fn remove_symlink_only(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::remove_file(path)
    }
    #[cfg(windows)]
    {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(_) => fs::remove_dir(path),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        fs::remove_file(path)
    }
}

fn remove_dir_tree_no_follow(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return remove_symlink_only(path);
    }
    if !meta.is_dir() {
        return Err(io::Error::other(format!(
            "path is not a directory: {}",
            path.display()
        )));
    }
    let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let child = entry.path();
        let child_meta = fs::symlink_metadata(&child)?;
        if child_meta.file_type().is_symlink() {
            remove_symlink_only(&child)?;
        } else if child_meta.is_dir() {
            remove_dir_tree_no_follow(&child)?;
        } else {
            fs::remove_file(&child)?;
        }
    }
    fs::remove_dir(path)
}

fn resolve_target_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut existing = absolute.clone();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut resolved = if existing.exists() {
        fs::canonicalize(&existing)?
    } else {
        existing
    };
    for part in tail.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn create_symlink_like(src_link: &Path, dst_link: &Path) -> io::Result<()> {
    let target = fs::read_link(src_link)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, dst_link)
    }
    #[cfg(windows)]
    {
        let points_to_dir = fs::metadata(src_link).map(|m| m.is_dir()).unwrap_or(false);
        if points_to_dir {
            std::os::windows::fs::symlink_dir(target, dst_link)
        } else {
            std::os::windows::fs::symlink_file(target, dst_link)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, dst_link);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "symlinks are not supported on this platform",
        ))
    }
}

fn copy_dir_recursive(
    source: &Path,
    target: &Path,
    follow_symlinks: bool,
    ancestors: &mut HashSet<PathBuf>,
) -> io::Result<()> {
    fs::create_dir_all(target)?;
    let mut entries = fs::read_dir(source)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name();
        let src_child = entry.path();
        let dst_child = target.join(&name);
        let sym_meta = fs::symlink_metadata(&src_child)?;
        let is_symlink = sym_meta.file_type().is_symlink();
        if is_symlink && !follow_symlinks {
            if fs::symlink_metadata(&dst_child).is_ok() {
                remove_symlink_only(&dst_child)?;
            }
            create_symlink_like(&src_child, &dst_child)?;
            continue;
        }
        let meta = if is_symlink {
            fs::metadata(&src_child)?
        } else {
            sym_meta
        };
        if meta.is_dir() {
            let canon = fs::canonicalize(&src_child)?;
            if !ancestors.insert(canon.clone()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("symlink cycle detected at {}", src_child.display()),
                ));
            }
            let result = copy_dir_recursive(&src_child, &dst_child, follow_symlinks, ancestors);
            ancestors.remove(&canon);
            result?;
        } else if meta.is_file() {
            fs::copy(&src_child, &dst_child)?;
        }
    }
    Ok(())
}

struct WalkResults {
    paths: Vec<String>,
    names: Vec<String>,
    depths: Vec<i64>,
    kinds: Vec<i64>,
    is_symlinks: Vec<bool>,
}

fn walk_recursive(
    dir: &Path,
    depth: i64,
    follow_symlinks: bool,
    max_depth: i64,
    ancestors: &mut HashSet<PathBuf>,
    out: &mut WalkResults,
) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name().to_string_lossy().into_owned());
    for entry in entries {
        let child = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let sym_meta = fs::symlink_metadata(&child)?;
        let is_symlink = sym_meta.file_type().is_symlink();
        let effective_meta = if is_symlink && follow_symlinks {
            fs::metadata(&child)?
        } else {
            sym_meta
        };
        let kind = if is_symlink && !follow_symlinks {
            FILE_KIND_SYMLINK
        } else {
            file_kind_code(effective_meta.file_type())
        };
        out.paths.push(child.to_string_lossy().into_owned());
        out.names.push(name);
        out.depths.push(depth);
        out.kinds.push(kind);
        out.is_symlinks.push(is_symlink);

        let should_descend = kind == FILE_KIND_DIRECTORY && (max_depth < 0 || depth < max_depth);
        if should_descend {
            let canon = fs::canonicalize(&child)?;
            if !ancestors.insert(canon.clone()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("symlink cycle detected at {}", child.display()),
                ));
            }
            let next_depth = depth.checked_add(1).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "directory depth overflow")
            })?;
            let result = walk_recursive(
                &child,
                next_depth,
                follow_symlinks,
                max_depth,
                ancestors,
                out,
            );
            ancestors.remove(&canon);
            result?;
        }
    }
    Ok(())
}

pub(crate) fn watch_event_kind_code(kind: &EventKind) -> i64 {
    match kind {
        EventKind::Create(_) => WATCH_KIND_CREATE,
        EventKind::Modify(ModifyKind::Name(_)) => WATCH_KIND_RENAME,
        EventKind::Modify(_) => WATCH_KIND_MODIFY,
        EventKind::Remove(_) => WATCH_KIND_REMOVE,
        EventKind::Access(_) | EventKind::Any | EventKind::Other => WATCH_KIND_OTHER,
    }
}

pub(crate) fn notify_error_to_io(error: notify::Error) -> io::Error {
    match error.kind {
        notify::ErrorKind::Io(io_err) => io_err,
        notify::ErrorKind::PathNotFound => {
            io::Error::new(io::ErrorKind::NotFound, "watch path not found")
        }
        notify::ErrorKind::WatchNotFound => {
            io::Error::new(io::ErrorKind::NotFound, "watch target not found")
        }
        notify::ErrorKind::InvalidConfig(_) => {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid watcher configuration")
        }
        notify::ErrorKind::MaxFilesWatch => io::Error::other("system watch limit reached"),
        notify::ErrorKind::Generic(message) => io::Error::other(message),
    }
}

fn wait_for_watcher_event(
    shared: &WatcherShared,
    deadline: Option<Instant>,
    cancellation: Option<&CancellationContext>,
) -> io::Result<Option<(i64, Vec<String>)>> {
    let mut guard = lock_unpoisoned(&shared.queue);
    loop {
        if let Some(item) = guard.pop_front() {
            return item.map(Some);
        }
        if guard.closed {
            return Err(closed_io_error());
        }
        if cancellation.is_some_and(poll_cancellation) {
            return Err(cancelled_io_error());
        }
        let slice = match deadline {
            Some(limit) => {
                let now = Instant::now();
                if now >= limit {
                    return Ok(None);
                }
                limit.saturating_duration_since(now).min(WATCHER_WAIT_SLICE)
            }
            None => WATCHER_WAIT_SLICE,
        };
        let (next_guard, _) = shared
            .condvar
            .wait_timeout(guard, slice)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next_guard;
    }
}

fn watcher_event_tuple(event: Option<(i64, Vec<String>)>) -> Value {
    let (has_event, kind_code, paths) = match event {
        Some((kind, paths)) => (true, kind, paths),
        None => (false, WATCH_KIND_OTHER, Vec::new()),
    };
    Value::Tuple(TupleValue {
        element_types: vec![
            Type::named("bool"),
            Type::named("int64"),
            Type::Named("list".to_string(), vec![Type::named("str")]),
        ]
        .into(),
        elements: vec![
            Value::Bool(has_event),
            i64_val(kind_code),
            str_list_val(paths),
        ],
    })
}

fn open_non_dir_file(path: &str, read: bool, write: bool, dir_msg: &str) -> io::Result<fs::File> {
    let file = match OpenOptions::new().read(read).write(write).open(path) {
        Ok(file) => file,
        Err(error) => {
            if error.kind() == io::ErrorKind::PermissionDenied
                && fs::metadata(path)
                    .map(|meta| meta.is_dir())
                    .unwrap_or(false)
            {
                return Err(io::Error::new(io::ErrorKind::IsADirectory, dir_msg));
            }
            return Err(error);
        }
    };
    if file.metadata()?.is_dir() {
        return Err(io::Error::new(io::ErrorKind::IsADirectory, dir_msg));
    }
    Ok(file)
}

pub fn host_fs_truncate(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_truncate";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let size = i64_arg(&args, 1, name)?;
    if size < 0 {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "truncate size cannot be negative",
        ))));
    }
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let file = open_non_dir_file(&path, false, true, "cannot truncate a directory")?;
        file.set_len(size as u64)
    });
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

pub fn host_fs_metadata(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_metadata";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let follow_symlinks = bool_arg(&args, 1, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let meta = if follow_symlinks {
            fs::metadata(&path)?
        } else {
            fs::symlink_metadata(&path)?
        };
        let size = i64::try_from(meta.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "file size exceeds int64"))?;
        let kind = file_kind_code(meta.file_type());
        let perms = meta.permissions();
        let readonly = perms.readonly();
        let mode = permissions_mode_bits(&perms);
        let modified = meta.modified().ok().and_then(system_time_to_unix_ms);
        let accessed = meta.accessed().ok().and_then(system_time_to_unix_ms);
        let created = meta.created().ok().and_then(system_time_to_unix_ms);
        Ok((size, kind, readonly, mode, modified, accessed, created))
    });
    Ok(io_result_value(outcome.map(
        |(size, kind, readonly, mode, modified, accessed, created)| {
            Value::Tuple(TupleValue {
                element_types: vec![
                    Type::named("int64"),
                    Type::named("int64"),
                    Type::named("bool"),
                    Type::named("int64"),
                    Type::named("bool"),
                    Type::named("int64"),
                    Type::named("bool"),
                    Type::named("int64"),
                    Type::named("bool"),
                    Type::named("int64"),
                ]
                .into(),
                elements: vec![
                    i64_val(size),
                    i64_val(kind),
                    Value::Bool(readonly),
                    i64_val(mode),
                    Value::Bool(modified.is_some()),
                    i64_val(modified.unwrap_or(0)),
                    Value::Bool(accessed.is_some()),
                    i64_val(accessed.unwrap_or(0)),
                    Value::Bool(created.is_some()),
                    i64_val(created.unwrap_or(0)),
                ],
            })
        },
    )))
}

pub fn host_fs_permissions(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_permissions";
    expect_arity(name, &args, 1)?;
    let path = str_arg(&args, 0, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let perms = fs::metadata(&path)?.permissions();
        Ok((perms.readonly(), permissions_mode_bits(&perms)))
    });
    Ok(io_result_value(outcome.map(|(readonly, mode)| {
        Value::Tuple(TupleValue {
            element_types: vec![Type::named("bool"), Type::named("int64")].into(),
            elements: vec![Value::Bool(readonly), i64_val(mode)],
        })
    })))
}

pub fn host_fs_set_permissions(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_set_permissions";
    expect_arity(name, &args, 4)?;
    let path = str_arg(&args, 0, name)?;
    let readonly = bool_arg(&args, 1, name)?;
    let has_mode = bool_arg(&args, 2, name)?;
    let mode = i64_arg(&args, 3, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || apply_permissions(Path::new(&path), readonly, has_mode, mode));
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

pub fn host_fs_create_dir_all(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_create_dir_all";
    expect_arity(name, &args, 1)?;
    let path = str_arg(&args, 0, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || fs::create_dir_all(path));
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

pub fn host_fs_remove_dir(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_remove_dir";
    expect_arity(name, &args, 1)?;
    let path = str_arg(&args, 0, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || fs::remove_dir(path));
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

pub fn host_fs_remove_dir_all(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_remove_dir_all";
    expect_arity(name, &args, 1)?;
    let path = str_arg(&args, 0, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || remove_dir_tree_no_follow(Path::new(&path)));
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

pub fn host_fs_copy_file(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_copy_file";
    expect_arity(name, &args, 2)?;
    let source = str_arg(&args, 0, name)?;
    let target = str_arg(&args, 1, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let copied = fs::copy(source, target)?;
        i64::try_from(copied).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "copied byte count exceeds int64",
            )
        })
    });
    Ok(io_result_value(outcome.map(i64_val)))
}

pub fn host_fs_copy_dir(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_copy_dir";
    expect_arity(name, &args, 3)?;
    let source = str_arg(&args, 0, name)?;
    let target = str_arg(&args, 1, name)?;
    let follow_symlinks = bool_arg(&args, 2, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let src_path = Path::new(&source);
        let dst_path = Path::new(&target);
        let src_meta = fs::metadata(src_path)?;
        if !src_meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source path is not a directory",
            ));
        }
        let canon_src = fs::canonicalize(src_path)?;
        let resolved_dst = resolve_target_path(dst_path)?;
        if resolved_dst == canon_src || resolved_dst.starts_with(&canon_src) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot copy a directory into itself",
            ));
        }
        let mut ancestors = HashSet::new();
        ancestors.insert(canon_src);
        copy_dir_recursive(src_path, dst_path, follow_symlinks, &mut ancestors)
    });
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

pub fn host_fs_walk(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_walk";
    expect_arity(name, &args, 3)?;
    let root = str_arg(&args, 0, name)?;
    let follow_symlinks = bool_arg(&args, 1, name)?;
    let max_depth = i64_arg(&args, 2, name)?;
    if max_depth < -1 {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "walk max_depth must be >= -1",
        ))));
    }
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let root_path = Path::new(&root);
        let meta = fs::metadata(root_path)?;
        if !meta.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "walk root is not a directory",
            ));
        }
        let mut out = WalkResults {
            paths: Vec::new(),
            names: Vec::new(),
            depths: Vec::new(),
            kinds: Vec::new(),
            is_symlinks: Vec::new(),
        };
        if max_depth == 0 {
            return Ok(out);
        }
        let mut ancestors = HashSet::new();
        ancestors.insert(fs::canonicalize(root_path)?);
        walk_recursive(
            root_path,
            1,
            follow_symlinks,
            max_depth,
            &mut ancestors,
            &mut out,
        )?;
        Ok(out)
    });
    Ok(io_result_value(outcome.map(|out| {
        let list_of = |ty: &str| Type::Named("list".to_string(), vec![Type::named(ty)]);
        Value::Tuple(TupleValue {
            element_types: vec![
                list_of("str"),
                list_of("str"),
                list_of("int64"),
                list_of("int64"),
                list_of("bool"),
            ]
            .into(),
            elements: vec![
                str_list_val(out.paths),
                str_list_val(out.names),
                i64_list_val(out.depths),
                i64_list_val(out.kinds),
                bool_list_val(out.is_symlinks),
            ],
        })
    })))
}

pub fn host_fs_mmap_open(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_open";
    expect_arity(name, &args, 2)?;
    let path = str_arg(&args, 0, name)?;
    let writable = bool_arg(&args, 1, name)?;
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let file = open_non_dir_file(&path, true, writable, "cannot memory-map a directory")?;
        let meta = file.metadata()?;
        let len = meta.len();
        if i64::try_from(len).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "file size exceeds int64",
            ));
        }
        let storage = if len == 0 {
            if writable {
                MmapStorage::EmptyReadWrite
            } else {
                MmapStorage::EmptyReadOnly
            }
        } else if writable {
            // SAFETY: The file is open for reading and writing and non-empty.
            // Concurrent external truncation is documented as an OS-level
            // requirement in Checkpoint 58 and docs/manual/filesystem.md.
            let map = unsafe { MmapMut::map_mut(&file)? };
            MmapStorage::ReadWrite(map)
        } else {
            // SAFETY: The file is open for reading and non-empty.
            // Concurrent external truncation is documented as an OS-level
            // requirement in Checkpoint 58 and docs/manual/filesystem.md.
            let map = unsafe { Mmap::map(&file)? };
            MmapStorage::ReadOnly(map)
        };
        let handle = next_handle_id();
        lock_unpoisoned(mmap_table()).insert(handle, Arc::new(Mutex::new(storage)));
        Ok(handle)
    });
    Ok(io_result_value(outcome.map(i64_val)))
}

fn lookup_mmap(handle: i64) -> Option<Arc<Mutex<MmapStorage>>> {
    if handle <= 0 {
        return None;
    }
    lock_unpoisoned(mmap_table()).get(&handle).cloned()
}

pub fn host_fs_mmap_len(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_len";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    let len = lookup_mmap(handle)
        .and_then(|entry| {
            lock_unpoisoned(&entry)
                .as_slice()
                .ok()
                .map(|s| s.len() as i64)
        })
        .unwrap_or(0);
    Ok(i64_val(len))
}

pub fn host_fs_mmap_get(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_get";
    expect_arity(name, &args, 2)?;
    let handle = i64_arg(&args, 0, name)?;
    let index = i64_arg(&args, 1, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Err(Diagnostic::coded("AU4005", "memory-mapped file is closed"));
    };
    let guard = lock_unpoisoned(&entry);
    let Ok(slice) = guard.as_slice() else {
        return Err(Diagnostic::coded("AU4005", "memory-mapped file is closed"));
    };
    let Some(idx) = usize::try_from(index).ok().filter(|idx| *idx < slice.len()) else {
        return Err(domain(format!(
            "mmap index {index} out of bounds for length {}",
            slice.len()
        )));
    };
    Ok(u8_val(slice[idx]))
}

pub fn host_fs_mmap_read_slice(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_read_slice";
    expect_arity(name, &args, 3)?;
    let handle = i64_arg(&args, 0, name)?;
    let start = i64_arg(&args, 1, name)?;
    let end = i64_arg(&args, 2, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };
    let guard = lock_unpoisoned(&entry);
    let slice = match guard.as_slice() {
        Ok(slice) => slice,
        Err(error) => return Ok(result_err(io_error(error))),
    };
    let (Ok(start_u), Ok(end_u)) = (usize::try_from(start), usize::try_from(end)) else {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mmap slice bounds cannot be negative",
        ))));
    };
    if start_u > end_u || end_u > slice.len() {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "mmap slice {start}..{end} out of bounds for length {}",
                slice.len()
            ),
        ))));
    }
    let count = end_u - start_u;
    if count > MAX_READ_BYTES {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidData,
            "mmap read exceeds 256 MiB limit",
        ))));
    }
    crate::builtin_limit::check(count as u64)?;
    Ok(result_ok(bytes_list_val(slice[start_u..end_u].to_vec())))
}

pub fn host_fs_mmap_to_bytes(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_to_bytes";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };
    let guard = lock_unpoisoned(&entry);
    let slice = match guard.as_slice() {
        Ok(slice) => slice,
        Err(error) => return Ok(result_err(io_error(error))),
    };
    if slice.len() > MAX_READ_BYTES {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidData,
            "mmap read exceeds 256 MiB limit",
        ))));
    }
    crate::builtin_limit::check(slice.len() as u64)?;
    Ok(result_ok(bytes_list_val(slice.to_vec())))
}

pub fn host_fs_mmap_set(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_set";
    expect_arity(name, &args, 3)?;
    let handle = i64_arg(&args, 0, name)?;
    let index = i64_arg(&args, 1, name)?;
    let byte = u8_arg(&args, 2, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };
    let mut guard = lock_unpoisoned(&entry);
    let slice = match guard.as_mut_slice() {
        Ok(slice) => slice,
        Err(error) => return Ok(result_err(io_error(error))),
    };
    let Some(idx) = usize::try_from(index).ok().filter(|idx| *idx < slice.len()) else {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "mmap index {index} out of bounds for length {}",
                slice.len()
            ),
        ))));
    };
    slice[idx] = byte;
    Ok(result_ok(Value::Unit))
}

pub fn host_fs_mmap_write_slice(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_write_slice";
    expect_arity(name, &args, 3)?;
    let handle = i64_arg(&args, 0, name)?;
    let offset = i64_arg(&args, 1, name)?;
    let bytes = bytes_arg(&args, 2, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };
    let mut guard = lock_unpoisoned(&entry);
    let slice = match guard.as_mut_slice() {
        Ok(slice) => slice,
        Err(error) => return Ok(result_err(io_error(error))),
    };
    let Some(start) = usize::try_from(offset).ok() else {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mmap write offset cannot be negative",
        ))));
    };
    let Some(end) = start.checked_add(bytes.len()) else {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mmap write range overflow",
        ))));
    };
    if end > slice.len() {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "mmap write {start}..{end} out of bounds for length {}",
                slice.len()
            ),
        ))));
    }
    slice[start..end].copy_from_slice(&bytes);
    Ok(result_ok(Value::Unit))
}

pub fn host_fs_mmap_flush(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_flush";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };
    let outcome = run_fs_io(move || lock_unpoisoned(&entry).flush());
    Ok(io_result_value(outcome.map(|()| Value::Unit)))
}

/// The owner of a `Span[uint8]` view's bytes: it keeps the mapping alive
/// until the last list handle that reads it in place is gone, so an early
/// `close()` can never unmap bytes that a view still reads.
#[repr(C)]
struct MappedBytes {
    header: ExternalStorage,
    _mapping: Arc<Mutex<MmapStorage>>,
}

/// Frees a [`MappedBytes`] owner.
///
/// # Safety
///
/// `owner` came from `Box::into_raw` of a `MappedBytes` in
/// [`host_fs_mmap_view`], and no handle reads it any more.
unsafe fn release_mapped_bytes(owner: *mut ExternalStorage) {
    // SAFETY: `header` is the first field of the `repr(C)` owner.
    drop(unsafe { Box::from_raw(owner.cast::<MappedBytes>()) });
}

/// `fs::__aura_mmap_view(handle)`: the hidden base list of a
/// `view part = map[a:b]` span (ADR-0240). The list reads the mapped bytes
/// in place and keeps the mapping alive while any handle to it lives. It is
/// never written: every write to such a list copies it first, and the
/// borrow checker allows only shared views of a mapping.
pub fn host_fs_mmap_view(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_view";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    let Some(entry) = lookup_mmap(handle) else {
        return Err(Diagnostic::coded("AU4005", "memory-mapped file is closed"));
    };
    let (bytes, len) = {
        let guard = lock_unpoisoned(&entry);
        let Ok(slice) = guard.as_slice() else {
            return Err(Diagnostic::coded("AU4005", "memory-mapped file is closed"));
        };
        (slice.as_ptr(), slice.len())
    };
    if len == 0 {
        return Ok(bytes_list_val(Vec::new()));
    }
    let owner = Box::into_raw(Box::new(MappedBytes {
        header: ExternalStorage::new(release_mapped_bytes),
        _mapping: entry,
    }));
    // SAFETY: the mapping is non-empty, so `bytes` is non-null, and its
    // storage lives in the `Arc` the owner holds. Only `close` replaces
    // the storage, and it leaves a mapping that an owner still holds in
    // place. Nothing writes the bytes while a view lives: a read-write
    // mapping's writers take `mut self`, which the view's loan excludes.
    let elements = unsafe { SharedVec::external(bytes, len, owner.cast()) };
    Ok(Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::Uint8(elements),
        str_view: Default::default(),
    }))
}

pub fn host_fs_mmap_close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_mmap_close";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    if handle > 0 {
        if let Some(entry) = lock_unpoisoned(mmap_table()).remove(&handle) {
            // A view's bytes keep the mapping until the view's list is
            // gone. Otherwise this was the last holder, and the mapping is
            // unmapped now.
            if Arc::strong_count(&entry) == 1 {
                *lock_unpoisoned(&entry) = MmapStorage::Closed;
            }
        }
    }
    Ok(Value::Unit)
}

fn push_watcher_event(shared: &WatcherShared, res: notify::Result<notify::Event>) {
    let mut guard = lock_unpoisoned(&shared.queue);
    if guard.closed {
        return;
    }
    if guard.events.len() == guard.capacity {
        let _ = guard.events.pop_front();
        guard.dropped = guard.dropped.saturating_add(1);
    }
    match res {
        Ok(event) if event.need_rescan() => {
            guard.events.push_back(Ok((WATCH_KIND_RESCAN, Vec::new())));
        }
        Ok(event) => {
            let kind = watch_event_kind_code(&event.kind);
            let paths = event
                .paths
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            guard.events.push_back(Ok((kind, paths)));
        }
        Err(error) => {
            guard.events.push_back(Err(notify_error_to_io(error)));
        }
    }
    shared.condvar.notify_all();
}

pub fn host_fs_watch(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_watch";
    expect_arity(name, &args, 3)?;
    let path = str_arg(&args, 0, name)?;
    let recursive = bool_arg(&args, 1, name)?;
    let capacity = usize::try_from(i64_arg(&args, 2, name)?).unwrap_or_default();
    if capacity == 0 {
        return Ok(result_err(io_error(io::Error::new(
            io::ErrorKind::InvalidInput,
            "watcher capacity must be positive and fit the host size",
        ))));
    }
    flush_buffered_files();
    let outcome = run_fs_io(move || {
        let watch_path = PathBuf::from(&path);
        // Validate path exists so error kind is consistently NotFound.
        let _ = fs::metadata(&watch_path)?;
        let shared = Arc::new(WatcherShared::new(capacity));
        let callback_shared = Arc::clone(&shared);
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            push_watcher_event(&callback_shared, res);
        })
        .map_err(notify_error_to_io)?;
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        watcher
            .watch(&watch_path, mode)
            .map_err(notify_error_to_io)?;
        let handle = next_handle_id();
        lock_unpoisoned(watcher_table()).insert(
            handle,
            WatcherEntry {
                _watcher: watcher,
                shared,
            },
        );
        Ok(handle)
    });
    Ok(io_result_value(outcome.map(i64_val)))
}

fn lookup_watcher(handle: i64) -> Option<Arc<WatcherShared>> {
    if handle <= 0 {
        return None;
    }
    lock_unpoisoned(watcher_table())
        .get(&handle)
        .map(|entry| Arc::clone(&entry.shared))
}

pub fn host_fs_watcher_next(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_watcher_next";
    expect_arity(name, &args, 3)?;
    let handle = i64_arg(&args, 0, name)?;
    let has_timeout = bool_arg(&args, 1, name)?;
    let timeout_ns = duration_arg(&args, 2, name)?;
    let timeout_duration = if has_timeout {
        if timeout_ns < 0 {
            return Ok(result_err(io_error(io::Error::new(
                io::ErrorKind::InvalidInput,
                "watcher timeout cannot be negative",
            ))));
        }
        let Ok(nanos) = u64::try_from(timeout_ns) else {
            return Ok(result_err(io_error(io::Error::new(
                io::ErrorKind::InvalidInput,
                "watcher timeout exceeds host duration range",
            ))));
        };
        Some(Duration::from_nanos(nanos))
    } else {
        None
    };
    let Some(shared) = lookup_watcher(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };

    // Fast path when an event is already queued, closed, or timeout is 0.
    {
        let mut guard = lock_unpoisoned(&shared.queue);
        if let Some(item) = guard.pop_front() {
            return Ok(io_result_value(
                item.map(|ev| watcher_event_tuple(Some(ev))),
            ));
        }
        if guard.closed {
            return Ok(result_err(io_error(closed_io_error())));
        }
        if timeout_duration == Some(Duration::ZERO) {
            return Ok(result_ok(watcher_event_tuple(None)));
        }
    }

    let deadline = match timeout_duration {
        Some(duration) => match Instant::now().checked_add(duration) {
            Some(limit) => Some(limit),
            None => {
                return Ok(result_err(io_error(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "watcher timeout overflows host deadline",
                ))));
            }
        },
        None => None,
    };
    let cancellation = current_lightweight_task_cancellation();
    let inner_cancel = cancellation.clone();
    let outcome = run_blocking_io(
        move || wait_for_watcher_event(&shared, deadline, inner_cancel.as_ref()),
        cancellation.as_ref(),
    );
    Ok(io_result_value(outcome.map(watcher_event_tuple)))
}

pub fn host_fs_watcher_try_next(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_watcher_try_next";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    let Some(shared) = lookup_watcher(handle) else {
        return Ok(result_err(io_error(closed_io_error())));
    };
    let mut guard = lock_unpoisoned(&shared.queue);
    if let Some(item) = guard.pop_front() {
        return Ok(io_result_value(
            item.map(|ev| watcher_event_tuple(Some(ev))),
        ));
    }
    if guard.closed {
        return Ok(result_err(io_error(closed_io_error())));
    }
    Ok(result_ok(watcher_event_tuple(None)))
}

pub fn host_fs_watcher_close(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "fs::__aura_watcher_close";
    expect_arity(name, &args, 1)?;
    let handle = i64_arg(&args, 0, name)?;
    if handle > 0 {
        if let Some(entry) = lock_unpoisoned(watcher_table()).remove(&handle) {
            let shared = entry.shared;
            drop(entry._watcher);
            let mut guard = lock_unpoisoned(&shared.queue);
            guard.closed = true;
            shared.condvar.notify_all();
        }
    }
    Ok(Value::Unit)
}

pub fn fs_host_function(name: &str) -> Option<HostBuiltinFn> {
    Some(match name {
        "fs::__aura_truncate" => host_fs_truncate,
        "fs::__aura_metadata" => host_fs_metadata,
        "fs::__aura_permissions" => host_fs_permissions,
        "fs::__aura_set_permissions" => host_fs_set_permissions,
        "fs::__aura_create_dir_all" => host_fs_create_dir_all,
        "fs::__aura_remove_dir" => host_fs_remove_dir,
        "fs::__aura_remove_dir_all" => host_fs_remove_dir_all,
        "fs::__aura_copy_file" => host_fs_copy_file,
        "fs::__aura_copy_dir" => host_fs_copy_dir,
        "fs::__aura_walk" => host_fs_walk,
        "fs::__aura_mmap_open" => host_fs_mmap_open,
        "fs::__aura_mmap_len" => host_fs_mmap_len,
        "fs::__aura_mmap_get" => host_fs_mmap_get,
        "fs::__aura_mmap_read_slice" => host_fs_mmap_read_slice,
        "fs::__aura_mmap_to_bytes" => host_fs_mmap_to_bytes,
        "fs::__aura_mmap_set" => host_fs_mmap_set,
        "fs::__aura_mmap_write_slice" => host_fs_mmap_write_slice,
        "fs::__aura_mmap_flush" => host_fs_mmap_flush,
        "fs::__aura_mmap_close" => host_fs_mmap_close,
        "fs::__aura_mmap_view" => host_fs_mmap_view,
        "fs::__aura_watch" => host_fs_watch,
        "fs::__aura_watcher_next" => host_fs_watcher_next,
        "fs::__aura_watcher_try_next" => host_fs_watcher_try_next,
        "fs::__aura_watcher_close" => host_fs_watcher_close,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "fs_host_tests.rs"]
mod tests;
