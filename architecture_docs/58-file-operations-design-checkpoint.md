# File Operations Design Checkpoint

ADR-0193 records the library-visible design choices for the extended `fs` module. This checkpoint settles the API surface, platform permission rules, symlink behavior, memory-mapped file lifecycle, watcher task cooperation, error handling, and the three sub-parts deferred to compiler-core work.

## Starting Point

Before this change, `fs` exposes fourteen host functions and one builtin handle type, `fs.File`. It has no metadata inspection beyond `fs.exists`, no permission API, no recursive directory operations, no directory walker, no one-shot truncate, no memory-mapped file handles, and no filesystem watcher.

The native binary gate includes `examples/io/unix_tls_roundtrip.au` as subject `tls`. That program imports `fs`, requires `class_drop` to stay absent from the linked binary, and enforces a 10% binary size budget. Any Aura source part merged into `fs` must keep unused functions and drop hooks dead-stripped from binaries that only use basic `fs` calls.

## Implemented Surface

The extended API lives in the Aura source part `crates/aura-compiler/std/fs.au`, backed by host builtins in `crates/aura-runtime/src/fs_host.rs`. Every fallible operation returns `Result[..., io.Error]`, matching the existing `fs` contract. Every host call flushes buffered `fs.File` handles first so buffered writes are visible before host operations inspect or map a path.

### One-Shot Truncate

| API | Signature | Behavior |
| --- | --- | --- |
| `fs.truncate` | `truncate(path: str, size: int64) -> Result[None, io.Error]` | Opens an existing file for writing and sets its length to `size`. Rejects `size < 0` with `io.Error.InvalidInput`. Does not create a missing file. |

### Metadata

`fs.FileKind` classifies a filesystem entry as `File`, `Directory`, `Symlink`, or `Other`.

`fs.Metadata` carries ten public fields:

| Field | Type | Meaning |
| --- | --- | --- |
| `size` | `int64` | Size in bytes. Returns `io.Error.InvalidData` if the host size exceeds `int64`. |
| `kind` | `FileKind` | Entry classification. |
| `is_file` | `bool` | `true` when `kind` is `FileKind.File`. |
| `is_dir` | `bool` | `true` when `kind` is `FileKind.Directory`. |
| `is_symlink` | `bool` | `true` when `kind` is `FileKind.Symlink`. |
| `readonly` | `bool` | Host read-only flag. |
| `mode` | `int64 \| None` | Unix POSIX mode bits masked to `0o7777`. `None` on Windows. |
| `modified_unix_ms` | `int64 \| None` | Last modification time in milliseconds from the Unix epoch, or `None` when unsupported. |
| `accessed_unix_ms` | `int64 \| None` | Last access time in milliseconds from the Unix epoch, or `None` when unsupported. |
| `created_unix_ms` | `int64 \| None` | Creation time in milliseconds from the Unix epoch, or `None` when unsupported. |

Timestamps before the Unix epoch are negative `int64` values.

| API | Signature | Symlink rule |
| --- | --- | --- |
| `fs.metadata` | `metadata(path: str) -> Result[Metadata, io.Error]` | Follows symlinks. `is_symlink` is `false`. |
| `fs.symlink_metadata` | `symlink_metadata(path: str) -> Result[Metadata, io.Error]` | Does not follow symlinks. Reports `FileKind.Symlink` and `is_symlink == true` for a link. |

### Permissions

`fs.Permissions` carries `readonly: bool` and `mode: int64 | None`, with associated constructors `Permissions.from_readonly(readonly: bool)` and `Permissions.from_mode(mode: int64)`.

| API | Signature | Behavior |
| --- | --- | --- |
| `fs.permissions` | `permissions(path: str) -> Result[Permissions, io.Error]` | Follows symlinks and reads the target's permissions. |
| `fs.set_permissions` | `set_permissions(path: str, perms: Permissions) -> Result[None, io.Error]` | Follows symlinks and updates the target's permissions. |

Platform semantics are explicit:

