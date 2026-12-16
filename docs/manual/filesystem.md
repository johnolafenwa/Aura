# Filesystem Module

The `fs` module provides one-shot helpers for common file operations. It also provides `fs.File`, an owned resource for handle-based work.

```aura
import fs
import io
```

Every filesystem API returns `Result[..., io.Error]`, except `fs.exists(...)`, which returns a plain `bool`.

## One-Shot Functions

| API | Signature | Contract |
| --- | --- | --- |
| `fs.exists` | `exists(path: str) -> bool` | Returns `true` when `path` exists. Any error becomes `false`. |
| `fs.read_to_string` | `read_to_string(path: str) -> Result[str, io.Error]` | Reads a UTF-8 file into a `str`. Reads are capped at 256 MiB. |
| `fs.read_bytes` | `read_bytes(path: str) -> Result[list[uint8], io.Error]` | Reads a file as raw bytes. Reads are capped at 256 MiB. |
| `fs.write_string` | `write_string(path: str, text: str) -> Result[None, io.Error]` | Creates or replaces `path` with `text`. |
| `fs.write_bytes` | `write_bytes(path: str, bytes: list[uint8]) -> Result[None, io.Error]` | Creates or replaces `path` with raw bytes. An empty byte vector is allowed. |
| `fs.append_string` | `append_string(path: str, text: str) -> Result[None, io.Error]` | Creates or opens `path` and appends `text`. |
| `fs.append_bytes` | `append_bytes(path: str, bytes: list[uint8]) -> Result[None, io.Error]` | Creates or opens `path` and appends bytes. |
| `fs.create_dir` | `create_dir(path: str) -> Result[None, io.Error]` | Creates one directory. The parent directories must already exist. |
| `fs.create_dir_all` | `create_dir_all(path: str) -> Result[None, io.Error]` | Creates `path` and every missing parent directory. Succeeds if `path` already exists as a directory. |
| `fs.read_dir` | `read_dir(path: str) -> Result[list[str], io.Error]` | Returns the names of the directory's immediate entries, sorted. A name that is not valid UTF-8 is converted lossily. |
| `fs.remove_file` | `remove_file(path: str) -> Result[None, io.Error]` | Removes a file. |
| `fs.remove_dir` | `remove_dir(path: str) -> Result[None, io.Error]` | Removes one empty directory. |
| `fs.remove_dir_all` | `remove_dir_all(path: str) -> Result[None, io.Error]` | Removes a directory tree without following symlinks. |
| `fs.rename` | `rename(source: str, target: str) -> Result[None, io.Error]` | Renames or moves `source` to `target`. An existing file at `target` is replaced. |
| `fs.truncate` | `truncate(path: str, size: int64) -> Result[None, io.Error]` | Sets the length of an existing file to `size` bytes. Rejects `size < 0` with `io.Error.InvalidInput`. |
| `fs.copy_file` | `copy_file(source: str, target: str) -> Result[int64, io.Error]` | Copies one file and returns the copied byte count. Follows a symlink at `source` and replaces an existing file at `target`. |
| `fs.copy_dir` | `copy_dir(source: str, target: str, follow_symlinks: bool = false) -> Result[None, io.Error]` | Copies directory `source` to `target` recursively. Rejects copying a directory into itself or a descendant with `io.Error.InvalidInput`. |
| `fs.walk` | `walk(root: str, follow_symlinks: bool = false, max_depth: int64 = -1) -> Result[list[WalkEntry], io.Error]` | Walks descendants of `root` in deterministic sorted pre-order. |
| `fs.metadata` | `metadata(path: str) -> Result[Metadata, io.Error]` | Reads entry metadata, following symlinks. |
| `fs.symlink_metadata` | `symlink_metadata(path: str) -> Result[Metadata, io.Error]` | Reads entry metadata without following symlinks. |
| `fs.permissions` | `permissions(path: str) -> Result[Permissions, io.Error]` | Reads permissions for `path`, following symlinks. |
| `fs.set_permissions` | `set_permissions(path: str, perms: Permissions) -> Result[None, io.Error]` | Updates permissions for `path`, following symlinks. |
| `fs.open` | `open(path: str) -> Result[fs.File, io.Error]` | Opens a file for reading. |
| `fs.create` | `create(path: str) -> Result[fs.File, io.Error]` | Creates or truncates a file for writing. |
| `fs.append` | `append(path: str) -> Result[fs.File, io.Error]` | Opens a file for appending. Creates it if needed. |
| `fs.mmap_read` | `mmap_read(path: str) -> Result[fs.Mmap, io.Error]` | Maps an existing file read-only into memory. |
| `fs.mmap_write` | `mmap_write(path: str) -> Result[fs.MmapMut, io.Error]` | Maps an existing file read-write into memory. |
| `fs.watch` | `watch(path: str, recursive: bool = false, capacity: int64 = 65536) -> Result[fs.Watcher, io.Error]` | Starts watching `path` for filesystem changes. |

