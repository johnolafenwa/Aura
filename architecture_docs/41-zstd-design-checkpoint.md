# Checkpoint 41: Zstandard Compression

## Interface

`zstd.compress(data, level=3)` returns a nonempty byte list.
`zstd.decompress(data, max_bytes=268435456)` returns a result.
`zstd.open(path, max_bytes)` streams a file through `Reader.read_chunk`.
`zstd.create(path, level)` streams chunks through `Writer.write`.
Call `finish` to complete the frame. Both handles support `close` and drop.

`tar.create_zst`, `tar.open_zst` and `tar.open_zst_bytes` share the same codec.
The decoded limit includes tar headers, padding and trailers. The existing
extraction limits still apply to the files.

## Error Cases

Levels range from 1 to 19. Byte limits are nonnegative. A whole buffer
fits in 2147483647 bytes. A read requests 1 byte to 64 MiB.
Contracts check these arguments. Invalid frames, excess output, I/O errors
and closed handles have distinct errors. A reader counts all concatenated
frames against one limit. It reads one extra byte to detect excess output.
The decoder limits the window to 128 MiB even for a short input.
The tar reader reports frame and stream limit errors as invalid archives.

## Scope

Use the Rust `zstd` crate with its bundled library. Dictionaries, parallel
encoding, long distance matching and seekable frames are outside the API.

## Dependencies And Size

The runtime uses `zstd` 0.14.5 and `zstd-safe` 8.4.0 under BSD-3-Clause.
`zstd-sys` 2.2.0 bundles Zstandard 1.6.0 under BSD-2-Clause and
BSD-3-Clause. Its build uses `jobserver` 0.1.35 under MIT or Apache-2.0.
The vendored build uses the target C compiler and checked-in bindings.
It needs no installed Zstandard headers, system library or dynamic loader.

The `thin` feature builds a 430656-byte static library on Linux x86-64
with GCC. The native entry table uses separate functions and the tar
writer stores its encoder behind a trait object. A plain tar writer
does not reference the concrete Zstandard encoder.

On Linux x86-64 with the debug runtime, `aura build --backend direct`
followed by GNU `strip` produced these executable sizes.

| Expression in `main` | Bytes |
| --- | ---: |
| `print(b"hello".len())` | 2,795,704 |
| `print(zstd.compress(b"hello").len())` | 3,843,480 |

The second executable adds 1,047,776 bytes including the call boundary
and contract checks. Before stripping, `nm -C` showed no Zstandard symbols
in either the first executable or `examples/basics/hello_world.au`.
