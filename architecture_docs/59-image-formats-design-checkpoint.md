# Image Formats (GIF, WebP, And BMP): Design Checkpoint

Status: **Accepted 2026-12-02 as ADR-0194.**

The `image` module currently reads and writes PNG, JPEG, and Netpbm. This checkpoint settles how the module adds GIF decoding (static and animated), static WebP decoding (lossy and lossless), and BMP reading and writing without adding C dependencies or bloating programs that do not import `image`.

## Starting Point

- `crates/aura-compiler/std/image.au` defines `Error`, `Format`, `Filter`, `Info`, `Image`, and the public functions.
- `crates/aura-runtime/src/image_codec.rs` implements sniffing, header inspection, decoding, encoding, and pixel transforms.
- `crates/aura-runtime/src/image_host.rs` bridges the `image::__aura_*` host builtins for the MIR interpreter and the direct native backend.
- `image.decode` and `image.read` cap images at `DEFAULT_MAX_PIXELS = 268_435_456` pixels. `image.decode_up_to` accepts a caller limit from `1` to `MAX_PIXEL_LIMIT = 536_870_911`.
- Native binary hygiene (`benchmarks/native_binaries/contents.json`) verifies that executables that do not import `image` link none of the image codecs.

## A. Public API Additions

### Format Variants

Extend `image.Format` with three variants:

- `Format.Gif` (internal code `3`)
- `Format.Webp` (internal code `4`)
- `Format.Bmp` (internal code `5`)

`image.format_of(file_path)` recognizes `.gif`, `.webp`, and `.bmp` in any letter case in addition to PNG, JPEG, and Netpbm extensions.

`image.info(data)` detects GIF (`GIF87a` or `GIF89a`), WebP (`RIFF....WEBP`), and BMP (`BM`) from magic bytes and reads `(format, width, height, channels)` from headers without decoding pixels.

`image.decode(data)`, `image.decode_up_to(data, max_pixels)`, and `image.read(file_path)` decode GIF, WebP, and BMP in addition to PNG, JPEG, and Netpbm:

- **GIF**: Decodes the first frame composited onto the logical screen canvas as 4-channel RGBA.
- **WebP**: Decodes static lossy (VP8) and lossless (VP8L) images, including extended WebP (`VP8X`) with alpha (`ALPH`), as 3-channel RGB or 4-channel RGBA.
- **BMP**: Decodes 1-bit, 4-bit, and 8-bit indexed palette BMPs as 3-channel RGB, 24-bit BGR as 3-channel RGB, 32-bit BGRX (`BI_RGB` or `BI_BITFIELDS` with zero alpha mask) as 3-channel RGB, and 32-bit BGRA (`BI_BITFIELDS` or `BI_ALPHABITFIELDS` with non-zero alpha mask) as 4-channel RGBA.

### Animated GIF API

Add `image.Frame` and three functions to `std/image.au`:

```text
public class Frame:
    public image: Image
    public delay_ms: int64
```

- `image.decode_gif_frames(data: list[uint8]) -> Result[list[Frame], Error]`
- `image.decode_gif_frames_up_to(data: list[uint8], max_pixels: int64, max_frames: int64 = 1024) -> Result[list[Frame], Error]`
- `image.read_gif_frames(file_path: str) -> Result[list[Frame], Error]`

Each returned `Frame` holds a composited logical-screen RGBA image and the frame delay in milliseconds (GIF delay in centiseconds multiplied by `10`). Compositing handles sub-frame `left` and `top` offsets, clipping to the logical screen, palette transparency, and GIF89a disposal methods: `Keep`/`Any`, `Background` (clears the frame rectangle to transparent black), and `Previous` (restores the canvas to its state before the frame was drawn).

One new host builtin `image::__aura_decode_gif_frames(data, max_pixels, max_frames)` backs animated GIF decoding. It returns `(status, width, height, channels, delays, frames, message)` so the runtime stays decoupled from `std/image.au` class layouts and follows the existing `image::__aura_*` calling convention.

### BMP Encoding API

- `image.encode_bmp(picture: Image) -> Result[list[uint8], Error]`
- `image.encode(picture, Format.Bmp)` calls `encode_bmp(picture)`
- `image.write("out.bmp", picture)` and `image.write_as(path, picture, Format.Bmp)` write BMP files

Channel mapping for `encode_bmp`:

- 1 channel (gray) expands each sample `g` to RGB `(g, g, g)` and writes a standard bottom-up 24-bit BGR `BITMAPINFOHEADER` (40-byte DIB header, `BI_RGB`) file.
- 3 channels (RGB) writes a standard bottom-up 24-bit BGR `BITMAPINFOHEADER` file.
- 2 channels (gray and alpha) expands `(g, a)` to RGBA `(g, g, g, a)` and writes a bottom-up 32-bit BGRA `BITMAPV4HEADER` (108-byte DIB header, `BI_BITFIELDS`, masks `R=0x00FF0000`, `G=0x0000FF00`, `B=0x000000FF`, `A=0xFF000000`, `LCS_sRGB`) file.
- 4 channels (RGBA) writes the same 32-bit BGRA `BITMAPV4HEADER` file.

