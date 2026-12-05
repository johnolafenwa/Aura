# ADR-0193: Extended File Operations

- Status: Accepted
- Date: 2026-12-02

## Decision

Extend the builtin `fs` module with an Aura source part (`crates/aura-compiler/std/fs.au`) backed by host builtins in `crates/aura-runtime/src/fs_host.rs`. Keep all existing `fs` functions and `fs.File` unchanged. Every fallible operation returns `Result[..., io.Error]`.

1. **One-shot truncate.** `fs.truncate(path: str, size: int64) -> Result[None, io.Error]` resizes an existing file. Negative sizes return `io.Error.InvalidInput`. Handle-based `fs.File.seek`, `fs.File.tell`, and `fs.File.truncate` remain deferred to a compiler-core follow-up on `FileValue`.
2. **Metadata and permissions.** `fs.metadata` follows symlinks and `fs.symlink_metadata` does not. `fs.Metadata.mode` and `fs.Permissions.mode` carry Unix POSIX mode bits masked to `0o7777`, and are `None` on Windows. `fs.set_permissions` validates `mode` against `0..=0o7777` on every platform, applies POSIX mode bits on Unix, and derives the Windows read-only attribute from `(mode & 0o222) == 0` on Windows.
3. **Symlink rules for recursive operations.** `fs.remove_dir_all` never follows symlinks, including at the root path. `fs.copy_dir` refuses copying a directory onto itself or into a descendant with `io.Error.InvalidInput`, recreates symlinks when `follow_symlinks = false`, and detects ancestor directory cycles when `follow_symlinks = true`. `fs.walk` returns descendants starting at `depth == 1` in sorted pre-order and rejects cycles when `follow_symlinks = true`.
4. **Memory-mapped files.** `fs.mmap_read` and `fs.mmap_write` return non-copy owned handles `fs.Mmap` and `fs.MmapMut` backed by `memmap2`. Empty files use an empty state without calling OS `mmap`. Both handles provide deterministic cleanup via `close()` and `with` blocks. Whole-mapping and slice reads enforce the 256 MiB `fs` read cap. Zero-copy `Span[uint8]` views over mapped memory remain deferred until `Span[T]` extends beyond `list[T]`.
5. **File watching.** `fs.watch` returns a non-copy owned `fs.Watcher` backed by `notify`. `Watcher.next_event` waits through `run_blocking_io` with bounded wait slices so it cooperates with Aura `TaskGroup` scheduling and task cancellation. `Watcher.close` and `with` blocks stop the watcher and wake waiters immediately.

## Rationale

Splitting the typed API into `std/fs.au` and the OS operations into `fs_host.rs` matches `std/image.au` and `std/numbers.au`. Each host function has its own exported native entry in `host_builtin_entries!`, so binaries that import `fs` without using memory maps or watchers dead-strip `memmap2` and `notify` under `--gc-sections`. Keeping `def __drop__` out of `std/fs.au` avoids pulling `class_drop` into `examples/io/unix_tls_roundtrip.au` (`tls`) while unconstructed hooked stdlib classes are not pruned in `native_codegen_class_drop.rs`.

Validating POSIX mode ranges on all platforms prevents silent bugs in cross-platform code, while keeping `mode` as `int64 | None` avoids pretending Windows has Unix mode bits. Representing empty memory maps without an OS `mmap` call guarantees consistent behavior across Linux, macOS, and Windows.

## Consequences

- `aura-runtime` adds `memmap2 = "0.9"` (MIT OR Apache-2.0) and `notify = "8"` (CC0-1.0).
- Four compiler-core items remain tracked in Checkpoint 58 for follow-up work: `fs.File.seek`/`tell`/`truncate`, the `fs.read_dir` skipped-entry fix, zero-copy `Span[uint8]` over `Mmap`, and automatic drop cleanup on unclosed `Mmap`/`MmapMut`/`Watcher` without linking `class_drop` into `tls`.