- **Unix.** `fs.permissions` sets `mode` to the POSIX permission bits masked to `0o7777` and sets `readonly` from the host flag. `fs.set_permissions` applies `perms.mode` directly when present, after rejecting values outside `0..=0o7777` with `io.Error.InvalidInput`. When `perms.mode` is `None`, it reads the existing permissions, applies `set_readonly(perms.readonly)`, and writes them back.
- **Windows.** POSIX mode bits do not exist on Windows. `fs.permissions` always returns `mode = None` and reads the Windows read-only attribute. `fs.set_permissions` validates `perms.mode` against `0..=0o7777` when present so invalid mode values fail consistently across platforms, then derives the read-only attribute from `(mode & 0o222) == 0`. When `perms.mode` is `None`, it applies `perms.readonly` directly.

### Recursive And Directory Operations

| API | Signature | Contract |
| --- | --- | --- |
| `fs.create_dir_all` | `create_dir_all(path: str) -> Result[None, io.Error]` | Creates `path` and every missing parent directory. Succeeds if `path` is already a directory. |
| `fs.remove_dir` | `remove_dir(path: str) -> Result[None, io.Error]` | Removes one empty directory. |
| `fs.remove_dir_all` | `remove_dir_all(path: str) -> Result[None, io.Error]` | Removes a directory tree without following symlinks. |
| `fs.copy_file` | `copy_file(source: str, target: str) -> Result[int64, io.Error]` | Copies one file and returns the byte count. Follows a symlink at `source` and replaces an existing file at `target`. |
| `fs.copy_dir` | `copy_dir(source: str, target: str, follow_symlinks: bool = false) -> Result[None, io.Error]` | Recursively copies directory `source` to `target` in sorted entry order. |
| `fs.walk` | `walk(root: str, follow_symlinks: bool = false, max_depth: int64 = -1) -> Result[list[WalkEntry], io.Error]` | Walks descendants of `root` in deterministic pre-order sorted by entry name. |

`fs.WalkEntry` carries `path: str`, `name: str`, `depth: int64`, `kind: FileKind`, and `is_symlink: bool`. Immediate children of `root` have `depth == 1`. `max_depth == -1` walks to any depth, `max_depth == 0` validates `root` as a directory and returns an empty list, and `max_depth < -1` returns `io.Error.InvalidInput`.

Symlink rules for recursive operations:

- **`fs.remove_dir_all`** inspects the root and every entry with `symlink_metadata`. If the root itself is a symlink, it removes the symlink and leaves the target untouched. Inside a directory, it unlinks symlinks without descending into them.
- **`fs.copy_dir`** rejects copying a directory onto itself or into any of its own descendants with `io.Error.InvalidInput`, resolving `source` and the deepest existing ancestor of `target` via canonical paths. With `follow_symlinks = false`, it recreates symlinks at `target` without traversing their targets. With `follow_symlinks = true`, it copies symlink targets as regular files or directories and tracks canonical ancestor directories to reject symlink cycles with `io.Error.InvalidInput`.
- **`fs.walk`** with `follow_symlinks = false` reports each symlink with `kind = FileKind.Symlink` and `is_symlink = true`, and does not descend into it. With `follow_symlinks = true`, it reports `is_symlink = true` alongside the resolved target's `kind`, tracks canonical ancestor directories to reject cycles with `io.Error.InvalidInput`, and returns the host `io.Error` if a symlink is broken.

### Memory-Mapped Files

`fs.Mmap` and `fs.MmapMut` are non-copy owned handles backed by `memmap2` and stored in a runtime handle table keyed by monotonic 64-bit IDs. Both classes keep their handle field private so user code can only construct them through `fs.mmap_read` and `fs.mmap_write`.

