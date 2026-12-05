# ADR-0194: GIF, WebP, And BMP Support In The `image` Module

- Status: Accepted
- Date: 2026-12-02
- Builds on: ADR-0114

## Context

ADR-0114 added the `image` module with PNG, JPEG, and Netpbm support. Real applications also encounter GIF images (including animations), WebP images from the web (both lossy VP8 and lossless VP8L), and uncompressed BMP files from desktop tools and test pipelines. Users had no built-in way to inspect or decode these formats or write BMP output without external tools or FFI.

## Decision

### Formats And Public Surface

Extend `image.Format` with `Gif`, `Webp`, and `Bmp`.

- `image.info(data)` detects GIF (`GIF87a` / `GIF89a`), WebP (`RIFF....WEBP`), and BMP (`BM`) from magic bytes and reads format, width, height, and channel count from the header without decoding pixels.
- `image.decode(data)`, `image.decode_up_to(data, max_pixels)`, and `image.read(file_path)` decode GIF (first composited frame as 4-channel RGBA), static WebP (lossy VP8 and lossless VP8L as 3-channel RGB or 4-channel RGBA), and BMP (1-bit, 4-bit, 8-bit palette, 24-bit BGR, 32-bit BGRX as 3-channel RGB, and 32-bit BGRA with explicit alpha mask as 4-channel RGBA).
- `image.Frame` holds `public image: Image` and `public delay_ms: int64`. `image.decode_gif_frames`, `image.decode_gif_frames_up_to`, and `image.read_gif_frames` decode and composite all frames of a GIF animation onto the logical screen canvas, honoring frame offsets, transparency, and GIF89a disposal methods (`Keep`/`Any`, `Background`, `Previous`).
- `image.encode_bmp(picture)` and `image.encode(picture, Format.Bmp)` write standard bottom-up 24-bit BGR BMPs (`BITMAPINFOHEADER`) for 1- and 3-channel images, and bottom-up 32-bit BGRA BMPs (`BITMAPV4HEADER` with `BI_BITFIELDS` RGBA masks) for 2- and 4-channel images.
- `image.format_of(file_path)` recognizes `.gif`, `.webp`, and `.bmp` case-insensitively. Writing or encoding as `Format.Gif` or `Format.Webp` returns `image.Error.Unsupported`.

### Pure Rust Codecs

- Use `gif` (`0.14.2`, MIT OR Apache-2.0) with `default-features = false, features = ["std", "raii_no_panic"]` for GIF decoding.
- Use `image-webp` (`0.2.5`, MIT OR Apache-2.0) for lossy VP8 and lossless VP8L static WebP decoding.
- Implement BMP reading and writing directly in `crates/aura-runtime/src/bmp_codec.rs` with no external dependencies.

All codecs are pure Rust with no C toolchain or system library requirements.

### Resource Bounds And Untrusted Input

- Header dimensions are validated and checked against `max_pixels` before allocating pixel buffers.
- Animated GIF decoding enforces both a frame cap (`max_frames`, default `1024`, maximum `65_536`) and a cumulative pixel cap across all frames (`width * height * frame_count <= max_pixels`, default `268_435_456`). Exceeding the pixel cap returns `Error.TooLarge(limit_pixels)`. Exceeding `max_frames` returns `Error.Unsupported`.
- BMP parsing checks `raw_width > 0`, `raw_height != 0`, `raw_height != i32::MIN`, valid DIB headers, non-overlapping contiguous bitfield masks, palette bounds, and `pixel_offset + row_stride * height <= data.len()` before allocating.
- Third-party decoders run inside `catch_unwind` guards with bounded memory limits so malformed data always becomes `image.Error` and never traps.

### Binary Size Isolation

All new codec code is reachable only through `image::__aura_*` host builtins, including the new `image::__aura_decode_gif_frames`. Programs that do not import `image` link none of `gif`, `image_webp`, `bmp_codec`, or `image_codec`.

## Consequences

- Programs can read GIF, animated GIF, static lossy/lossless WebP, and common BMP files, and write 24-bit/32-bit BMP files, on both the MIR interpreter and the direct native backend with identical results.
- `aura-runtime` adds pure Rust crates `gif`, `weezl`, `image-webp`, `byteorder-lite`, and `quick-error`, all MIT or Apache-2.0 licensed.
- GIF encoding, WebP encoding, animated WebP decoding, 16-bit/RLE/OS2 BMP variants, and GIF loop-count metadata remain out of scope and fail cleanly with `Error.Unsupported`.

## Alternatives Considered

- **Adding the full `image` crate.** Rejected for the same reason as ADR-0114: it brings unneeded formats and heavier dependency trees.
- **Using `BITMAPINFOHEADER` (`BI_RGB`) for 32-bit BMP writes.** Rejected because standard 32-bit `BI_RGB` has no alpha mask, causing Pillow and GDI readers to treat the fourth byte as unused padding (`BGRX`) and lose alpha on round-trip. `BITMAPV4HEADER` with `BI_BITFIELDS` declares the alpha mask explicitly.
- **Requiring a separate per-frame pixel cap in addition to total pixels.** Enforcing `width * height * frame_count <= max_pixels` enforces both single-frame and whole-animation memory bounds through the single `max_pixels` parameter already familiar from `decode_up_to`.
