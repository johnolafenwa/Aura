//! Pure Rust BMP decoding and encoding for the `image` module.
//!
//! Reads 1-bit, 4-bit, and 8-bit palette BMPs, 24-bit BGR, 32-bit BGRX
//! (`BI_RGB` or `BI_BITFIELDS` without alpha), and 32-bit BGRA (`BI_BITFIELDS`
//! or `BI_ALPHABITFIELDS` with an alpha mask), in both bottom-up and top-down
//! row orders. Writes 24-bit BGR (`BITMAPINFOHEADER`) for 1- and 3-channel
//! images, and 32-bit BGRA (`BITMAPV4HEADER` with `BI_BITFIELDS`) for 2- and
//! 4-channel images.

use crate::image_codec::{
    checked_pixels, invalid, out_of_memory, try_filled, try_with_capacity, unsupported, ImageError,
    Pixels,
};

const FILE_HEADER_SIZE: usize = 14;
const BITMAPINFOHEADER_SIZE: usize = 40;
const BITMAPV2INFOHEADER_SIZE: usize = 52;
const BITMAPV3INFOHEADER_SIZE: usize = 56;
const BITMAPV4HEADER_SIZE: usize = 108;
const BITMAPV5HEADER_SIZE: usize = 124;

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const BI_ALPHABITFIELDS: u32 = 6;

const LCS_SRGB: u32 = 0x7352_4742; // "BGRs" in little-endian

/// Parsed and validated BMP header metadata.
pub(crate) struct BmpHeader {
    pub width: usize,
    pub height: usize,
    pub channels: usize,
    bpp: u16,
    top_down: bool,
    pixel_offset: usize,
    palette: Option<(usize, usize)>,
    masks: Option<[u32; 4]>,
}