Using `BITMAPV4HEADER` with explicit `BI_BITFIELDS` masks for 32-bit output guarantees that `image.info`, `image.decode`, Pillow, Windows, and web browsers all detect the alpha channel unambiguously without heuristics.

Calling `encode`, `write`, or `write_as` with `Format.Gif` or `Format.Webp` returns `image.Error.Unsupported` with a clear message.

## B. Pure Rust Codec Choices

- **GIF**: `gif` (`0.14.2`, MIT OR Apache-2.0, `default-features = false, features = ["std", "raii_no_panic"]`). Pure Rust with only `weezl` as a dependency; disabling `color_quant` avoids pulling in unused quantization code.
- **WebP**: `image-webp` (`0.2.5`, MIT OR Apache-2.0). Pure Rust decoder supporting both lossy VP8 and lossless VP8L, plus `VP8X` + `ALPH` alpha chunks. Only depends on `byteorder-lite` and `quick-error`.
- **BMP**: Hand-written pure Rust module `crates/aura-runtime/src/bmp_codec.rs`. BMP parsing and writing are small, have zero external dependencies, and allow exact validation of header versions, masks, palettes, row strides, and overflow edge cases.

All three choices add zero C code and zero system library dependencies.

## C. Dimension, Memory, And Frame Caps

- **Pre-allocation dimension checks**: GIF, WebP, and BMP decoders read dimensions from headers and check `width > 0`, `height > 0`, and `width * height <= limit_pixels` before allocating pixel buffers.
- **Runtime allocation checks**: Every decoded buffer checks `builtin_limit::fits` and allocates with `try_filled` / `try_with_capacity` so allocation failure never aborts.
- **Third-party decoder guards**: Both `gif` and `image-webp` run inside `guarded(...)` (`catch_unwind`) so any unexpected panic on malformed input turns into `Error.InvalidData`. Both decoders receive bounded memory limits.
- **Animated GIF total budget**: `decode_gif_frames_up_to(data, max_pixels, max_frames)` checks:
  1. `max_pixels` in `1..=MAX_PIXEL_LIMIT` (`AU4001` trap otherwise).
  2. `max_frames` in `1..=MAX_GIF_FRAMES` (`65_536`; `AU4001` trap otherwise).
  3. Per-frame `width * height <= max_pixels` before decoding frame 1.
  4. Cumulative decoded pixels across all frames `width * height * frame_count <= max_pixels` before allocating each frame, returning `Error.TooLarge(limit_pixels=max_pixels)` when exceeded.
  5. Frame count `<= max_frames`, returning `Error.Unsupported` when a GIF has more frames than `max_frames`.
- **BMP overflow and truncation guards**: Rejects `raw_width <= 0`, `raw_height == 0`, `raw_height == i32::MIN` (signed negation overflow), invalid `planes != 1`, unsupported DIB header sizes, invalid bitfield masks (zero, overlapping, or non-contiguous), palette sizes exceeding `1 << bpp`, palette or pixel offsets past EOF, and out-of-range palette indices.

## D. Error Cases

- Empty input, truncated headers or pixel streams, corrupt LZW/VP8/VP8L bitstreams, zero dimensions, zero-frame GIFs, and invalid BMP headers/offsets/palettes return `Error.InvalidData`.
- Unrecognized magic bytes, encoding to `Format.Gif` or `Format.Webp`, animated WebP, unsupported BMP bit depths (such as 16-bit), compressed BMPs (RLE4, RLE8, JPEG, PNG), OS/2 BMP headers (`BITMAPCOREHEADER`), and GIFs exceeding `max_frames` return `Error.Unsupported`.
- Images exceeding `max_pixels` (single frame or cumulative animated GIF pixel budget) return `Error.TooLarge(limit_pixels)`.
- Invalid caller arguments (`max_pixels` or `max_frames` out of range, mismatched `Image.pixels` length) trap with `AU4001`.

## E. What Is Left Out

- **GIF and WebP encoding**: Read-only in this release. `encode`, `write`, and `write_as` return `Error.Unsupported`.
- **Animated WebP**: `decode` and `decode_up_to` return `Error.Unsupported` for animated WebP files. Only static WebP (VP8, VP8L, VP8X+ALPH) is decoded.
- **BMP edge cases**: 16-bit RGB555/RGB565 BMPs, RLE4/RLE8/JPEG/PNG compressed BMPs, OS/2 `BITMAPCOREHEADER` (12-byte) and `OS22XBITMAPHEADER` (64-byte) files, and embedded ICC color profiles are not decoded and return `Error.Unsupported`.
- **GIF loop count and background color metadata**: `Frame` exposes the composited image and `delay_ms`; NETSCAPE loop counts and comment extensions are not returned.
- **TIFF and AVIF**: Remain outside the `image` module.