| API | Signature | Contract |
| --- | --- | --- |
| `fs.mmap_read` | `mmap_read(path: str) -> Result[Mmap, io.Error]` | Maps an existing file read-only. |
| `fs.mmap_write` | `mmap_write(path: str) -> Result[MmapMut, io.Error]` | Opens an existing file read-write and maps it read-write. |
| `Mmap.len` / `MmapMut.len` | `len(self) -> int64` | Mapped byte length, or `0` after `close()`. |
| `Mmap.is_empty` / `MmapMut.is_empty` | `is_empty(self) -> bool` | `true` when `len() == 0`. |
| `Mmap.get` / `MmapMut.get` | `get(self, index: int64) -> uint8` | Reads one byte. Traps with `AU4005` when closed or `AU4001` when out of bounds. |
| `Mmap.read_slice` / `MmapMut.read_slice` | `read_slice(self, start: int64, end: int64) -> Result[list[uint8], io.Error]` | Copies `[start, end)` into a `list[uint8]`. Capped at 256 MiB (`io.Error.InvalidData`). Rejects bad bounds with `io.Error.InvalidInput` and closed handles with `io.Error.Closed`. |
| `Mmap.to_bytes` / `MmapMut.to_bytes` | `to_bytes(self) -> Result[list[uint8], io.Error]` | Copies all mapped bytes into a `list[uint8]`. Capped at 256 MiB (`io.Error.InvalidData`). |
| `MmapMut.set` | `set(mut self, index: int64, value: uint8) -> Result[None, io.Error]` | Writes one byte. Rejects bad index with `io.Error.InvalidInput` and closed handle with `io.Error.Closed`. |
| `MmapMut.write_slice` | `write_slice(mut self, offset: int64, bytes: list[uint8]) -> Result[None, io.Error]` | Writes `bytes` starting at `offset`. Rejects out-of-range writes with `io.Error.InvalidInput` and closed handle with `io.Error.Closed`. |
| `MmapMut.flush` | `flush(mut self) -> Result[None, io.Error]` | Flushes modified pages to the operating system via `MmapMut::flush`. |
| `close` | `close(mut self) -> None` | Unmaps the region immediately. Idempotent. Compatible with `with`. |

Lifecycle and safety rules:

- **Empty files.** Mapping a 0-byte file does not call OS `mmap` or `MapViewOfFile`. After opening the file to verify existence and permissions, the runtime stores an empty in-memory state (`len() == 0`). This avoids OS-specific `EINVAL` and undefined-behavior edge cases on zero-length mappings.
- **Unmapping.** Calling `close()` or leaving a `with` block removes the entry from the runtime handle table and drops the `memmap2` mapping immediately.
- **External modification.** As with OS memory mappings in Rust and C, truncating or modifying a mapped file from another process while mapped can raise a host signal or show concurrent writes. Callers must coordinate external access.

### File Watching

`fs.WatchEventKind` has variants `Create`, `Modify`, `Remove`, `Rename`, and `Other`. `fs.WatchEvent` holds `kind: WatchEventKind` and `paths: list[str]`. `fs.Watcher` is a non-copy owned handle backed by `notify`.

| API | Signature | Contract |
| --- | --- | --- |
| `fs.watch` | `watch(path: str, recursive: bool = false) -> Result[Watcher, io.Error]` | Watches `path` for filesystem events. |
| `Watcher.next_event` | `next_event(mut self, timeout: Duration \| None = None) -> Result[WatchEvent \| None, io.Error]` | Waits for the next event, or returns `None` on timeout. Rejects negative timeout with `io.Error.InvalidInput` and closed watcher with `io.Error.Closed`. |
| `Watcher.try_next_event` | `try_next_event(mut self) -> Result[WatchEvent \| None, io.Error]` | Returns the next queued event without blocking, or `None` when none is queued. |
| `Watcher.close` | `close(mut self) -> None` | Stops the OS watcher and wakes any blocked waiter. Idempotent. Compatible with `with`. |

Task cooperation:

- The `notify` callback pushes decoded events (mapping `ModifyKind::Name(_)` to `WatchEventKind.Rename`) into a bounded `VecDeque` guarded by a `Mutex` and `Condvar` (cap 65,536 events).
- `next_event` pops immediately without hitting the blocking pool when an event is already queued.
- When the queue is empty, `next_event` calls `crate::runtime_value::run_blocking_io` with `current_lightweight_task_cancellation()`. Inside the pool job, it waits on the `Condvar` in bounded 50 ms slices and checks `poll_cancellation` and the `closed` flag on each wake. Cancelling a `TaskGroup` task wakes both the Aura task and the blocking pool worker promptly.

## Dependencies

- `memmap2 = "0.9"` (MIT OR Apache-2.0): cross-platform memory mapping for Linux, macOS, and Windows.
- `notify = "8"` (CC0-1.0): cross-platform filesystem notifications (inotify on Linux, FSEvents on macOS, ReadDirectoryChangesW on Windows).