The 256 MiB read cap is part of the API contract. It also applies to `fs.File.read_all()`, `fs.File.read_bytes()`, `fs.Mmap.to_bytes()`, `fs.Mmap.read_slice()`, `fs.MmapMut.to_bytes()`, and `fs.MmapMut.read_slice()`. To process a larger file, or to keep memory flat on any file, open it and read it in pieces with `read_lines`, `read_line`, or `read_chunk` (see [Reading A File In Pieces](#reading-a-file-in-pieces)).

## fs.File

`fs.File` is an owned resource. Use `with` for deterministic cleanup:

```aura fragment
def show_file() -> Result[None, io.Error]:
    with file = try fs.open("data.txt"):
        text = try file.read_all()
        print(text)
    return Result.Ok(None)
```

| API | Signature | Contract |
| --- | --- | --- |
| `read_all` | `read_all() -> Result[str, io.Error]` | Reads the remaining contents as strict UTF-8 text. Capped at 256 MiB. |
| `read_bytes` | `read_bytes() -> Result[list[uint8], io.Error]` | Reads the remaining contents as raw bytes. Capped at 256 MiB. |
| `read_line` | `read_line() -> Result[str \| None, io.Error]` | Reads the next line as strict UTF-8 text, without its LF or CRLF. `None` at the end of the file. |
| `read_lines` | `read_lines(max_lines: int64) -> Result[list[str], io.Error]` | Reads the next `max_lines` lines, or the fewer that remain. An empty list at the end of the file. |
| `read_chunk` | `read_chunk(max_bytes: int64) -> Result[list[uint8] \| None, io.Error]` | Reads the next `max_bytes` bytes, or the fewer that remain. `None` at the end of the file. |
| `write_all` | `write_all(text: str) -> Result[None, io.Error]` | Writes all of `text` to the file. The bytes may wait in the handle's write buffer. |
| `write_bytes` | `write_bytes(bytes: list[uint8]) -> Result[None, io.Error]` | Writes all the raw bytes to the file. The bytes may wait in the handle's write buffer. |
| `flush` | `flush() -> Result[None, io.Error]` | Hands buffered writes to the operating system. |
| `sync` | `sync() -> Result[None, io.Error]` | Flushes buffered writes, then waits until the file's data and metadata reach storage. This is `fsync`. |
| `seek` | `seek(offset: int64) -> Result[int64, io.Error]` | Moves the position to `offset` bytes from the start and returns it. A negative offset returns `io.Error.InvalidInput`. |
| `seek_relative` | `seek_relative(offset: int64) -> Result[int64, io.Error]` | Moves the position by `offset` bytes from where the program is and returns the new position. |
| `seek_from_end` | `seek_from_end(offset: int64) -> Result[int64, io.Error]` | Moves the position to `offset` bytes from the end (usually zero or negative) and returns the new position. |
| `tell` | `tell() -> Result[int64, io.Error]` | Returns the position in bytes from the start of the file. |
| `truncate` | `truncate(size: int64) -> Result[None, io.Error]` | Sets the file length to `size` bytes, cutting it short or padding it with zero bytes. The position does not move. Needs a handle opened for writing. |
| `close` | `close() -> None` | Flushes buffered writes and closes the handle. Any later use is invalid. |

The position is the one the program sees. Buffered writes reach the operating system before any of these five methods runs, and bytes the handle read ahead for `read_line`, `read_lines` or `read_chunk` do not count: after `read_line` returns the first line, `tell` is the length of that line and its line ending, and `seek_relative` counts from there. A seek drops the bytes read ahead, so the next read starts at the new position. Writing after seeking past the end, or after `truncate` shortens the file under the position, fills the gap with zero bytes.

### Reading A File In Pieces

`read_all` and `read_bytes` return everything that is left in one value. The three methods below return a piece at a time, so a program can work through a file of any size in constant memory:

```aura
import fs
import io

def count(path: str) -> Result[(int64, int64), io.Error]:
    mut lines = 0
    mut words = 0
    with file = try fs.open(path):
        while true:
            batch = try file.read_lines(1024)
            if batch.is_empty():
                break
            for line in batch:
                lines += 1
                words += line.split_whitespace().len()
    return Result.Ok((lines, words))

def main():
    match fs.write_string("notes.txt", "one two\nthree\n"):
        case Result.Ok(_):
            pass
        case Result.Err(error):
            print(error)
    match count("notes.txt"):
        case Result.Ok((lines, words)):
            print(f"{lines} lines, {words} words")
        case Result.Err(error):
            print(error)
```

The program prints `2 lines, 3 words`.

- **Lines.** A line ends at a line feed. The returned text has neither the line feed nor a carriage return right before it, so files with LF and with CRLF endings read the same. The last line needs no line feed. A file that ends with a line feed has no empty line after it, and an empty file has no lines. Each line must be UTF-8. A line that is not returns `io.Error.InvalidData`, the line is skipped, and the next read continues after it. A line longer than 64 MiB returns `io.Error.InvalidData` as well.
- **`read_lines`** returns exactly `max_lines` lines until the file runs out, then the remaining lines, then an empty list. When a line in the middle of a batch is not UTF-8, the call returns the lines before it, and the next call reports the bad line on its own. `max_lines` must be from 1 to 1,048,576. Any other count returns `io.Error.InvalidInput`.
- **`read_line`** returns one line per call. In a compiled program, `try file.read_line()` hands the line to the program with no `Result` built around it, so a loop that reads a file one line at a time costs no more per line than a `read_lines` loop.
- **`read_chunk`** returns exactly `max_bytes` bytes until the file runs out, then the bytes that remain, then `None`. It does no decoding. `max_bytes` must be from 1 to 268,435,456 (256 MiB). Any other count returns `io.Error.InvalidInput`.

The handle reads ahead and serves lines and chunks from that buffer. On Linux, a line read takes bytes the operating system already holds in memory on the calling thread, 64 KiB at a time. A read that would have to wait for a disk goes to the blocking pool, as it does on every other host, and asks for 64 KiB at first and up to 1 MiB at a time once a file is being read from start to end. All five read methods share one position, so a program can read a header with `read_line` and the rest with `read_chunk` or `read_all`. The end of the file is not remembered. After `None` or an empty list, a later call returns data that another program has appended since.

### Write Buffering

A handle from `fs.create` or `fs.append` buffers its writes, as Python's files and Rust's `BufWriter` do. Writes collect in a 64 KiB buffer, and the handle hands them to the operating system in one call when the buffer would overflow. A single write of 64 KiB or more goes to the operating system at once, after the bytes buffered before it. Writing a file in many small pieces therefore costs about as much as writing it in one piece.

The program itself never sees a buffered write go missing. Before any other filesystem operation, the program hands every handle's buffered writes to the operating system. That covers each one-shot function, `fs.open`, `fs.create`, `fs.append`, and a read through any handle. It does the same before it starts a process, so a child process sees the file as written. When a second handle opens a file that another handle still writes, neither handle buffers from then on, so writes through the two reach the file in the order the program made them.

A handle's buffer is also flushed when:

- the program calls `flush()`, `sync()`, or `close()` on it,
- a `with` block that owns it ends, in any way, since its exit calls `close()`,
- the last reference to it goes away, for example when the task that owns it ends,
- the program exits, including after a trap.

Until then, another program reading the file may not see the buffered bytes. Call `flush()` when one needs them.

A failed write to the operating system is reported by the call that flushed it: a later `write_all` or `write_bytes`, or `flush()` or `sync()`. The bytes in that flush are dropped and are not written again. `close()` and the automatic flushes have no result to report a failure in, so a program that must know a write succeeded calls `flush()` or `sync()` before it closes the handle. A handle from `fs.open` is read-only and does not buffer: a write to it fails at once.

## Text And Bytes

Use the text helpers when you know the file is UTF-8:

```aura fragment
def read_config() -> Result[str, io.Error]:
    text = try fs.read_to_string("config.txt")
    return Result.Ok(text)
```

Use the byte helpers for binary data or an unknown encoding:

```aura fragment
def read_image_size() -> Result[int64, io.Error]:
    bytes = try fs.read_bytes("image.bin")
    return Result.Ok(bytes.len())
```

`fs.File` has the same split between text and byte methods.

Every text read decodes UTF-8 strictly and returns `io.Error.InvalidData` for invalid input. A read over 256 MiB also returns `InvalidData`.

File writes are not transactional. After cancellation or a host failure, do not assume that no bytes were written.

To validate raw bytes as UTF-8, encode them as canonical hex or base64, or hash them, see [Bytes, Text Codecs, And SHA-256](/manual/bytes). Those conversions do not change the filesystem API's typed `io.Error` boundary.

## Example: Append A Line

```aura
import fs
import io

def append_line(path: str, line: str) -> Result[None, io.Error]:
    with file = try fs.append(path):
        try file.write_all(line)
        try file.write_all("\n")
        try file.flush()
    return Result.Ok(None)
```

## Example: Read A File In Pieces

This program counts lines in batches, reads a header line and then the rest of the file, and copies a file in 16-byte chunks:

<<< ../../examples/io/read_lines.au{aura}

It prints `4 lines, 9 words`, `the quick brown fox`, `24`, `3`, and `true`.

## Example: Replace A File Atomically

Write the new contents to a temporary file, call `sync()`, and rename it over the target. A reader then sees either the old file or the new one, never a partial write.

<<< ../../examples/io/atomic_save.au{aura}

`fs.rename` is atomic when `source` and `target` are on the same filesystem. Across filesystems it fails with an `io.Error`. To make the rename itself survive a power loss, the host must also sync the parent directory. Aura has no directory sync call.

## Metadata And Permissions

`fs.metadata` inspects an entry after following symlinks. `fs.symlink_metadata` inspects the entry itself without following symlinks. Both return an `fs.Metadata` value.

`fs.FileKind` classifies an entry as `File`, `Directory`, `Symlink`, or `Other`.

| Field | Type | Contract |
| --- | --- | --- |
| `size` | `int64` | Byte length of the entry. Returns `io.Error.InvalidData` if the host size exceeds `int64`. |
| `kind` | `fs.FileKind` | Classification of the entry. |
| `is_file` | `bool` | `true` when `kind` is `FileKind.File`. |
| `is_dir` | `bool` | `true` when `kind` is `FileKind.Directory`. |
| `is_symlink` | `bool` | `true` when `kind` is `FileKind.Symlink`. |
| `readonly` | `bool` | Host read-only flag. |
| `mode` | `int64 \| None` | Unix POSIX mode bits masked to `0o7777`. Always `None` on Windows. |
| `modified_unix_ms` | `int64 \| None` | Last modification time in milliseconds from the Unix epoch, or `None` when unavailable. |
| `accessed_unix_ms` | `int64 \| None` | Last access time in milliseconds from the Unix epoch, or `None` when unavailable. |
| `created_unix_ms` | `int64 \| None` | Creation time in milliseconds from the Unix epoch, or `None` when unavailable. |

Timestamps before the Unix epoch are negative `int64` values.

`fs.permissions` reads permissions for a path after following symlinks. `fs.set_permissions` updates them. `fs.Permissions` carries `readonly: bool` and `mode: int64 | None`, with constructors `fs.Permissions.from_readonly(readonly: bool)` and `fs.Permissions.from_mode(mode: int64)`.

- **Unix.** `fs.permissions` populates `mode` with the POSIX permission bits masked to `0o7777`. When `perms.mode` is present, `fs.set_permissions` validates `0 <= mode <= 0o7777` and applies those mode bits directly. When `perms.mode` is `None`, it reads the existing permissions and updates only the read-only write bits.
- **Windows.** POSIX mode bits are not supported on Windows. `fs.permissions` always returns `mode = None` and reads the Windows read-only attribute. When `perms.mode` is present, `fs.set_permissions` still rejects values outside `0..=0o7777` with `io.Error.InvalidInput`, then sets the Windows read-only attribute to `(mode & 0o222) == 0`. When `perms.mode` is `None`, it applies `perms.readonly`.

## Recursive Directory Operations And Walking

`fs.create_dir_all`, `fs.remove_dir`, `fs.remove_dir_all`, `fs.copy_file`, `fs.copy_dir`, and `fs.walk` operate on directory trees with explicit symlink rules.

- **`fs.remove_dir_all`** inspects the root and every child without following symlinks. If the target path or any descendant is a symlink, Aura removes only the symlink and leaves the symlink target untouched.
- **`fs.copy_dir`** refuses copying a directory onto itself or into any of its own descendants with `io.Error.InvalidInput`. When `follow_symlinks` is `false`, symlinks are recreated at the destination without traversing their targets. When `follow_symlinks` is `true`, symlink targets are copied as regular files or directories, and ancestor directory cycles fail with `io.Error.InvalidInput`.
- **`fs.walk`** returns descendants of `root` as `list[fs.WalkEntry]` in deterministic pre-order sorted by entry name. Immediate children of `root` have `depth == 1`. Pass `max_depth = -1` for unlimited depth or `max_depth = 0` to validate `root` and return an empty list. Any `max_depth < -1` returns `io.Error.InvalidInput`. When `follow_symlinks` is `false`, symlinks appear with `kind = FileKind.Symlink` and `is_symlink = true` without descent. When `follow_symlinks` is `true`, symlinks to directories are traversed with cycle detection that fails with `io.Error.InvalidInput`.

Each `fs.WalkEntry` carries `path: str`, `name: str`, `depth: int64`, `kind: fs.FileKind`, and `is_symlink: bool`.

## Memory-Mapped Files

`fs.mmap_read` opens a read-only `fs.Mmap` handle. `fs.mmap_write` opens a read-write `fs.MmapMut` handle. Both are non-copy owned resources. Use `with` or call `close()` to unmap the region at a point you choose. A mapping the program drops without closing is unmapped when its last owner goes out of scope, and an `fs.Watcher` stops the same way.

| API | Signature | Contract |
| --- | --- | --- |
| `len` | `len() -> int64` | Mapped byte length, or `0` after `close()`. |
| `is_empty` | `is_empty() -> bool` | `true` when `len() == 0`. |
| `get` | `get(index: int64) -> uint8` | Reads one byte. Traps with `AU4005` when closed or `AU4001` when out of bounds. |
| `read_slice` | `read_slice(start: int64, end: int64) -> Result[list[uint8], io.Error]` | Copies `[start, end)` into a `list[uint8]`. Capped at 256 MiB. |
| `to_bytes` | `to_bytes() -> Result[list[uint8], io.Error]` | Copies all mapped bytes into a `list[uint8]`. Capped at 256 MiB. |
| `set` | `set(index: int64, value: uint8) -> Result[None, io.Error]` | Writes one byte on `MmapMut`. Rejects bad indices with `io.Error.InvalidInput`. |
| `write_slice` | `write_slice(offset: int64, bytes: list[uint8]) -> Result[None, io.Error]` | Writes `bytes` starting at `offset` on `MmapMut`. |
| `flush` | `flush() -> Result[None, io.Error]` | Flushes modified pages on `MmapMut` to the operating system. |
| `close` | `close() -> None` | Unmaps the region immediately. Calling `close()` more than once is a no-op. The checker rejects it while a view of the mapping is live. |

Mapping an empty file verifies that the file can be opened and stores an empty state with `len() == 0` without issuing an OS zero-length map call. After `close()`, fallible methods return `io.Error.Closed`.

### Zero-Copy Byte Views

`view part = map[start:end]` lends the mapped bytes of an `fs.Mmap` or `fs.MmapMut` as a `Span[uint8]` without copying them. The view reads the mapped pages in place, so it has no 256 MiB cap and a view of a gigabyte file costs no more memory than the pages the program touches. Every `Span[T]` operation works on it, and the slice rules are the same as for a list: omitted endpoints, negative endpoints, nested views such as `view inner = part[1:]`, and `AU4003` for an invalid range when the view is created. See [Span[T]](/manual/collections#span-t).

A `Span[uint8]` parameter takes a mapping directly: `checksum(map[0:512])` lends that range for the call, and `checksum(map)` lends the whole mapping.

```aura
import fs
import io


def checksum(part: Span[uint8]) -> int64:
    mut sum = 0
    for byte in part:
        sum = (sum * 31 + (byte as int64)) % 1000000007
    return sum


def run(path: str) -> Result[None, io.Error]:
    with map = try fs.mmap_read(path):
        view header = map[0:4]
        print(header.to_list())
        print(checksum(map))
    return Result.Ok(None)
```

A view holds a shared loan of the mapping, so the checker keeps the mapping open and unchanged while the view is live:

- `close()`, `set`, `write_slice`, `flush`, and moving the handle report `AU3002` until the view's last use.
- A view of a mapping is always shared. `view mut part = map[a:b]` and passing a mapping to a `mut Span[uint8]` parameter report `AU3004`. Write a `fs.MmapMut` through `set` or `write_slice` once its views end.
- A function cannot return a view of a mapping (`AU2003`). Take a `Span[uint8]` parameter instead.
- Creating a view of a closed mapping traps with `AU4005`.

Values copied out of a view, such as `part.to_list()` or `part[1:3]` in value position, are independent `list[uint8]` values. A view's bytes keep the operating-system mapping alive until the view ends, and `close()` after that unmaps the file at once.

Operating-system memory mappings share pages with the underlying file. If another process truncates or concurrently mutates the mapped file while the mapping is open, the host can deliver a bus fault or expose external writes. Coordinate external access before mapping a file.

## File Watching

`fs.watch(path, recursive=false, capacity=65536)` queues up to 65,536 events by default.
Use a positive `capacity` or the call returns `io.Error.InvalidInput`.
Use `with` or call `close()` to stop watching.

Rescan the directory when you receive `Overflow`. Keep the watcher open
during the scan and continue reading afterwards. This program refreshes
its directory listing after a gap.

```aura fragment
with watcher = try fs.watch(root.clone(), capacity=1024):
    while true:
        match try watcher.next_event():
            case fs.WatchEvent as event:
                match event.kind:
                    case fs.WatchEventKind.Overflow:
                        print(f"Dropped events: {event.dropped}")
                        names = try fs.read_dir(root.clone())
                        print(names)
                    case _:
                        print(event.paths)
            case None:
                break
```

For a recursive watch, rescan with `fs.walk`. Changes can arrive during
the scan. Check each path's current state before updating a mirror.

Each `fs.WatchEvent` holds `kind: fs.WatchEventKind`, `paths: list[str]`,
and `dropped: int64`. For `Create`, `Modify`, `Remove`, `Rename`, and
`Other`, `dropped` is zero.

When the queue fills, each new event replaces the oldest entry. The next
read returns one `Overflow` with empty paths and the number of entries
lost. Later reads return the retained events in order. If the operating
system requests a rescan without a count, `Overflow` has `dropped == 0`.

| API | Signature | Contract |
| --- | --- | --- |
| `next_event` | `next_event(timeout: Duration \| None = None) -> Result[fs.WatchEvent \| None, io.Error]` | Waits for the next event, or returns `None` when `timeout` elapses. Rejects negative timeouts with `io.Error.InvalidInput`. |
| `try_next_event` | `try_next_event() -> Result[fs.WatchEvent \| None, io.Error]` | Returns the next queued event without waiting, or `None` when the queue is empty. |
| `close` | `close() -> None` | Stops the watcher and wakes any caller blocked in `next_event`. |

`next_event` offloads waiting to the blocking I/O pool when other Aura tasks are active and checks task cancellation while waiting. A `TaskGroup` can run a watcher alongside worker tasks and cancel the wait cleanly.

## Example: Metadata, Walking, Memory Maps, And Watching

This program truncates a file, toggles permissions, copies and walks a directory tree, edits a file through `MmapMut`, and watches a directory from a `TaskGroup`:

<<< ../../examples/io/file_operations.au{aura}

## Error Handling

Filesystem errors are `io.Error` values. Match the variants when the program has a different policy for each case:

```aura fragment
match fs.read_to_string("config.txt"):
    case Result.Ok(text):
        print(text)
    case Result.Err(io.Error.NotFound):
        print("using defaults")
    case Result.Err(error):
        print(error)
```

## Grammar

The filesystem module adds no grammar. Programs use ordinary imports, calls, member calls, `Result`, `try`, `match`, and `with`. A `with name = expression:` binding follows the general resource-scope grammar. It calls the resource's `close()` operation on every scope exit.

Paths are `str` values. There is no path literal and no separate path type. Text and byte operations have different function names. No encoding annotation turns a byte operation into a text operation.

## Typing Rules

The signatures in the tables on this page are normative.

- Every operation except `fs.exists`, `Mmap.len`, `Mmap.is_empty`, `Mmap.get`, `MmapMut.len`, `MmapMut.is_empty`, `MmapMut.get`, and `close` returns `Result`. The failure type is `io.Error`.
- Text reads produce `str`. Binary reads produce `list[uint8]`.
- `fs.File`, `fs.Mmap`, `fs.MmapMut`, and `fs.Watcher` are non-copy resource types.

`fs.File.write_all`, `write_bytes`, `flush`, `sync`, `seek`, `seek_relative`, `seek_from_end`, `truncate`, and `close` need a mutable receiver place. `read_all`, `read_bytes`, `read_line`, `read_lines`, `read_chunk`, and `tell` work through a shared receiver, even though the host file cursor advances. `MmapMut.set`, `MmapMut.write_slice`, `MmapMut.flush`, `Watcher.next_event`, `Watcher.try_next_event`, and every `close` method also require a mutable receiver place.

The ordinary static rules check a method called on the wrong type, a wrong argument type, and an ignored `Result` where a `try` expression needs one.

## Runtime Semantics

Each one-shot operation performs the host filesystem action in the table:

- `write_string` and `write_bytes` create or replace a file.
- The append operations create the file when it is absent and otherwise append to it.
- `create_dir` creates only one directory. `create_dir_all` creates missing parents as well.
- `read_dir` returns the sorted names of immediate entries.
- `rename` replaces an existing target file in one host operation.
- `truncate` resizes an existing file in place.
- `fs.exists` turns any metadata error into `false` by design.

Text is strict UTF-8. Invalid text and reads over 256 MiB return `io.Error.InvalidData`. Byte reads keep the bytes as they are.

A file handle keeps an operating-system cursor. Each read sees and advances the same position. Writes and appends reach the operating system when the handle flushes its write buffer (see [Write Buffering](#write-buffering)), in the order they were made, and are not transactional. Ordinary host failures return the closest `io.Error` variant.

## Ownership And Evaluation Order

Call arguments are evaluated left to right. The filesystem API shares path, text, and byte-list arguments for the duration of the operation and does not keep them. A successful read returns a fresh owned value.

`fs.File`, `fs.Mmap`, `fs.MmapMut`, and `fs.Watcher` are non-copy. Assigning one or passing it by ownership moves the handle. The checker rejects any later use of the moved binding.

`with` owns the bound resource for its lexical scope. It closes the resource exactly once, whether the scope exits normally or by early return, loop transfer, or error propagation. Cleanup runs after the body and does not undo host I/O that already finished.

The shared read methods use interior host state for the file cursor. The mutating methods need a mutable receiver binding. A binding from a bare `match` is shared, so write `match own` or `match mut` before calling them.

## Diagnostics

| Code | Cause |
| --- | --- |
| `AU2001` | Unknown filesystem member. |
| `AU2002` | Wrong type. |
| `AU2004` | Invalid argument binding. |
| `AU3001` | Use of a file, mapping, or watcher handle after it moved. |
| `AU3002` | Conflicting borrows. |
| `AU3003` | A mutating handle method called through an immutable place. |
| `AU2999` | Any other static rejection. |

Filesystem failures on this page are typed outcomes, not language traps. They return `Result.Err(io.Error)`. Handle these through `Result`: missing files, permission failures, invalid UTF-8, closed handles, and the 256 MiB cap.

A compiler or runtime invariant failure outside that typed boundary uses the general categories in [Diagnostics](/manual/diagnostics). These include `AU4001` for an out-of-bounds `Mmap.get` index and `AU4005` for an uncaught resource or I/O trap such as `Mmap.get` on a closed mapping.

## Backend Support

The MIR runtime and the direct native backend implement the whole API on this page. MIR is the compiler's mid-level intermediate representation. Both backends must match on strict UTF-8 decoding, the read cap, sorted directory results, error variants, owned-resource behavior, and cleanup.

Host filesystem results can differ by operating system and environment. Those differences never let a backend change the Aura return type, drop a successful byte value, or replace a typed `io.Error` with a backend-specific value.

## Limits And Implementation-Defined Behavior

Each one-shot read, each whole-file read on `fs.File`, and each `read_slice` or `to_bytes` read on `fs.Mmap` or `fs.MmapMut` is capped at 256 MiB. A zero-copy view of a mapping has no cap. One `read_chunk` call returns at most 256 MiB, one `read_lines` call at most 1,048,576 lines, and one line is at most 64 MiB.

These features are not implemented:

- mutable `Span[uint8]` views over `fs.MmapMut`
- transactional writes
- a one-call atomic replace helper. Use `sync()` and `fs.rename` as shown above.
- a directory sync call

The host decides paths, permissions, case sensitivity, separators, and symlink traversal.

`fs.read_dir` returns an error if opening the directory or reading any entry fails; it never returns a partial list. Non-Unicode entry names are converted lossily. Partial writes and other visible side effects can remain after a host failure or task cancellation.

## Status

Aura implements the one-shot functions, `fs.File` methods, metadata and permission APIs, recursive directory operations, `fs.walk`, `fs.Mmap` and `fs.MmapMut` with zero-copy `Span[uint8]` views, `fs.Watcher`, typed errors, deterministic cleanup through `with` and `close()`, cleanup of `Mmap`, `MmapMut` and `Watcher` handles the program drops without closing, and the limits on this page. The fixed 256 MiB whole-read limit is an accepted design decision.

Mutable `Span[uint8]` views over `fs.MmapMut` are not implemented. Write through `set` and `write_slice`.

Design records: [ADR-0018: Fixed resource read limits](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0018-fixed-resource-read-limits.md), [ADR-0073: Streaming reads, gzip, and HMAC](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0073-streaming-reads-gzip-and-hmac.md), [ADR-0193: Extended file operations](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0193-extended-file-operations.md), and [ADR-0240: Zero-copy views of mapped files](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0240-zero-copy-mapped-file-views.md).
