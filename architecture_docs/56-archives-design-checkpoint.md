# Archives Design Checkpoint

This checkpoint specifies the `zip` and `tar` standard-library modules for Aura.
[ADR-0191](decisions/0191-archives-zip-and-tar.md) records the library-visible
decisions.

## Goals

- Provide standalone `zip` and `tar` modules with no class inheritance and no
  external C dependencies.
- Stream file-backed archives on both read and write paths so large files and
  archives do not load into memory at once.
- Support `.tar` and `.tar.gz` through the existing pure-Rust `flate2`
  (`zlib-rs`) dependency.
- Enforce safe-by-default extraction rules against path traversal, symlink and
  hardlink escapes, existing-symlink overwrites, and zip or tar bombs.
- Keep `zip` and `tar` out of native executables that do not import them.

## Dependencies

`crates/aura-runtime` adds two pure-Rust crates:

| Crate | Version | Features | License |
| --- | --- | --- | --- |
| `zip` | `9.9.0` | `default-features = false`, `features = ["deflate-flate2-zlib-rs"]` | MIT |
| `tar` | `0.4.46` | `default-features = false` | MIT OR Apache-2.0 |

`zip` reuses the `flate2` `zlib-rs` backend already linked by `gzip`. Neither
crate pulls in `bzip2`, `zstd`, `lzma`, `aes`, `xattr`, or native C libraries.

## Public API Surface

### `zip` Module

| Symbol | Signature / Fields | Role |
| --- | --- | --- |
| `zip.open` | `open(path: str) -> Result[Reader, Error]` | Opens a file-backed zip archive without reading payloads into memory. |
| `zip.open_bytes` | `open_bytes(data: list[uint8]) -> Result[Reader, Error]` | Opens a zip archive from an in-memory byte buffer. |
| `zip.create` | `create(path: str) -> Result[Writer, Error]` | Creates a streaming zip writer backed by a file. |
| `zip.Method` | `Stored`, `Deflate`, `Other(code: int64)` | Compression method for zip entries. |
| `zip.EntryInfo` | `name: str`, `size: int64`, `compressed_size: int64`, `is_dir: bool`, `is_symlink: bool`, `method: Method` | Central-directory metadata for one entry. |
| `zip.ExtractOptions` | `max_total_bytes: int64 = 268435456`, `max_entries: int64 = 10000`, `max_entry_bytes: int64 = 67108864`, `allow_symlinks: bool = false` | Safety and resource bounds for extraction. |
| `zip.ExtractReport` | `entries: int64`, `files: int64`, `dirs: int64`, `symlinks: int64`, `bytes_written: int64` | Counters returned after extraction succeeds. |
| `zip.Reader` | `entries()`, `list()`, `read_entry(name, max_bytes=67108864)`, `read_entry_string(name, max_bytes=67108864)`, `open_entry(name)`, `extract_all(target_dir, options=None)`, `close()`, `__drop__()` | Random-access streaming zip reader. |
| `zip.EntryReader` | `read_chunk(max_bytes=65536)`, `read_all(max_bytes=67108864)`, `close()`, `__drop__()` | Streaming reader for one zip entry. |
| `zip.Writer` | `add_bytes(name, data, method=Method.Deflate)`, `add_file(archive_name, source_path, method=Method.Deflate)`, `add_dir(name)`, `finish()`, `close()`, `__drop__()` | Streaming zip writer. |

### `tar` Module

| Symbol | Signature / Fields | Role |
| --- | --- | --- |
| `tar.open` | `open(path: str) -> Result[Reader, Error]` | Opens a streaming uncompressed tar file. |
| `tar.open_gz` | `open_gz(path: str) -> Result[Reader, Error]` | Opens a streaming gzip-compressed tar file. |
| `tar.open_bytes` | `open_bytes(data: list[uint8]) -> Result[Reader, Error]` | Opens a streaming tar reader over bytes. |
| `tar.open_gz_bytes` | `open_gz_bytes(data: list[uint8]) -> Result[Reader, Error]` | Opens a streaming gzip-compressed tar reader over bytes. |
| `tar.create` | `create(path: str) -> Result[Writer, Error]` | Creates a streaming uncompressed tar file. |
| `tar.create_gz` | `create_gz(path: str, level: int64 = 6) -> Result[Writer, Error]` | Creates a streaming gzip-compressed tar file. |
| `tar.EntryInfo` | `path: str`, `size: int64`, `is_dir: bool`, `is_symlink: bool`, `link_target: str` | Summary metadata for one tar entry. |
| `tar.Entry` | Fields `path`, `size`, `is_dir`, `is_symlink`, `link_target`; methods `read_chunk(max_bytes=65536)`, `read_all(max_bytes=67108864)`, `read_string(max_bytes=67108864)`, `close()`, `__drop__()` | Streaming reader for the current tar entry. |
| `tar.ExtractOptions` | Same fields and defaults as `zip.ExtractOptions` | Safety and resource bounds for extraction. |
| `tar.ExtractReport` | Same fields as `zip.ExtractReport` | Counters returned after extraction succeeds. |
| `tar.Reader` | `next_entry()`, `entries()`, `list()`, `extract_all(target_dir, options=None)`, `close()`, `__drop__()` | Sequential streaming tar reader. |
| `tar.Writer` | `add_bytes(name, data)`, `add_file(archive_name, source_path)`, `add_dir(name)`, `finish()`, `close()`, `__drop__()` | Streaming tar writer. |

### Error Model

