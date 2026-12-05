# ADR-0191: Pure-Rust Streaming `zip` And `tar` Archive Modules

- Status: Accepted
- Date: 2026-12-02
- Builds on: ADR-0073 (streaming reads and gzip)
- Design checkpoint: [Archives Design Checkpoint](../56-archives-design-checkpoint.md)

## Context

Aura programs need to read, inspect, create, and extract `.zip`, `.tar`, and
`.tar.gz` archives without shelling out to external commands. Archive code runs
on untrusted inputs, so extraction must block path traversal, symlink escapes,
and decompression bombs by default. At the same time, programs that do not
import `zip` or `tar` must not link archive code, and release binaries must not
gain new dynamic library dependencies.

## Decision

- **Two standalone builtin modules: `zip` and `tar`.** Each module has a host
  part declared in `crates/aura-compiler/src/builtin_modules.rs` and an
  Aura-source part in `crates/aura-compiler/std/zip.au` and
  `crates/aura-compiler/std/tar.au`. A program that imports neither links
  neither.
- **Pure-Rust runtime implementation.** `crates/aura-runtime` adds `zip` with
  `default-features = false, features = ["deflate-flate2-zlib-rs"]` and `tar`
  with `default-features = false`. Both reuse the existing `flate2` (`zlib-rs`)
  crate and introduce zero C or dynamic library dependencies.
- **Streaming handle architecture with `__drop__`.** Runtime state lives in a
  thread-safe handle table in `crates/aura-runtime/src/archive_host.rs` keyed
  by monotonic `int64` IDs. Aura `Reader`, `EntryReader`, `Entry`, and `Writer`
  classes own a private handle ID, expose an idempotent `close(mut self)`, and
  declare `def __drop__(mut self)` to release OS files and memory when dropped.
- **True streaming for both formats.**
  - `zip.open(path)` keeps a shared positioned file reader and parses only the
    central directory. `open_entry(name)` streams chunks directly from the entry
    offset with CRC-32 and uncompressed-length verification at EOF.
  - `tar.Reader` streams sequential 512-byte headers and payloads over plain or
    gzip-compressed files and byte buffers, skipping unread payload bytes in
    constant memory when advancing to the next entry.
  - `add_file` in both writers streams source files in 64 KiB chunks.
- **Safe-by-default extraction.** `extract_all` enforces `ExtractOptions`
  (`max_total_bytes = 256 MiB`, `max_entries = 10_000`,
  `max_entry_bytes = 64 MiB`, `allow_symlinks = false`), rejects absolute paths,
  Windows drive/UNC prefixes, NUL bytes, and `..` components across both `/`
  and `\`, refuses existing symlinks along ancestor and leaf paths (plus
  `O_NOFOLLOW` on Unix), rejects symlinks and hardlinks unless explicitly
  enabled and verified to stay within the target folder, and counts actual
  decompressed bytes as they stream.
- **Uniform typed errors.** Both `zip.Error` and `tar.Error` define `Io`,
  `InvalidArchive`, `NotFound`, `UnsafePath`, `UnsafeLink`, `TooLarge`,
  `TooManyEntries`, `Unsupported`, and `Closed`.

## Consequences

- File-backed archives and multi-megabyte entries stream in bounded memory on
  both the MIR interpreter and the direct native backend.
- Hostile archives fail with typed `UnsafePath`, `UnsafeLink`, `TooLarge`, or
  `TooManyEntries` errors before exhausting disk space or escaping the target
  directory.
- Native executables that do not import `zip` or `tar` do not link `zip`,
  `tar`, or `archive_host`, keeping `hello_world` and existing binary-size
  budgets unchanged.
- Encrypted zip entries, non-Deflate zip codecs, in-place archive mutation,
  extended file attributes, and POSIX ownership restoration remain out of scope
  and return `Error.Unsupported` where encountered.
