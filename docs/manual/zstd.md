# Zstandard Module

Use `zstd` to compress byte lists or stream `.zst` files. Set `max_bytes`
to the largest decoded input your program accepts.

```aura
import zstd

def main():
    frame = zstd.compress(b"hello", level=3)
    match zstd.decompress(frame, max_bytes=5):
        case Result.Ok(data):
            print(data == b"hello")
        case Result.Err(error):
            print(error)
```

The program prints `true`. A limit of 4 returns
`zstd.Error.OutputTooLarge(limit_bytes=4)`.

## Buffers

| Function | Result |
| --- | --- |
| `compress(data: list[uint8], level: int64 = 3)` | A fresh byte list holding one complete Zstandard frame. |
| `decompress(data: list[uint8], max_bytes: int64 = 268435456)` | `Result[list[uint8], Error]` with the concatenated data of all frames. |

Levels range from 1 to 19. Higher levels usually spend more time and
memory to produce a smaller frame. Even an empty byte list produces
a nonempty frame. The largest buffer limit is 2147483647 bytes.

## Files

Use `create` to open a file for writing. It replaces any existing contents.
Call `finish` after the last write and check its result. Dropping or closing
a writer without finishing can leave an incomplete frame.

Use `open` to read a file. Read until `None` to check the final frame.
An error can follow chunks that the reader already returned.

| Call | Result |
| --- | --- |
| `create(path: str, level: int64 = 3)` | `Result[Writer, Error]` |
| `Writer.write(mut self, data: list[uint8])` | `Result[None, Error]` |
| `Writer.finish(mut self)` | `Result[None, Error]` |
| `open(path: str, max_bytes: int64 = 268435456)` | `Result[Reader, Error]` |
| `Reader.read_chunk(mut self, max_bytes: int64 = 65536)` | `Result[list[uint8] \| None, Error]` |
| `Reader.close(mut self)`, `Writer.close(mut self)` | `None`. Closing twice is safe. |

The limit on `open` applies to the entire decoded stream. The limit on
`read_chunk` applies to one call and ranges from 1 to 67108864 bytes.
A read can return fewer bytes than requested.

For [tar archives](/manual/archives), use `tar.create_zst`, `tar.open_zst`
or `tar.open_zst_bytes`. To run the file examples below, set
`AURA_ARCHIVES_WORK_DIR` to an empty directory. The program writes
`message.zst` and `messages.tar.zst` there.

<<< ../../examples/archives/zstd_streams.au{aura}

## Limits And Errors

The default decoded limit is 256 MiB. Concatenating frames does not
reset it. The decoder accepts a window of at most 128 MiB, the amount
of prior output a frame can refer to. Dictionaries are unsupported.

| Error | Action |
| --- | --- |
| `InvalidData(message: str)` | Check for incomplete frames, trailing data, a bad checksum, a dictionary or an oversized window. |
| `OutputTooLarge(limit_bytes: int64)` | Reject the input or choose a higher limit after checking the expected size. |
| `Io(message: str)` | Check the file path, permissions and available space. |
| `Closed` | Open a new handle. |

An invalid level, negative byte limit or out-of-range buffer or chunk
limit fails the argument contract with `AU4009`. Choose a value in the
ranges above.