Both `zip.Error` and `tar.Error` share the same variants so callers handle both
formats with one pattern:

| Variant | Cause |
| --- | --- |
| `Io(message: str)` | Filesystem or stream I/O failure. |
| `InvalidArchive(message: str)` | Malformed, truncated, or corrupt archive data, or invalid UTF-8 in `read_entry_string` / `read_string`. |
| `NotFound(name: str)` | Requested entry does not exist in the archive. |
| `UnsafePath(path: str)` | Entry path escapes the target folder or hits an existing symlink component. |
| `UnsafeLink(path: str, target: str)` | Symlink or hardlink is disallowed or points outside the target folder. |
| `TooLarge(limit_bytes: int64)` | Entry size or total extracted bytes exceed the configured cap. |
| `TooManyEntries(limit_entries: int64)` | Entry count exceeds `max_entries`. |
| `Unsupported(message: str)` | Unsupported compression method, encryption, or special file entry type. |
| `Closed` | Operation on a closed, finished, or superseded handle. |

Invalid non-positive chunk sizes or negative byte/entry limits are programming
errors and trap with `AU4001`.

## Streaming Architecture

- **Opaque handle table**: `crates/aura-runtime/src/archive_host.rs` stores
  active reader, entry, and writer states in a thread-safe handle table keyed by
  monotonic `int64` handles. Aura classes hold only the private handle ID and
  implement both explicit `close(mut self)` and deterministic `__drop__(mut self)`.
  `close` is idempotent.
- **File-backed zip reading**: `zip.open(path)` opens one `std::fs::File`
  wrapped in a shared positioned reader (`Arc<Mutex<File>>`) and parses only the
  central directory. `open_entry(name)` creates an independent `EntryReader`
  positioned at the entry's `data_start` with `compressed_size` bounds, a
  streaming `DeflateDecoder` (for `Method.Deflate`) or direct slice reader (for
  `Method.Stored`), and a streaming CRC-32 plus byte-count verifier checked at
  EOF. No entry payload is loaded into memory unless the caller calls
  `read_entry` or `read_all`.
- **File-backed zip writing**: `zip.create(path)` wraps a `BufWriter<File>` in
  `zip::ZipWriter`. `add_file` streams the source file in 64 KiB chunks through
  the compressor directly to disk. `finish()` writes the central directory and
  flushes the file.
- **Streaming tar reading**: `tar.Reader` owns a `Box<dyn Read + Send>` backed
  by `BufReader<File>`, `MultiGzDecoder<BufReader<File>>`, `Cursor<Vec<u8>>`, or
  `MultiGzDecoder<Cursor<Vec<u8>>>`. It reads 512-byte headers with `tar::Header`,
  resolves GNU long name/link and PAX extended headers (capped at 1 MiB per
  metadata entry), and exposes each entry payload through a bounded streaming
  `tar.Entry`. Calling `next_entry()` skips any unread payload and alignment
  padding in constant memory and invalidates the previous `tar.Entry` handle.
- **Streaming tar writing**: `tar.Writer` owns a `tar::Builder` over either
  `BufWriter<File>` or `GzEncoder<BufWriter<File>>`. `add_file` streams from the
  source file directly into the tar stream. `finish()` writes the two 512-byte
  zero trailer blocks, finishes the gzip footer when compressed, and flushes.

## Extraction Security And Limits

Both `zip.Reader.extract_all` and `tar.Reader.extract_all` enforce the same
rules:

1. **Path validation**: Reject any entry path containing a NUL byte, a leading
   `/` or `\`, a Windows drive prefix (`C:...`), a UNC prefix (`\\...`), or any
   `..` component, with `Error.UnsafePath`. Treat `/` and `\` identically as
   separators on every platform. Skip a `.` directory entry that names the
   target root itself.
2. **Symlink and hardlink rules**: When `allow_symlinks` is `false` (the
   default), reject every symlink and hardlink entry with `Error.UnsafeLink`.
   When `allow_symlinks` is `true`, reject any link target that is empty,
   contains NUL, is absolute, has a Windows drive prefix, or lexically escapes
   the target folder from the link's parent directory.
3. **No symlink traversal on disk**: Walk every ancestor directory component
   inside `target_dir` one step at a time with `symlink_metadata`, refusing any
   existing symlink component with `Error.UnsafePath`. Reject overwriting an
   existing symlink at the leaf path, and open output files with `O_NOFOLLOW` on
   Unix.
4. **Streaming size and entry caps**: Check `report.entries < options.max_entries`
   before each entry (`Error.TooManyEntries`). Count actual decompressed bytes
   on every 64 KiB read before writing to disk. Stop immediately on exceeding
   `options.max_entry_bytes` or `options.max_total_bytes`, delete the partial
   output file, and return `Error.TooLarge`.
5. **Special entry types**: Reject device nodes, FIFOs, and other unsupported
   entry types with `Error.Unsupported`.

## What Is Left Out

- Encrypted or password-protected zip archives (`ZipCrypto`, AES).
- Zip compression methods other than `Stored` and `Deflate` (`bzip2`, `zstd`,
  `lzma`, `deflate64`).
- In-place modification or appending to an existing zip or tar archive.
- Restoring Unix ownership (`uid`/`gid`), setuid/setgid bits, ACLs, or extended
  attributes (`xattr`).
- Streaming `zip.Writer` to an in-memory buffer or arbitrary `io` sink (writers
  currently target filesystem paths).
- Multi-volume or split zip archives and GNU sparse tar files.
