# Archive Modules: `zip` And `tar`

The `zip` and `tar` modules read, inspect, create, and extract `.zip`, `.tar`,
`.tar.gz`, and `.tar.zst` archives. Both modules stream file-backed archives in bounded
memory and enforce path, link, entry-count, and decompressed-byte limits during
extraction.

```aura
import tar
import zip
```

## Example

The program below creates a `.zip` archive and a `.tar.gz` archive, streams
entries in chunks, and extracts both into temporary directories under explicit
limits.

<<< ../../examples/archives/pack_and_extract.au{aura}

## `zip` Module

### Opening And Creating Archives

| API | Signature | Result |
| --- | --- | --- |
| `zip.open` | `open(path: str) -> Result[Reader, Error]` | Opens a zip file and parses only its central directory. |
| `zip.open_bytes` | `open_bytes(data: list[uint8]) -> Result[Reader, Error]` | Opens a zip archive from an in-memory byte list. |
| `zip.create` | `create(path: str) -> Result[Writer, Error]` | Creates a streaming zip writer at `path`. |

### `zip.Method`

```text
public enum Method:
    Stored
    Deflate
    Other(code: int64)
```

`Method.Stored` writes raw bytes without compression. `Method.Deflate`
compresses entries with the deflate codec. `Method.Other(code)` reports an
unsupported compression method found when reading an external archive.

### `zip.EntryInfo`

```text
public class EntryInfo:
    public name: str
    public size: int64
    public compressed_size: int64
    public is_dir: bool
    public is_symlink: bool
    public method: Method
```

### `zip.Reader`

| Member | Signature | Result |
| --- | --- | --- |
| `entries` | `entries(self) -> Result[list[EntryInfo], Error]` | Central-directory metadata for every entry. |
| `list` | `list(self) -> Result[list[EntryInfo], Error]` | Alias for `entries()`. |
| `read_entry` | `read_entry(self, name: str, max_bytes: int64 = 67108864) -> Result[list[uint8], Error]` | Decompressed bytes of `name`, capped at `max_bytes`. |
| `read_entry_string` | `read_entry_string(self, name: str, max_bytes: int64 = 67108864) -> Result[str, Error]` | Strict UTF-8 text of `name`, capped at `max_bytes`. |
| `open_entry` | `open_entry(self, name: str) -> Result[EntryReader, Error]` | Streaming reader for entry `name`. |
| `extract_all` | `extract_all(self, target_dir: str, options: ExtractOptions \| None = None) -> Result[ExtractReport, Error]` | Extracts all entries into `target_dir` under safety limits. |
| `close` | `close(mut self) -> None` | Closes the reader and releases its file handle. |

Dropping a `zip.Reader` runs its `__drop__` hook and closes the file handle
automatically. Calling `close` more than once is a no-op.

### `zip.EntryReader`

| Member | Signature | Result |
| --- | --- | --- |
| `read_chunk` | `read_chunk(mut self, max_bytes: int64 = 65536) -> Result[list[uint8] \| None, Error]` | Next chunk of up to `max_bytes` decompressed bytes, or `None` at end of entry. |
| `read_all` | `read_all(mut self, max_bytes: int64 = 67108864) -> Result[list[uint8], Error]` | Remaining decompressed bytes, capped at `max_bytes`. |
| `close` | `close(mut self) -> None` | Releases the stream handle. |

`EntryReader` verifies the entry's CRC-32 checksum and uncompressed length when
it reaches end of stream and returns `zip.Error.InvalidArchive` on mismatch.

### `zip.Writer`

| Member | Signature | Result |
| --- | --- | --- |
| `add_bytes` | `add_bytes(mut self, name: str, data: list[uint8], method: Method \| None = None) -> Result[None, Error]` | Writes `data` as entry `name`, defaulting to `Method.Deflate`. |
| `add_file` | `add_file(mut self, archive_name: str, source_path: str, method: Method \| None = None) -> Result[None, Error]` | Streams `source_path` in 64 KiB chunks into `archive_name`, defaulting to `Method.Deflate`. |
| `add_dir` | `add_dir(mut self, name: str) -> Result[None, Error]` | Adds a directory entry. |
| `finish` | `finish(mut self) -> Result[None, Error]` | Writes the central directory, flushes the file, and closes the writer. |
| `close` | `close(mut self) -> None` | Closes the writer without writing a central directory if not finished. |

Always call `finish()` before dropping a writer so the archive ends with a
valid central directory.

## `tar` Module

### Opening And Creating Archives