#[inline]
fn u16_le(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

#[inline]
fn u32_le(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

#[inline]
fn i32_le(data: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// Returns true when `mask` is a single non-empty contiguous run of 1-bits.
fn is_contiguous_mask(mask: u32) -> bool {
    if mask == 0 {
        return false;
    }
    let shifted = mask >> mask.trailing_zeros();
    (shifted.wrapping_add(1) & shifted) == 0
}

fn extract_masked(pixel: u32, mask: u32) -> u8 {
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    let value = (pixel & mask) >> shift;
    if max_val == 255 {
        value as u8
    } else {
        ((u64::from(value) * 255 + u64::from(max_val) / 2) / u64::from(max_val)) as u8
    }
}

/// Parses a BMP header without decoding any pixels.
pub(crate) fn parse_bmp_header(data: &[u8]) -> Result<BmpHeader, ImageError> {
    if data.len() < FILE_HEADER_SIZE + 4 || &data[0..2] != b"BM" {
        return Err(invalid("invalid BMP: header is truncated"));
    }
    let pixel_offset = u32_le(data, 10) as usize;
    let dib_size = u32_le(data, 14) as usize;
    match dib_size {
        BITMAPINFOHEADER_SIZE
        | BITMAPV2INFOHEADER_SIZE
        | BITMAPV3INFOHEADER_SIZE
        | BITMAPV4HEADER_SIZE
        | BITMAPV5HEADER_SIZE => {}
        12 | 64 => {
            return Err(unsupported(format!(
                "unsupported BMP header size {dib_size}: OS/2 BMP files are not supported"
            )));
        }
        size if size < BITMAPINFOHEADER_SIZE => {
            return Err(invalid(format!("invalid BMP header size {size}")));
        }
        size => {
            return Err(unsupported(format!("unsupported BMP header size {size}")));
        }
    }
    let dib_end = FILE_HEADER_SIZE + dib_size;
    if dib_end > data.len() {
        return Err(invalid("invalid BMP: header is truncated"));
    }

    let raw_width = i32_le(data, 18);
    let raw_height = i32_le(data, 22);
    if raw_width < 0 {
        return Err(invalid("invalid BMP: width must be positive"));
    }
    if raw_height == i32::MIN {
        return Err(invalid("invalid BMP: height overflows 32-bit integer"));
    }
    if raw_width == 0 || raw_height == 0 {
        return Err(invalid("the image has no pixels"));
    }
    let width = raw_width as usize;
    let top_down = raw_height < 0;
    let height = raw_height.unsigned_abs() as usize;

    let planes = u16_le(data, 26);
    if planes != 1 {
        return Err(invalid(format!(
            "invalid BMP: color planes must be 1, found {planes}"
        )));
    }
    let bpp = u16_le(data, 28);
    match bpp {
        0 => return Err(invalid("invalid BMP: bit depth is zero")),
        1 | 4 | 8 | 24 | 32 => {}
        other => {
            return Err(unsupported(format!(
                "unsupported BMP bit depth {other}: supported bit depths are 1, 4, 8, 24, and 32"
            )));
        }
    }
    let compression = u32_le(data, 30);
    match compression {
        BI_RGB => {}
        BI_BITFIELDS => {
            if bpp != 32 {
                return Err(invalid("invalid BMP: BI_BITFIELDS requires 32-bit pixels"));
            }
        }
        BI_ALPHABITFIELDS => {
            if bpp != 32 || dib_size == BITMAPV2INFOHEADER_SIZE {
                return Err(invalid(
                    "invalid BMP: BI_ALPHABITFIELDS requires 32-bit pixels and a compatible header",
                ));
            }
        }
        other => {
            return Err(unsupported(format!(
                "unsupported BMP compression method {other}"
            )));
        }
    }

    let colors_used = u32_le(data, 46) as usize;
    let (header_end, channels, palette, masks) = match bpp {
        1 | 4 | 8 => {
            let max_entries = 1usize << bpp;
            let entries = if colors_used == 0 {
                max_entries
            } else {
                colors_used
            };
            if entries > max_entries {
                return Err(invalid(format!(
                    "invalid BMP: palette has {entries} entries, maximum for {bpp}-bit is {max_entries}"
                )));
            }
            let end = dib_end + entries * 4;
            if end > data.len() {
                return Err(invalid("invalid BMP: palette is truncated"));
            }
            (end, 3, Some((dib_end, entries)), None)
        }
        24 => (dib_end, 3, None, None),
        _ => {
            if compression == BI_RGB {
                (dib_end, 3, None, None)
            } else {
                let has_alpha_slot =
                    compression == BI_ALPHABITFIELDS || dib_size >= BITMAPV3INFOHEADER_SIZE;
                let masks_end = if has_alpha_slot { 70 } else { 66 };
                let end = dib_end.max(masks_end);
                if end > data.len() {
                    return Err(invalid("invalid BMP: bitfield masks are truncated"));
                }
                let r = u32_le(data, 54);
                let g = u32_le(data, 58);
                let b = u32_le(data, 62);
                let a = if has_alpha_slot { u32_le(data, 66) } else { 0 };
                if !is_contiguous_mask(r)
                    || !is_contiguous_mask(g)
                    || !is_contiguous_mask(b)
                    || (a != 0 && !is_contiguous_mask(a))
                    || (r & g) != 0
                    || (r & b) != 0
                    || (g & b) != 0
                    || (a & (r | g | b)) != 0
                {
                    return Err(invalid("invalid BMP: bitfield masks are invalid"));
                }
                let channels = if a != 0 { 4 } else { 3 };
                (end, channels, None, Some([r, g, b, a]))
            }
        }
    };

    if pixel_offset < header_end || pixel_offset > data.len() {
        return Err(invalid("invalid BMP: pixel data offset is out of range"));
    }

    Ok(BmpHeader {
        width,
        height,
        channels,
        bpp,
        top_down,
        pixel_offset,
        palette,
        masks,
    })
}

/// Decodes a BMP image, enforcing `limit_pixels` before allocating pixel buffers.
pub(crate) fn decode_bmp(data: &[u8], limit_pixels: usize) -> Result<Pixels, ImageError> {
    let header = parse_bmp_header(data)?;
    let pixels = checked_pixels(header.width, header.height, limit_pixels)?;
    let row_stride = header
        .width
        .checked_mul(usize::from(header.bpp))
        .and_then(|bits| bits.checked_add(31))
        .map(|bits| (bits / 32) * 4)
        .ok_or(ImageError::TooLarge { limit_pixels })?;
    let needed = row_stride
        .checked_mul(header.height)
        .ok_or(ImageError::TooLarge { limit_pixels })?;
    let Some(body) = header
        .pixel_offset
        .checked_add(needed)
        .and_then(|end| data.get(header.pixel_offset..end))
    else {
        return Err(invalid("invalid BMP: the data ends before the pixels"));
    };

    let samples = pixels
        .checked_mul(header.channels)
        .ok_or_else(out_of_memory)?;
    if !crate::builtin_limit::fits(samples as u64) {
        return Err(ImageError::TooLarge { limit_pixels });
    }
    let mut output = try_filled::<u8>(samples)?;
    let dst_row_bytes = header.width * header.channels;

    for row_index in 0..header.height {
        let src_row = &body[row_index * row_stride..(row_index + 1) * row_stride];
        let dst_y = if header.top_down {
            row_index
        } else {
            header.height - 1 - row_index
        };
        let dst_row = &mut output[dst_y * dst_row_bytes..(dst_y + 1) * dst_row_bytes];

        match header.bpp {
            1 | 4 | 8 => {
                let (pal_start, pal_entries) = header.palette.expect("indexed BMP has palette");
                let pal = &data[pal_start..pal_start + pal_entries * 4];
                for x in 0..header.width {
                    let index = match header.bpp {
                        1 => usize::from((src_row[x / 8] >> (7 - (x % 8))) & 1),
                        4 => {
                            let byte = src_row[x / 2];
                            usize::from(if x % 2 == 0 { byte >> 4 } else { byte & 0x0f })
                        }
                        _ => usize::from(src_row[x]),
                    };
                    if index >= pal_entries {
                        return Err(invalid("invalid BMP: a pixel index is outside the palette"));
                    }
                    let entry = &pal[index * 4..index * 4 + 3];
                    let dst = &mut dst_row[x * 3..x * 3 + 3];
                    dst[0] = entry[2];
                    dst[1] = entry[1];
                    dst[2] = entry[0];
                }
            }
            24 => {
                for (src, dst) in src_row[..header.width * 3]
                    .chunks_exact(3)
                    .zip(dst_row.chunks_exact_mut(3))
                {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                }
            }
            _ => {
                if let Some([r_mask, g_mask, b_mask, a_mask]) = header.masks {
                    for (src, dst) in src_row[..header.width * 4]
                        .chunks_exact(4)
                        .zip(dst_row.chunks_exact_mut(header.channels))
                    {
                        let word = u32::from_le_bytes([src[0], src[1], src[2], src[3]]);
                        dst[0] = extract_masked(word, r_mask);
                        dst[1] = extract_masked(word, g_mask);
                        dst[2] = extract_masked(word, b_mask);
                        if a_mask != 0 {
                            dst[3] = extract_masked(word, a_mask);
                        }
                    }
                } else {
                    for (src, dst) in src_row[..header.width * 4]
                        .chunks_exact(4)
                        .zip(dst_row.chunks_exact_mut(3))
                    {
                        dst[0] = src[2];
                        dst[1] = src[1];
                        dst[2] = src[0];
                    }
                }
            }
        }
    }

    Ok(Pixels {
        width: header.width,
        height: header.height,
        channels: header.channels,
        data: output,
    })
}

fn bmp_too_large() -> ImageError {
    unsupported("the image is too large for BMP")
}

/// Encodes pixels as a standard bottom-up BMP file.
///
/// 1-channel gray and 3-channel RGB write 24-bit BGR with `BITMAPINFOHEADER`.
/// 2-channel gray+alpha and 4-channel RGBA write 32-bit BGRA with
/// `BITMAPV4HEADER` and explicit `BI_BITFIELDS` RGBA masks.
pub fn encode_bmp(
    width: usize,
    height: usize,
    channels: usize,
    data: &[u8],
) -> Result<Vec<u8>, ImageError> {
    let (bmp_width, bmp_height) = match (i32::try_from(width), i32::try_from(height)) {
        (Ok(w), Ok(h)) if w > 0 && h > 0 => (w, h),
        _ => return Err(bmp_too_large()),
    };
    let has_alpha = channels == 2 || channels == 4;
    let dib_size: usize = if has_alpha {
        BITMAPV4HEADER_SIZE
    } else {
        BITMAPINFOHEADER_SIZE
    };
    let bpp: u16 = if has_alpha { 32 } else { 24 };
    let pixel_offset = FILE_HEADER_SIZE + dib_size;
    let Some(row_stride) = width
        .checked_mul(usize::from(bpp / 8))
        .and_then(|bytes| bytes.checked_add(3))
        .map(|bytes| bytes & !3)
    else {
        return Err(bmp_too_large());
    };
    let Some(pixel_bytes) = row_stride.checked_mul(height) else {
        return Err(bmp_too_large());
    };
    let Some(file_size) = pixel_offset
        .checked_add(pixel_bytes)
        .and_then(|total| u32::try_from(total).ok())
    else {
        return Err(bmp_too_large());
    };

    let mut output = try_with_capacity::<u8>(file_size as usize)?;
    // BITMAPFILEHEADER (14 bytes)
    output.extend_from_slice(b"BM");
    output.extend_from_slice(&file_size.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&(pixel_offset as u32).to_le_bytes());

    // DIB header (40 bytes for 24-bit, 108 bytes for 32-bit V4)
    output.extend_from_slice(&(dib_size as u32).to_le_bytes());
    output.extend_from_slice(&bmp_width.to_le_bytes());
    output.extend_from_slice(&bmp_height.to_le_bytes());
    output.extend_from_slice(&1u16.to_le_bytes());
    output.extend_from_slice(&bpp.to_le_bytes());
    output.extend_from_slice(&(if has_alpha { BI_BITFIELDS } else { BI_RGB }).to_le_bytes());
    output.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    output.extend_from_slice(&0i32.to_le_bytes());
    output.extend_from_slice(&0i32.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    if has_alpha {
        output.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // R mask
        output.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // G mask
        output.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // B mask
        output.extend_from_slice(&0xFF00_0000u32.to_le_bytes()); // A mask
        output.extend_from_slice(&LCS_SRGB.to_le_bytes());
        output.resize(pixel_offset, 0);
    }

    let src_row_bytes = width * channels;
    let row_pad = row_stride - width * usize::from(bpp / 8);
    for y in (0..height).rev() {
        let row = &data[y * src_row_bytes..(y + 1) * src_row_bytes];
        match channels {
            1 => {
                for &g in row {
                    output.extend_from_slice(&[g, g, g]);
                }
            }
            2 => {
                for px in row.chunks_exact(2) {
                    output.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
            }
            3 => {
                for px in row.chunks_exact(3) {
                    output.extend_from_slice(&[px[2], px[1], px[0]]);
                }
            }
            _ => {
                for px in row.chunks_exact(4) {
                    output.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                }
            }
        }
        output.resize(output.len() + row_pad, 0);
    }
    Ok(output)
}