Both crates use only system libraries already allowed by `scripts/check-aura-libraries.py`.

## Deferred Sub-Parts For Follow-Up Compiler Work

Four items require edits to compiler-core and `runtime_value.rs` files outside the library-only scope of this change and are deferred with exact specifications:

1. **`fs.File.seek`, `fs.File.tell`, and `fs.File.truncate`.**
   - Add `fs.SeekFrom` enum (`Start(offset: int64)`, `Current(offset: int64)`, `End(offset: int64)`).
   - Update `FileValue` in `crates/aura-runtime/src/runtime_value.rs`: flush write buffer and drop buffered read-ahead before seeking; compute `tell()` from the OS cursor minus unread read-ahead bytes after flushing pending writes; implement `truncate(size: int64)` by flushing writes, rejecting `size < 0` with `io.Error.InvalidInput`, calling `set_len(size as u64)`, and dropping any buffered read-ahead bytes beyond `size`.
   - Register the methods in `crates/aura-compiler/src/sema/call.rs` (and builtin receiver tables), `crates/aura-compiler/src/mir_runtime.rs`, `crates/aura-runtime/src/native_runtime.rs`, and `crates/aura-compiler/src/native_codegen*.rs`.
   - One-shot `fs.truncate(path, size)` is shipped in this change.

2. **`fs.read_dir` skipped-entry defect.**
   - In `crates/aura-compiler/src/mir_runtime.rs:10212-10215`, replace `.filter_map(|entry| entry.ok()).map(|entry| entry.file_name().to_string_lossy().to_string()).collect::<Vec<_>>()` with `.map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().to_string())).collect::<io::Result<Vec<_>>>()?`.
   - Apply the same two-line replacement in `crates/aura-runtime/src/native_runtime.rs:24092-24095`.
   - Update the known-defect note in `docs/manual/filesystem.md` and `docs/manual/current-limits.md` once fixed.

3. **Zero-copy `Span[uint8]` over `fs.Mmap` and `fs.MmapMut`.**
   - `Span[T]` currently covers `list[T]` only in `crates/aura-compiler/src/sema*.rs`, `crates/aura-compiler/src/mir*.rs`, and `crates/aura-compiler/src/native_codegen*.rs`.
   - Extending `Span[uint8]` to borrow mapped memory directly requires teaching `sema` borrow checking to hold a shared borrow on `Mmap` or `MmapMut` while the `Span[uint8]` lives (blocking `close()` and mutating methods) and teaching MIR and native codegen to extract `(ptr, len)` from the mapped backing slice.
   - Owned `fs.Mmap` and `fs.MmapMut` handles with byte and slice methods ship in this change.

4. **Automatic drop cleanup on unclosed `fs.Mmap`, `fs.MmapMut`, and `fs.Watcher` without linking `class_drop` into `tls`.**
   - Declaring `def __drop__(mut self)` in `crates/aura-compiler/std/fs.au` causes `mir.rs` to place those unused classes into `MirModule.classes` for every program that imports `fs`, including `examples/io/unix_tls_roundtrip.au` (`tls`). `crates/aura-compiler/src/native_codegen_class_drop.rs::owner_types` then becomes non-empty, causing `unix_tls_roundtrip.au`'s `TaskGroup.start(...)` callable to emit `aura_direct_drain_class_drops`, which violates `benchmarks/native_binaries/contents.json`'s `absent: ["class_drop"]` check for `tls`.
   - Two clean follow-up routes exist in compiler-core / runtime-core:
     - **Route A (compiler-core):** Prune hooked classes that are never constructed (no reachable `Instruction::ArmDrop`) in `mir_class_drop.rs` and `native_codegen_class_drop.rs::owner_types`, then add `def __drop__(mut self): self.close()` to `Mmap`, `MmapMut`, and `Watcher` in `std/fs.au`.
     - **Route B (runtime-core, matching `http.Stream` and `collections.__Store`):** Back `Mmap`, `MmapMut`, and `Watcher` with private `runtime_value.rs` resource variants whose Rust `Drop` unmaps or stops the watcher with zero `class_drop` hook overhead.
   - In this change, `Mmap`, `MmapMut`, and `Watcher` provide deterministic cleanup through `close()` and `with` blocks, matching `fs.File` and `http.Response`.