| API | Signature | Result |
| --- | --- | --- |
| `tar.open` | `open(path: str) -> Result[Reader, Error]` | Opens an uncompressed tar file for sequential streaming reads. |
| `tar.open_gz` | `open_gz(path: str) -> Result[Reader, Error]` | Opens a gzip-compressed tar file for sequential streaming reads. |
| `tar.open_bytes` | `open_bytes(data: list[uint8]) -> Result[Reader, Error]` | Opens an uncompressed tar archive from bytes. |
| `tar.open_gz_bytes` | `open_gz_bytes(data: list[uint8]) -> Result[Reader, Error]` | Opens a gzip-compressed tar archive from bytes. |
| `tar.create` | `create(path: str) -> Result[Writer, Error]` | Creates a streaming uncompressed tar writer at `path`. |
| `tar.open_zst` | `open_zst(path: str, max_bytes: int64 = 268435456) -> Result[tar.Reader, tar.Error]` | Streams a Zstandard tar file. |
| `tar.open_zst_bytes` | `open_zst_bytes(data: list[uint8], max_bytes: int64 = 268435456) -> Result[tar.Reader, tar.Error]` | Streams a Zstandard tar archive from bytes. |
| `tar.create_zst` | `create_zst(path: str, level: int64 = 3) -> Result[tar.Writer, tar.Error]` | Creates a Zstandard tar writer. |
| `tar.create_gz` | `create_gz(path: str, level: int64 = 6) -> Result[Writer, Error]` | Creates a streaming gzip-compressed tar writer at `path`. |

`level` in `tar.create_gz` runs from `0` to `9`. A value outside that range
traps with `AU4001`.

The [Zstandard](/manual/zstd) reader counts headers, padding and trailers
towards `max_bytes`. Extraction limits apply separately to file data.
Read to the end to check the frame trailer. A malformed frame or excess
decoded data returns `tar.Error.InvalidArchive`. Choose a nonnegative
limit and a level from 1 to 19 to meet the `AU4009` argument checks.

### `tar.EntryInfo` And `tar.Entry`

```text
public class EntryInfo:
    public path: str
    public size: int64
    public is_dir: bool
    public is_symlink: bool
    public link_target: str
```

`tar.Entry` exposes the same five public fields plus streaming read methods:

| Member | Signature | Result |
| --- | --- | --- |
| `read_chunk` | `read_chunk(mut self, max_bytes: int64 = 65536) -> Result[list[uint8] \| None, Error]` | Next chunk of up to `max_bytes` bytes, or `None` at end of entry. |
| `read_all` | `read_all(mut self, max_bytes: int64 = 67108864) -> Result[list[uint8], Error]` | Remaining entry bytes, capped at `max_bytes`. |
| `read_string` | `read_string(mut self, max_bytes: int64 = 67108864) -> Result[str, Error]` | Remaining entry bytes as strict UTF-8 text, capped at `max_bytes`. |
| `close` | `close(mut self) -> None` | Releases this entry handle. |

### `tar.Reader`

| Member | Signature | Result |
| --- | --- | --- |
| `next_entry` | `next_entry(mut self) -> Result[Entry \| None, Error]` | Advances to the next entry, skipping unread bytes of the previous one. |
| `entries` | `entries(mut self) -> Result[list[EntryInfo], Error]` | Consumes the remaining stream and returns metadata for each entry. |
| `list` | `list(mut self) -> Result[list[EntryInfo], Error]` | Alias for `entries()`. |
| `extract_all` | `extract_all(mut self, target_dir: str, options: ExtractOptions \| None = None) -> Result[ExtractReport, Error]` | Extracts remaining entries into `target_dir` under safety limits. |
| `close` | `close(mut self) -> None` | Closes the reader and releases its file handle. |

Calling `next_entry` invalidates the previous `tar.Entry`. Reading from a
superseded entry returns `tar.Error.Closed`.

### `tar.Writer`

| Member | Signature | Result |
| --- | --- | --- |
| `add_bytes` | `add_bytes(mut self, name: str, data: list[uint8]) -> Result[None, Error]` | Writes `data` as entry `name`. |
| `add_file` | `add_file(mut self, archive_name: str, source_path: str) -> Result[None, Error]` | Streams `source_path` into `archive_name`. |
| `add_dir` | `add_dir(mut self, name: str) -> Result[None, Error]` | Adds a directory entry. |
| `finish` | `finish(mut self) -> Result[None, Error]` | Writes the tar trailer, finishes compression, and closes the writer. |
| `close` | `close(mut self) -> None` | Closes the writer handle. |

## Extraction Safety And Limits

Both `zip.ExtractOptions` and `tar.ExtractOptions` use the same fields and
defaults:

| Field | Type | Default | Meaning |
| --- | --- | --- | --- |
| `max_total_bytes` | `int64` | `268435456` | Maximum total decompressed bytes written across all entries, 256 MiB. |
| `max_entries` | `int64` | `10000` | Maximum number of entries extracted. |
| `max_entry_bytes` | `int64` | `67108864` | Maximum decompressed bytes written for one entry, 64 MiB. |
| `allow_symlinks` | `bool` | `false` | Whether to allow safe relative symlinks and hardlinks inside `target_dir`. |

Both `zip.ExtractReport` and `tar.ExtractReport` return five `int64` counters:
`entries`, `files`, `dirs`, `symlinks`, and `bytes_written`.

`extract_all` enforces five rules on every archive:

- **Path containment**: The extractor rejects empty names, NUL bytes, leading
  `/` or `\`, Windows drive prefixes such as `C:`, UNC prefixes such as
  `\\server\share`, and any `..` component with `Error.UnsafePath`. Both `/`
  and `\` act as separators on every platform.
- **Symlink and hardlink policy**: When `allow_symlinks` is `false`, every
  symlink or hardlink entry fails with `Error.UnsafeLink`. When
  `allow_symlinks` is `true`, any link whose target is empty, contains NUL, is
  absolute, has a Windows drive prefix, or climbs above `target_dir` fails with
  `Error.UnsafeLink`.
- **Paths on disk.** With links enabled, extraction follows only symlinks
  created during this call. It checks each destination and tar hard link
  source inside `target_dir`, following at most 40 links per path. A path
  through a pre-existing symlink fails with `Error.UnsafePath`. A refused
  link target returns `Error.UnsafeLink`. Both errors name the archive entry.
  Use a private directory that other processes cannot change during extraction.
- **Streaming decompression caps**: The extractor counts actual decompressed
  bytes as each 64 KiB chunk arrives. When an entry exceeds `max_entry_bytes`
  or cumulative output exceeds `max_total_bytes`, extraction stops immediately,
  removes the partial file, and returns `Error.TooLarge`. When the entry count
  would exceed `max_entries`, extraction returns `Error.TooManyEntries`.
- **Special files**: Device nodes, FIFOs, and other unsupported entry types
  fail with `Error.Unsupported`.

```aura
import zip

def inspect_untrusted(data: list[uint8], target: str) -> Result[int64, zip.Error]:
    reader = try zip.open_bytes(data)
    opts = zip.ExtractOptions(
        max_total_bytes=1048576,
        max_entries=100,
        max_entry_bytes=262144,
        allow_symlinks=false,
    )
    report = try reader.extract_all(target, options=opts)
    return Result.Ok(report.bytes_written)

def main():
    _ = inspect_untrusted
```

## Error Model

Both `zip.Error` and `tar.Error` define the same variants:

| Variant | Meaning |
| --- | --- |
| `Io(message: str)` | Filesystem or stream I/O failure. |
| `InvalidArchive(message: str)` | Corrupt, truncated, or malformed archive data, checksum mismatch, or invalid UTF-8 text. |
| `NotFound(name: str)` | Entry `name` does not exist in the archive. |
| `UnsafePath(path: str)` | Entry path escapes the target directory or uses a symlink that extraction cannot follow. |
| `UnsafeLink(path: str, target: str)` | Symlink or hardlink is disallowed or points outside the target directory. |
| `TooLarge(limit_bytes: int64)` | Decompressed entry or total extracted output exceeds the byte cap. |
| `TooManyEntries(limit_entries: int64)` | Entry count exceeds `max_entries`. |
| `Unsupported(message: str)` | Unsupported compression method, encrypted entry, or special file entry type. |
| `Closed` | Operation on a closed, finished, or superseded handle. |

For an open reader or entry, pass a nonnegative `max_bytes` to
`read_all`, `read_string`, `read_entry` and `read_entry_string`. A negative
value breaks the contract and traps with `AU4009`. Negative extraction
limits, chunk sizes outside `1..=67108864` and gzip levels outside
`0..=9` trap with `AU4001`.

## Backend Support

The MIR interpreter and the direct native backend share the same runtime
implementation. Programs that do not import `zip` or `tar` do not link the
archive runtime or crates.

## Limits

- Encrypted zip archives and zip codecs other than `Stored` and `Deflate` are
  not implemented and return `Error.Unsupported`.
- In-place modification of an existing archive is not implemented.
- Writers write to filesystem paths rather than in-memory byte buffers.
- POSIX ownership, setuid or setgid bits, ACLs, extended attributes, and GNU
  sparse tar files are not implemented.

Design record: [ADR-0191: Pure-Rust streaming `zip` and `tar` archive modules](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0191-archives-zip-and-tar.md).
