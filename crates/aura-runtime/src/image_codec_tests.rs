use super::*;

const NO_LIMIT: usize = usize::MAX;

/// A fixture written by `scripts/make-image-fixtures.py`, and the pixels
/// Pillow decodes it to.
fn fixture(name: &str) -> (Vec<u8>, Vec<u8>) {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/image/");
    let read = |file: String| {
        std::fs::read(format!("{directory}{file}"))
            .unwrap_or_else(|error| panic!("fixture {file} should read: {error}"))
    };
    (read(name.to_string()), read(format!("{name}.raw")))
}

fn gradient(width: usize, height: usize, channels: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(width * height * channels);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..channels {
                data.push(((x * 7 + y * 13 + channel * 60) % 256) as u8);
            }
        }
    }
    data
}

fn largest_difference(left: &[u8], right: &[u8]) -> u8 {
    assert_eq!(left.len(), right.len());
    left.iter()
        .zip(right)
        .map(|(left, right)| left.abs_diff(*right))
        .max()
        .unwrap_or(0)
}

#[test]
fn png_fixtures_decode_to_the_pixels_pillow_reads() {
    for (name, channels) in [
        ("rgb.png", 3),
        ("rgba_interlaced.png", 4),
        ("gray.png", 1),
        ("gray_alpha.png", 2),
        ("palette.png", 3),
        ("palette_transparent.png", 4),
        ("bilevel.png", 1),
        ("gray16.png", 1),
    ] {
        let (file, expected) = fixture(name);
        let head = header(&file).expect("header reads");
        assert_eq!(
            (head.format, head.width, head.height, head.channels),
            (Format::Png, 16, 12, channels),
            "{name}"
        );
        let pixels = decode(&file, NO_LIMIT).expect("fixture decodes");
        assert_eq!(
            (pixels.width, pixels.height, pixels.channels),
            (16, 12, channels),
            "{name}"
        );
        assert_eq!(pixels.data, expected, "{name}");
    }
}

#[test]
fn jpeg_fixtures_decode_close_to_the_pixels_pillow_reads() {
    for (name, channels) in [
        ("baseline.jpg", 3),
        ("progressive.jpg", 3),
        ("full_chroma.jpg", 3),
        ("restart.jpg", 3),
        ("gray.jpg", 1),
        ("cmyk.jpg", 3),
    ] {
        let (file, expected) = fixture(name);
        let head = header(&file).expect("header reads");
        assert_eq!(
            (head.format, head.width, head.height, head.channels),
            (Format::Jpeg, 16, 12, channels),
            "{name}"
        );
        let pixels = decode(&file, NO_LIMIT).expect("fixture decodes");
        assert_eq!(pixels.channels, channels, "{name}");
        // Decoders may round the inverse transform and the colour
        // conversion differently.
        let difference = largest_difference(&pixels.data, &expected);
        assert!(difference <= 6, "{name} differs by {difference}");
    }
}

#[test]
fn png_round_trips_every_channel_count_at_every_level() {
    for channels in 1..=4 {
        let data = gradient(23, 9, channels);
        for level in 0..=9 {
            let file = encode_png(23, 9, channels, &data, level).expect("encodes");
            assert_eq!(sniff(&file), Some(Format::Png));
            let pixels = decode(&file, NO_LIMIT).expect("decodes");
            assert_eq!(
                (pixels.width, pixels.height, pixels.channels),
                (23, 9, channels)
            );
            assert_eq!(pixels.data, data);
        }
    }
}

#[test]
fn png_levels_trade_size() {
    let data = gradient(64, 64, 3);
    let stored = encode_png(64, 64, 3, &data, 0).expect("encodes");
    let packed = encode_png(64, 64, 3, &data, 9).expect("encodes");
    assert!(stored.len() > data.len());
    assert!(packed.len() < stored.len() / 2);
}

#[test]
fn jpeg_round_trips_gray_and_rgb_within_tolerance() {
    for channels in [1, 3] {
        // A smooth image, which JPEG keeps well.
        let mut data = Vec::new();
        for y in 0..40usize {
            for x in 0..56usize {
                for channel in 0..channels {
                    data.push((60 + x * 2 + y + channel * 20) as u8);
                }
            }
        }
        let file = encode_jpeg(56, 40, channels, &data, 95).expect("encodes");
        assert_eq!(sniff(&file), Some(Format::Jpeg));
        let pixels = decode(&file, NO_LIMIT).expect("decodes");
        assert_eq!(
            (pixels.width, pixels.height, pixels.channels),
            (56, 40, channels)
        );
        let difference = largest_difference(&pixels.data, &data);
        assert!(
            difference <= 12,
            "{channels} channels differ by {difference}"
        );
    }
}

#[test]
fn jpeg_chroma_subsampling_averages_the_four_pixel_colors() {
    let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
    let data: Vec<u8> = (0..16)
        .flat_map(|y| (0..16).flat_map(move |x| colors[(y % 2) * 2 + x % 2]))
        .collect();
    let file = encode_jpeg(16, 16, 3, &data, 95).expect("encodes");
    let pixels = decode(&file, NO_LIMIT).expect("decodes");
    // Every 2x2 cell is neutral on average. It retains its individual
    // lightness values without taking its color from the top-left red pixel.
    assert!(pixels.data.chunks_exact(3).all(|rgb| {
        let brightest = rgb[0].max(rgb[1]).max(rgb[2]);
        let darkest = rgb[0].min(rgb[1]).min(rgb[2]);
        brightest - darkest <= 3
    }));
    let red_lightness = pixels.data[0];
    let white_lightness = pixels.data[3 * 17];
    assert!(white_lightness.saturating_sub(red_lightness) > 100);
}

#[test]
fn jpeg_reads_long_narrow_images_within_the_requested_pixel_budget() {
    for (width, height) in [(20_000, 1), (1, 20_000)] {
        let data = vec![148; width * height];
        let file = encode_jpeg(width, height, 1, &data, 90).expect("encodes");
        let info = header(&file).expect("JPEG info reads");
        assert_eq!((info.width, info.height, info.channels), (width, height, 1));
        let pixels = decode(&file, data.len()).expect("within the caller's pixel budget");
        assert_eq!(pixels.data, data);

        // The header is enough to reject the decode before any scan is read.
        let start = jpeg_layout(&file).expect("baseline JPEG").scan_data.start;
        let limit = data.len() - 1;
        assert_eq!(
            decode(&file[..start], limit).expect_err("exceeds the pixel budget"),
            ImageError::TooLarge {
                limit_pixels: limit
            }
        );
    }
}

#[test]
fn jpeg_quality_trades_size() {
    let data = gradient(64, 64, 3);
    let small = encode_jpeg(64, 64, 3, &data, 20).expect("encodes");
    let large = encode_jpeg(64, 64, 3, &data, 95).expect("encodes");
    assert!(small.len() < large.len());
}

#[test]
fn formats_without_alpha_refuse_it() {
    for channels in [2, 4] {
        let data = gradient(4, 4, channels);
        for result in [
            encode_jpeg(4, 4, channels, &data, 90),
            encode_pnm(4, 4, channels, &data),
        ] {
            let error = result.expect_err("alpha is refused");
            assert_eq!(error.code(), 2);
            assert!(error.to_string().contains("no alpha channel"));
        }
    }
}

#[test]
fn jpeg_refuses_sides_past_its_limit() {
    let data = vec![0u8; 65536];
    let error = encode_jpeg(65536, 1, 1, &data, 90).expect_err("too wide");
    assert!(matches!(error, ImageError::Unsupported(_)));
    assert!(error.to_string().contains("65535"));
}

#[test]
fn pnm_round_trips_gray_and_rgb() {
    for channels in [1, 3] {
        let data = gradient(7, 5, channels);
        let file = encode_pnm(7, 5, channels, &data).expect("encodes");
        assert!(file.starts_with(if channels == 1 {
            b"P5\n7 5\n255\n"
        } else {
            b"P6\n7 5\n255\n"
        }));
        assert_eq!(sniff(&file), Some(Format::Pnm));
        let head = header(&file).expect("header reads");
        assert_eq!(
            (head.format, head.width, head.height, head.channels),
            (Format::Pnm, 7, 5, channels)
        );
        let pixels = decode(&file, NO_LIMIT).expect("decodes");
        assert_eq!(pixels.data, data);
    }
}

#[test]
fn pnm_reads_text_forms_comments_and_bitmaps() {
    let text_gray = b"P2\n# a comment\n3 2\n# another\n15\n0 5 15\n15 10 0\n";
    let pixels = decode(text_gray, NO_LIMIT).expect("decodes");
    assert_eq!((pixels.width, pixels.height, pixels.channels), (3, 2, 1));
    assert_eq!(pixels.data, [0, 85, 255, 255, 170, 0]);

    let text_rgb = b"P3 2 1 255 255 0 0 0 128 255";
    let pixels = decode(text_rgb, NO_LIMIT).expect("decodes");
    assert_eq!((pixels.width, pixels.height, pixels.channels), (2, 1, 3));
    assert_eq!(pixels.data, [255, 0, 0, 0, 128, 255]);

    let text_bits = b"P1\n4 2\n0110\n1 0 0 1\n";
    let pixels = decode(text_bits, NO_LIMIT).expect("decodes");
    assert_eq!(pixels.data, [255, 0, 0, 255, 0, 255, 255, 0]);

    // Ten pixels a row: two bytes a row, the second padded.
    let mut binary_bits = b"P4\n10 2\n".to_vec();
    binary_bits.extend_from_slice(&[0b1000_0000, 0b0100_0000, 0b0000_0001, 0b1000_0000]);
    let pixels = decode(&binary_bits, NO_LIMIT).expect("decodes");
    assert_eq!((pixels.width, pixels.height, pixels.channels), (10, 2, 1));
    assert_eq!(
        pixels.data,
        [
            0, 255, 255, 255, 255, 255, 255, 255, 255, 0, //
            255, 255, 255, 255, 255, 255, 255, 0, 0, 255
        ]
    );
}

#[test]
fn pnm_scales_other_maximum_values() {
    let mut low = b"P5\n2 1\n3\n".to_vec();
    low.extend_from_slice(&[1, 3]);
    assert_eq!(decode(&low, NO_LIMIT).expect("decodes").data, [85, 255]);

    let mut wide = b"P6\n1 1\n65535\n".to_vec();
    wide.extend_from_slice(&[0xff, 0xff, 0x80, 0x00, 0x00, 0x00]);
    assert_eq!(
        decode(&wide, NO_LIMIT).expect("decodes").data,
        [255, 128, 0]
    );
}

#[test]
fn malformed_pnm_is_invalid_data() {
    let cases: [(&[u8], &str); 11] = [
        (b"P6\n2 2\n255\n\x00\x00\x00", "ends early"),
        (b"P5\n2 2\n255", "ends early"),
        (b"P5\n2 2\n255x", "expected whitespace"),
        (b"P5\n2 x\n255\n", "expected a number"),
        (b"P5\n2 2\n0\n\x00\x00\x00\x00", "maximum value"),
        (b"P5\n2 2\n70000\n", "maximum value"),
        (b"P5\n99999999999999999999999 2\n255\n", "too large"),
        (b"P2\n2 1\n9\n3 12\n", "above the maximum"),
        (b"P5\n1 1\n3\n\x09", "above the maximum"),
        (b"P1\n2 1\n0 2\n", "must be 0 or 1"),
        (b"P5\n0 4\n255\n", "no pixels"),
    ];
    for (data, message) in cases {
        let error = decode(data, NO_LIMIT).expect_err("is refused");
        assert_eq!(error.code(), 1, "{error}");
        assert!(error.to_string().contains(message), "{error}");
    }
    for data in [
        b"P1\n3 3\n0 1".as_slice(),
        b"P2\n3 3\n9\n1 2",
        b"P4\n9 2\n\x00\x00\x00",
        b"P6\n1 1\n300\n\x00\x00",
        b"P1\n2 2\n0",
        b"P2\n2 2\n9\n1",
    ] {
        let error = decode(data, NO_LIMIT).expect_err("is refused");
        assert!(error.to_string().contains("ends early"), "{error}");
    }
}

#[test]
fn unknown_and_empty_data_are_told_apart() {
    assert_eq!(decode(b"", NO_LIMIT).expect_err("empty").code(), 1);
    assert_eq!(header(b"").expect_err("empty").code(), 1);
    let error = decode(b"II*\0......", NO_LIMIT).expect_err("unknown");
    assert_eq!(error.code(), 2);
    assert!(error
        .to_string()
        .contains("not a PNG, JPEG, Netpbm, GIF, WebP or BMP"));
    assert_eq!(sniff(b"P7\n"), None);
    assert_eq!(sniff(b"P6"), None);
    assert_eq!(sniff(b"P6#"), Some(Format::Pnm));
    assert_eq!(sniff(b"GIF8"), None);
    assert_eq!(sniff(b"GIF87a"), Some(Format::Gif));
    assert_eq!(sniff(b"GIF89a"), Some(Format::Gif));
    assert_eq!(sniff(b"RIFF\x04\x00\x00\x00WAVE"), None);
    assert_eq!(sniff(b"RIFF\x04\x00\x00\x00WEBP"), Some(Format::Webp));
    assert_eq!(sniff(b"BM"), Some(Format::Bmp));
    assert_eq!(sniff(b"BA"), None);
}

#[test]
fn truncated_and_corrupt_files_are_invalid_data() {
    for name in [
        "rgb.png",
        "rgba_interlaced.png",
        "baseline.jpg",
        "progressive.jpg",
    ] {
        let (file, _) = fixture(name);
        for keep in [9, file.len() / 3, file.len() / 2] {
            // A decoder may fill a short JPEG with gray, but it must not
            // trap.
            if let Err(error) = decode(&file[..keep], NO_LIMIT) {
                assert_ne!(error.code(), 3, "{name}: {error}");
            }
        }
    }
    let (mut png, _) = fixture("rgb.png");
    assert!(header(&png[..20]).is_err());
    // Break the header's checksum.
    png[20] ^= 0xff;
    let error = decode(&png, NO_LIMIT).expect_err("corrupt");
    assert_eq!(error.code(), 1);
    assert!(error.to_string().starts_with("invalid PNG"));
    let error = decode(&[0xff, 0xd8, 0xff, 0xd9], NO_LIMIT).expect_err("no frame");
    assert_eq!(error.code(), 1);
    assert!(header(&[0xff, 0xd8, 0xff, 0xd9]).is_err());
}

#[test]
fn every_byte_flip_of_a_small_file_is_handled() {
    for name in [
        "palette_transparent.png",
        "rgba_interlaced.png",
        "gray16.png",
        "bilevel.png",
        "baseline.jpg",
        "progressive.jpg",
        "full_chroma.jpg",
        "restart.jpg",
        "gray.jpg",
        "cmyk.jpg",
    ] {
        let (file, _) = fixture(name);
        for index in 0..file.len() * 3 {
            let mut changed = file.clone();
            changed[index / 3] ^= [0x55, 0x01, 0x80][index % 3];
            let _ = header(&changed);
            if let Ok(pixels) = decode(&changed, 1 << 16) {
                assert_eq!(
                    pixels.data.len(),
                    pixels.width * pixels.height * pixels.channels
                );
            }
        }
    }
}

#[test]
fn the_pixel_limit_stops_a_decode_before_it_starts() {
    for name in ["rgb.png", "baseline.jpg"] {
        let (file, _) = fixture(name);
        assert!(decode(&file, 16 * 12).is_ok());
        let error = decode(&file, 16 * 12 - 1).expect_err("over the limit");
        assert_eq!(error, ImageError::TooLarge { limit_pixels: 191 });
        assert_eq!(error.code(), 3);
        assert_eq!(error.to_string(), "the image has more than 191 pixels");
    }
    let error = decode(b"P5\n4 4\n255\n", 15).expect_err("over the limit");
    assert_eq!(error.code(), 3);
    let error = decode(b"P5\n4294967296 4294967296\n255\n", NO_LIMIT).expect_err("over the limit");
    assert_eq!(error.code(), 3);
}

#[test]
fn a_png_that_claims_a_huge_size_is_refused_without_the_memory() {
    // A header for 60000 by 60000 RGBA, with no pixel data behind it.
    let data = gradient(1, 1, 4);
    let mut file = encode_png(1, 1, 4, &data, 6).expect("encodes");
    file[16..20].copy_from_slice(&60000u32.to_be_bytes());
    file[20..24].copy_from_slice(&60000u32.to_be_bytes());
    assert!(decode(&file, 1 << 20).is_err());
    assert!(decode(&file, NO_LIMIT).is_err());
}

fn png_chunk(file: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    file.extend_from_slice(&(body.len() as u32).to_be_bytes());
    let mut crc = flate2::Crc::new();
    crc.update(kind);
    crc.update(body);
    file.extend_from_slice(kind);
    file.extend_from_slice(body);
    file.extend_from_slice(&crc.sum().to_be_bytes());
}

#[test]
fn a_short_png_is_refused_before_its_frame_is_allocated() {
    // A valid header for 16384 by 16384 RGBA and no pixel data at all.
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&16384u32.to_be_bytes());
    header.extend_from_slice(&16384u32.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut file, b"IHDR", &header);
    // The start of the first row, compressed.
    let mut row = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut row, &[0; 64]).unwrap();
    png_chunk(&mut file, b"IDAT", &row.finish().unwrap());
    png_chunk(&mut file, b"IEND", &[]);
    let error = decode(&file, MAX_PIXEL_LIMIT as usize).expect_err("too short");
    assert_eq!(
        error,
        ImageError::InvalidData("invalid PNG: the data ends before the pixels".to_string())
    );
}

#[test]
fn image_buffers_that_cannot_be_had_are_errors() {
    assert_eq!(try_filled::<u8>(usize::MAX / 2), Err(out_of_memory()));
    assert_eq!(try_filled::<u8>(3), Ok(vec![0; 3]));
    let data = [0u8; 4];
    for filter in [Filter::Nearest, Filter::Bilinear] {
        assert_eq!(
            resize(&data, 2, 2, 1, 1 << 32, 1 << 32, filter),
            Err(out_of_memory())
        );
        assert_eq!(
            resize(&data, 2, 2, 1, usize::MAX, 2, filter),
            Err(out_of_memory())
        );
    }
}

#[test]
fn resize_targets_over_the_allowance_are_refused_before_reserving() {
    let data = [0u8; 4];
    for filter in [Filter::Nearest, Filter::Bilinear] {
        let mut inner = None;
        let outer = crate::builtin_limit::with_allowance(64, || {
            inner = Some(resize(&data, 2, 2, 1, 1 << 20, 1 << 20, filter));
            Ok(())
        });
        assert_eq!(inner, Some(Err(out_of_memory())));
        assert!(outer.is_err());
    }
}

#[test]
fn a_header_whose_sides_do_not_fit_int64_is_refused() {
    let error = header(b"P5\n9223372036854775808 1\n255\n").expect_err("too wide");
    assert_eq!(error.code(), 3);
    let fine = header(b"P5\n9223372036854775807 1\n255\n").expect("fits");
    assert_eq!(fine.width as u64, i64::MAX as u64);
}

#[test]
fn format_and_filter_codes_round_trip() {
    for format in [
        Format::Png,
        Format::Jpeg,
        Format::Pnm,
        Format::Gif,
        Format::Webp,
        Format::Bmp,
    ] {
        assert_eq!(Format::from_code(format.code()), Some(format));
    }
    assert_eq!(Format::from_code(6), None);
    assert_eq!(Filter::from_code(0), Some(Filter::Nearest));
    assert_eq!(Filter::from_code(1), Some(Filter::Bilinear));
    assert_eq!(Filter::from_code(2), Some(Filter::Bicubic));
    assert_eq!(Filter::from_code(3), None);
    assert_eq!(invalid("a").code(), 1);
    assert_eq!(unsupported("b").to_string(), "b");
}

#[test]
fn channel_conversion_covers_every_pair() {
    let rgba = [10u8, 200, 30, 128, 255, 255, 255, 0];
    assert_eq!(convert_channels(&rgba, 4, 4), rgba);
    assert_eq!(convert_channels(&rgba, 4, 3), [10, 200, 30, 255, 255, 255]);
    // 0.299 * 10 + 0.587 * 200 + 0.114 * 30 = 123.81
    assert_eq!(convert_channels(&rgba, 4, 1), [124, 255]);
    assert_eq!(convert_channels(&rgba, 4, 2), [124, 128, 255, 0]);
    let rgb = [10u8, 200, 30];
    assert_eq!(convert_channels(&rgb, 3, 4), [10, 200, 30, 255]);
    assert_eq!(convert_channels(&rgb, 3, 2), [124, 255]);
    assert_eq!(convert_channels(&rgb, 3, 1), [124]);
    let gray_alpha = [77u8, 9];
    assert_eq!(convert_channels(&gray_alpha, 2, 1), [77]);
    assert_eq!(convert_channels(&gray_alpha, 2, 3), [77, 77, 77]);
    assert_eq!(convert_channels(&gray_alpha, 2, 4), [77, 77, 77, 9]);
    let gray = [77u8];
    assert_eq!(convert_channels(&gray, 1, 2), [77, 255]);
    assert_eq!(convert_channels(&gray, 1, 3), [77, 77, 77]);
    assert_eq!(convert_channels(&gray, 1, 4), [77, 77, 77, 255]);
    // Gray stays gray through colour and back.
    for value in 0..=255u8 {
        assert_eq!(luma(value, value, value), value);
    }
}

#[test]
fn nearest_resize_repeats_and_drops_pixels() {
    let data = [1u8, 2, 3, 4];
    assert_eq!(
        resize(&data, 2, 2, 1, 4, 4, Filter::Nearest).unwrap(),
        [1, 1, 2, 2, 1, 1, 2, 2, 3, 3, 4, 4, 3, 3, 4, 4]
    );
    let wide = [10u8, 20, 30, 40, 50, 60, 70, 80];
    assert_eq!(
        resize(&wide, 8, 1, 1, 4, 1, Filter::Nearest).unwrap(),
        [20, 40, 60, 80]
    );
    assert_eq!(
        resize(&wide, 4, 1, 2, 2, 1, Filter::Nearest).unwrap(),
        [30, 40, 70, 80]
    );
    assert_eq!(resize(&data, 2, 2, 1, 2, 2, Filter::Bicubic).unwrap(), data);
}

#[test]
fn smooth_resize_keeps_flat_images_flat_and_averages_when_shrinking() {
    for filter in [Filter::Bilinear, Filter::Bicubic] {
        let flat = vec![93u8; 9 * 7 * 3];
        for (width, height) in [(4, 3), (20, 15), (9, 30), (1, 1)] {
            let resized = resize(&flat, 9, 7, 3, width, height, filter).unwrap();
            assert_eq!(resized.len(), width * height * 3);
            assert!(resized.iter().all(|&value| value == 93), "{filter:?}");
        }
    }
    // Halving a checkerboard gives its mean.
    let board: Vec<u8> = (0..64)
        .map(|i| if (i / 8 + i % 8) % 2 == 0 { 0 } else { 200 })
        .collect();
    let halved = resize(&board, 8, 8, 1, 4, 4, Filter::Bilinear).unwrap();
    // The filter is cut off at the border, so the corners lean a little.
    assert!(
        halved.iter().all(|&value| (98..=102).contains(&value)),
        "{halved:?}"
    );
    assert_eq!(halved[5], 100);
    // Doubling a ramp stays between its ends and keeps its order.
    let ramp = [0u8, 100, 200];
    let doubled = resize(&ramp, 3, 1, 1, 6, 1, Filter::Bilinear).unwrap();
    assert_eq!(doubled, [0, 25, 75, 125, 175, 200]);
    let cubic = resize(&ramp, 3, 1, 1, 6, 1, Filter::Bicubic).unwrap();
    assert!(cubic.windows(2).all(|pair| pair[0] <= pair[1]), "{cubic:?}");
    // Bicubic overshoot clamps instead of wrapping.
    let edge = [0u8, 0, 255, 255];
    let sharp = resize(&edge, 4, 1, 1, 8, 1, Filter::Bicubic).unwrap();
    assert_eq!((sharp[0], sharp[7]), (0, 255));
}

#[test]
fn resize_matches_pillow_on_a_small_image() {
    // Image.frombytes("L", (4, 2), bytes).resize((3, 2), Image.BILINEAR).unwrap()
    let data = [0u8, 50, 100, 150, 200, 150, 100, 50];
    let resized = resize(&data, 4, 2, 1, 3, 2, Filter::Bilinear).unwrap();
    assert_eq!(resized, [15, 75, 135, 185, 125, 65]);
}

#[test]
fn crop_and_flips_move_whole_pixels() {
    // 3 by 2, two channels.
    let data = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    assert_eq!(crop(&data, 3, 2, 1, 0, 2, 2), [3, 4, 5, 6, 9, 10, 11, 12]);
    assert_eq!(crop(&data, 3, 2, 0, 1, 1, 1), [7, 8]);
    assert_eq!(
        flip_horizontal(&data, 3, 2),
        [5, 6, 3, 4, 1, 2, 11, 12, 9, 10, 7, 8]
    );
    assert_eq!(
        flip_vertical(&data, 3, 2),
        [7, 8, 9, 10, 11, 12, 1, 2, 3, 4, 5, 6]
    );
}

#[test]
fn floats_round_trip_in_both_layouts() {
    // 2 by 1, three channels.
    let data = [0u8, 51, 102, 153, 204, 255];
    let interleaved = to_floats(&data, 3, false);
    assert_eq!(interleaved, [0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
    let planes = to_floats(&data, 3, true);
    assert_eq!(planes, [0.0, 0.6, 0.2, 0.8, 0.4, 1.0]);
    assert_eq!(from_floats(&interleaved, 3, false), data);
    assert_eq!(from_floats(&planes, 3, true), data);
    assert_eq!(to_floats(&data, 1, true), interleaved);
    assert_eq!(from_floats(&interleaved, 1, true), data);
    let all: Vec<u8> = (0..=255).collect();
    assert_eq!(from_floats(&to_floats(&all, 1, false), 1, false), all);
    assert_eq!(
        from_floats(&[-1.0, 2.0, f32::NAN, 0.5, f32::INFINITY], 1, false),
        [0, 255, 0, 128, 255]
    );
}

#[test]
fn a_decoder_panic_is_reported_as_invalid_data() {
    let error = guarded::<()>(|| panic!("decoder bug")).expect_err("is an error");
    assert_eq!(error.code(), 1);
    assert!(error.to_string().contains("could not read the data"));
    assert_eq!(guarded(|| Ok(7)), Ok(7));
}

/// A smooth picture with some texture, large enough to encode in strips.
fn picture(width: usize, height: usize, channels: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(width * height * channels);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..channels {
                data.push((90 + (x / 3 + y / 2 + channel * 30) % 120 + (x * y) % 7) as u8);
            }
        }
    }
    data
}

#[test]
fn jpeg_strips_decode_to_the_pixels_of_one_piece() {
    for (width, height, channels) in [(640, 480, 3), (333, 517, 3), (640, 250, 1), (301, 999, 1)] {
        let data = picture(width, height, channels);
        let whole = encode_jpeg_on(width, height, channels, &data, 85, 1).expect("encodes");
        let expected = decode(&whole, NO_LIMIT).expect("decodes");
        for threads in [2, 3, 4, 16, 64] {
            let strips =
                encode_jpeg_on(width, height, channels, &data, 85, threads).expect("encodes");
            assert_ne!(strips, whole, "{width}x{height} on {threads} threads");
            // The restart interval is declared once.
            assert_eq!(
                strips
                    .windows(4)
                    .filter(|bytes| *bytes == [0xff, 0xdd, 0x00, 0x04])
                    .count(),
                1
            );
            let head = header(&strips).expect("header reads");
            assert_eq!(
                (head.width, head.height, head.channels),
                (width, height, channels)
            );
            let pixels = decode(&strips, NO_LIMIT).expect("decodes");
            assert_eq!(pixels, expected, "{width}x{height} on {threads} threads");
        }
    }
}

#[test]
fn small_and_very_wide_jpegs_are_encoded_in_one_piece() {
    let small = picture(100, 100, 3);
    assert_eq!(
        encode_jpeg_on(100, 100, 3, &small, 80, 8).expect("encodes"),
        encode_jpeg_on(100, 100, 3, &small, 80, 1).expect("encodes")
    );
    // Two strips of this image would each hold more units than a restart
    // interval can count.
    let wide = vec![128u8; 65535 * 128];
    assert_eq!(
        encode_jpeg_on(65535, 128, 1, &wide, 50, 2).expect("encodes"),
        encode_jpeg_on(65535, 128, 1, &wide, 50, 1).expect("encodes")
    );
    // The public entry uses the machine's threads and gives a file that
    // decodes.
    let data = picture(640, 480, 3);
    let file = encode_jpeg(640, 480, 3, &data, 85).expect("encodes");
    assert_eq!(
        decode(&file, NO_LIMIT).expect("decodes").data.len(),
        data.len()
    );
}

#[test]
fn strips_that_are_not_baseline_jpegs_do_not_join() {
    let data = picture(64, 64, 3);
    let good = encode_jpeg_on(64, 64, 3, &data, 80, 1).expect("encodes");
    assert!(jpeg_layout(&good).is_some());
    assert!(join_jpeg_strips(&[good.clone(), good.clone()], 128, 16).is_some());

    // No end marker.
    let cut = good[..good.len() - 2].to_vec();
    assert!(jpeg_layout(&cut).is_none());
    assert!(join_jpeg_strips(&[good.clone(), cut.clone()], 128, 16).is_none());
    assert!(join_jpeg_strips(&[cut, good.clone()], 128, 16).is_none());
    // Not a marker where one must be.
    let mut broken = good.clone();
    broken[2] = 0x00;
    assert!(jpeg_layout(&broken).is_none());
    // Ends inside the headers.
    assert!(jpeg_layout(&good[..40]).is_none());
    assert!(jpeg_layout(&[0xff, 0xd8]).is_none());
    assert!(jpeg_layout(&[0xff, 0xd8, 0xff]).is_none());
    // A scan with no frame header before it, and a scan header that runs
    // past the end.
    assert!(jpeg_layout(&[0xff, 0xd8, 0xff, 0xda, 0x00, 0x02, 0xff, 0xd9]).is_none());
    assert!(
        jpeg_layout(&[0xff, 0xd8, 0xff, 0xc0, 0x00, 0x02, 0xff, 0xda, 0x00, 0x09, 0xff, 0xd9])
            .is_none()
    );
}

#[test]
fn resize_handles_every_order_and_tiny_sources() {
    let data = picture(40, 30, 3);
    for filter in [Filter::Bilinear, Filter::Bicubic] {
        for (width, height) in [
            (20, 15),
            (80, 15),
            (20, 60),
            (80, 60),
            (7, 29),
            (39, 3),
            (1, 1),
        ] {
            let resized = resize(&data, 40, 30, 3, width, height, filter).unwrap();
            assert_eq!(resized.len(), width * height * 3, "{filter:?}");
            // A resample of values between 90 and 216 stays near them.
            assert!(
                resized.iter().all(|&value| (70..=236).contains(&value)),
                "{filter:?}"
            );
        }
        for channels in 1..=4 {
            let one = vec![77u8; channels];
            assert_eq!(
                resize(&one, 1, 1, channels, 5, 4, filter).unwrap(),
                vec![77u8; 20 * channels]
            );
            // The ends keep their side's value; bicubic may sharpen past it.
            let pair = [vec![100u8; channels], vec![150u8; channels]].concat();
            let stretched = resize(&pair, 2, 1, channels, 4, 1, filter).unwrap();
            assert!(stretched[..channels]
                .iter()
                .all(|&value| (90..=100).contains(&value)));
            assert!(stretched[3 * channels..]
                .iter()
                .all(|&value| (150..=160).contains(&value)));
        }
    }
}

#[test]
fn resize_on_several_threads_gives_the_pixels_of_one() {
    let data = picture(700, 500, 3);
    for filter in [Filter::Bilinear, Filter::Bicubic] {
        for (width, height) in [(350, 250), (1400, 300), (300, 1000), (900, 900)] {
            let one = resize_on(&data, 700, 500, 3, width, height, filter, 1).unwrap();
            for threads in [2, 3, 7, 64] {
                assert_eq!(
                    resize_on(&data, 700, 500, 3, width, height, filter, threads).unwrap(),
                    one,
                    "{filter:?} to {width}x{height} on {threads} threads"
                );
            }
            assert_eq!(
                resize(&data, 700, 500, 3, width, height, filter).unwrap(),
                one
            );
        }
    }
    assert!(thread_limit() >= 1);
}

#[test]
fn filters_read_only_the_samples_in_reach() {
    // Halving with a triangle reads four samples a pixel, not five.
    let half = axis_weights(1600, 800, Filter::Bilinear).unwrap();
    assert_eq!(half.taps, 4);
    assert_eq!(&half.weights[4..8], [0.125, 0.375, 0.375, 0.125]);
    assert_eq!(half.starts[1], 1);
    // The first pixel has no sample to its left.
    assert_eq!(half.starts[0], 0);
    // Its three samples share the whole weight: 3/7, 3/7 and 1/7.
    assert!((half.weights[0] - 3.0 / 7.0).abs() < 1e-6 && half.weights[3] == 0.0);
    assert!((half.weights[2] - 1.0 / 7.0).abs() < 1e-6);
    // Doubling reads two.
    let double = axis_weights(4, 8, Filter::Bilinear).unwrap();
    assert_eq!(double.taps, 2);
    assert_eq!(&double.weights[2..4], [0.75, 0.25]);
    for weights in [half, double, axis_weights(5, 3, Filter::Bicubic).unwrap()] {
        for position in weights.weights.chunks_exact(weights.taps) {
            assert!((position.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
        assert!(weights
            .starts
            .iter()
            .all(|start| start + weights.taps <= 1600));
    }
}

#[test]
fn encoder_and_frame_faults_are_invalid_data_with_the_cause() {
    let message = |error: ImageError| match error {
        ImageError::InvalidData(message) => message,
        other => panic!("expected invalid data, got {other:?}"),
    };
    assert!(
        message(png_failed(png::EncodingError::LimitsExceeded)).starts_with("PNG encoding failed")
    );
    let error = encode_jpeg(0, 1, 3, &[], 90).expect_err("zero width cannot be encoded");
    assert!(message(error).starts_with("JPEG encoding failed"));
    assert!(message(jpeg_strip_failed()).contains("strip"));
    assert_eq!(
        message(jpeg_without_frame()),
        "the JPEG has no frame header"
    );
}

// ---------------------------------------------------------------- GIF, WebP, BMP fixtures & tests

/// 4x4 lossy VP8 RGB WebP generated by Pillow.
const WEBP_LOSSY_RGB: &[u8] = &[
    82, 73, 70, 70, 132, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 32, 120, 0, 0, 0, 176, 3, 0, 157, 1,
    42, 4, 0, 4, 0, 0, 192, 18, 37, 176, 2, 116, 186, 1, 248, 1, 70, 2, 212, 3, 248, 5, 248, 7,
    232, 6, 241, 16, 53, 255, 14, 71, 112, 0, 246, 159, 86, 138, 11, 11, 93, 94, 143, 205, 61, 71,
    246, 251, 18, 115, 194, 5, 66, 59, 208, 220, 240, 207, 15, 255, 74, 99, 95, 238, 110, 205, 251,
    201, 151, 217, 168, 63, 241, 215, 255, 200, 175, 226, 99, 254, 36, 198, 175, 246, 224, 10, 252,
    141, 92, 52, 123, 251, 124, 63, 254, 104, 41, 87, 223, 242, 161, 253, 192, 255, 50, 131, 255,
    17, 250, 31, 253, 136, 240, 0, 0,
];

/// 4x4 lossy VP8X+ALPH+VP8 RGBA WebP generated by Pillow.
const WEBP_LOSSY_RGBA: &[u8] = &[
    82, 73, 70, 70, 122, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 88, 10, 0, 0, 0, 16, 0, 0, 0, 3, 0,
    0, 3, 0, 0, 65, 76, 80, 72, 13, 0, 0, 0, 1, 15, 240, 160, 255, 136, 136, 48, 8, 17, 253, 15, 4,
    0, 86, 80, 56, 32, 70, 0, 0, 0, 112, 2, 0, 157, 1, 42, 4, 0, 4, 0, 0, 192, 18, 37, 176, 2, 116,
    186, 1, 248, 1, 248, 0, 3, 179, 205, 20, 128, 0, 251, 152, 5, 207, 178, 207, 123, 90, 91, 122,
    222, 127, 251, 123, 6, 182, 30, 141, 38, 65, 31, 117, 31, 254, 254, 1, 240, 138, 55, 42, 232,
    131, 228, 46, 90, 61, 252, 12, 0, 0, 0,
];

/// 2x2 lossless VP8L RGB WebP: red, green, blue, yellow.
const WEBP_LOSSLESS_RGB: &[u8] = &[
    82, 73, 70, 70, 44, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 76, 31, 0, 0, 0, 47, 1, 64, 0, 0, 31,
    32, 16, 72, 218, 31, 122, 141, 249, 23, 16, 20, 249, 63, 218, 252, 7, 95, 36, 224, 7, 8, 17,
    253, 15, 1, 0,
];

/// 2x2 lossless VP8L RGBA WebP: (255,0,0,255), (0,255,0,128), (0,0,255,64), (255,255,0,0).
const WEBP_LOSSLESS_RGBA: &[u8] = &[
    82, 73, 70, 70, 48, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 76, 35, 0, 0, 0, 47, 1, 64, 0, 16, 31,
    48, 255, 2, 130, 34, 255, 71, 19, 16, 20, 249, 63, 154, 64, 128, 144, 198, 127, 148, 0, 182,
    174, 196, 5, 26, 34, 250, 31, 1, 0,
];

/// 2x2 animated WebP generated by Pillow.
const WEBP_ANIMATED: &[u8] = &[
    82, 73, 70, 70, 196, 0, 0, 0, 87, 69, 66, 80, 86, 80, 56, 88, 10, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0,
    1, 0, 0, 65, 78, 73, 77, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 65, 78, 77, 70, 74, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 1, 0, 0, 1, 0, 0, 100, 0, 0, 2, 86, 80, 56, 32, 50, 0, 0, 0, 48, 1, 0, 157, 1, 42, 2, 0,
    2, 0, 1, 64, 38, 37, 160, 0, 3, 112, 0, 254, 242, 235, 127, 255, 249, 176, 63, 246, 243, 255,
    4, 122, 1, 255, 255, 210, 224, 255, 254, 151, 7, 255, 244, 184, 63, 244, 164, 0, 0, 0, 65, 78,
    77, 70, 70, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0, 100, 0, 0, 0, 86, 80, 56, 32, 46, 0,
    0, 0, 52, 1, 0, 157, 1, 42, 2, 0, 2, 0, 0, 0, 38, 37, 160, 0, 3, 112, 0, 254, 251, 85, 227,
    255, 255, 75, 131, 255, 250, 92, 31, 255, 210, 224, 255, 210, 224, 255, 250, 213, 229, 87, 172,
    171, 160, 0,
];

/// 2x2 2-frame animated GIF generated by Pillow (delays 100ms, 200ms).
const GIF_ANIMATED_2X2: &[u8] = &[
    71, 73, 70, 56, 57, 97, 2, 0, 2, 0, 129, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 33, 255,
    11, 78, 69, 84, 83, 67, 65, 80, 69, 50, 46, 48, 3, 1, 0, 0, 0, 33, 249, 4, 0, 10, 0, 0, 0, 44,
    0, 0, 0, 0, 2, 0, 2, 0, 0, 8, 7, 0, 1, 4, 0, 0, 32, 32, 0, 33, 249, 4, 1, 20, 0, 1, 0, 44, 0,
    0, 0, 0, 2, 0, 2, 0, 129, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 6, 0, 1, 8, 4, 16, 16, 0,
    59,
];

fn encode_test_gif(
    width: u16,
    height: u16,
    palette: &[u8],
    frames: Vec<gif::Frame<'_>>,
) -> Vec<u8> {
    let mut output = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut output, width, height, palette).expect("gif enc");
        for frame in frames {
            encoder.write_frame(&frame).expect("write frame");
        }
    }
    output
}

#[allow(clippy::too_many_arguments)]
fn make_bmp_raw(
    dib_size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bpp: u16,
    compression: u32,
    colors_used: u32,
    extra_header: &[u8],
    palette: &[u8],
    pixel_data: &[u8],
) -> Vec<u8> {
    let pixel_offset = 14u32 + dib_size + extra_header.len() as u32 + palette.len() as u32;
    let file_size = pixel_offset + pixel_data.len() as u32;
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_offset.to_le_bytes());
    out.extend_from_slice(&dib_size.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&planes.to_le_bytes());
    out.extend_from_slice(&bpp.to_le_bytes());
    out.extend_from_slice(&compression.to_le_bytes());
    out.extend_from_slice(&(pixel_data.len() as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&colors_used.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // Pad DIB header if dib_size > 40 (caller passes the bytes beyond 40 in extra_header or we pad zeros)
    out.extend_from_slice(extra_header);
    while out.len() < (14 + dib_size as usize) {
        out.push(0);
    }
    // Fix pixel_offset if extra_header was inside dib_size
    let actual_offset = out.len() + palette.len();
    out[10..14].copy_from_slice(&(actual_offset as u32).to_le_bytes());
    out.extend_from_slice(palette);
    out.extend_from_slice(pixel_data);
    let actual_size = out.len() as u32;
    out[2..6].copy_from_slice(&actual_size.to_le_bytes());
    out
}

#[test]
fn bmp_round_trips_every_channel_count_and_odd_widths() {
    for (width, height) in [(1, 1), (3, 2), (5, 3), (8, 4)] {
        for channels in 1..=4 {
            let data = gradient(width, height, channels);
            let encoded = encode_bmp(width, height, channels, &data).expect("BMP encodes");
            assert_eq!(sniff(&encoded), Some(Format::Bmp));
            let expected_channels = if channels == 2 || channels == 4 { 4 } else { 3 };
            let head = header(&encoded).expect("BMP header reads");
            assert_eq!(
                (head.format, head.width, head.height, head.channels),
                (Format::Bmp, width, height, expected_channels)
            );
            let decoded = decode(&encoded, NO_LIMIT).expect("BMP decodes");
            assert_eq!(
                (decoded.width, decoded.height, decoded.channels),
                (width, height, expected_channels)
            );
            let expected = convert_channels(&data, channels, expected_channels);
            assert_eq!(decoded.data, expected, "{width}x{height} ch={channels}");
        }
    }
}

#[test]
fn bmp_decodes_top_down_and_32bit_rgb_and_bitfields() {
    // 2x2 top-down 24-bit BGR with 2 padding bytes per row (row stride = 8).
    let rows_24 = [
        // row 0 (top): (10,20,30), (40,50,60) in BGR + 2 pad
        30, 20, 10, 60, 50, 40, 0, 0,
        // row 1 (bottom): (70,80,90), (100,110,120) in BGR + 2 pad
        90, 80, 70, 120, 110, 100, 0, 0,
    ];
    let top_down_24 = make_bmp_raw(40, 2, -2, 1, 24, 0, 0, &[], &[], &rows_24);
    let head = header(&top_down_24).expect("header");
    assert_eq!(
        (head.format, head.width, head.height, head.channels),
        (Format::Bmp, 2, 2, 3)
    );
    let decoded = decode(&top_down_24, NO_LIMIT).expect("decodes");
    assert_eq!(
        decoded.data,
        [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120]
    );

    // 2x1 32-bit BI_RGB (BGRX -> 3 channels RGB, ignoring 4th byte).
    let rows_32_bgrx = [30, 20, 10, 0, 60, 50, 40, 255];
    let bgrx = make_bmp_raw(40, 2, 1, 1, 32, 0, 0, &[], &[], &rows_32_bgrx);
    assert_eq!(header(&bgrx).expect("header").channels, 3);
    let decoded = decode(&bgrx, NO_LIMIT).expect("decodes");
    assert_eq!(decoded.channels, 3);
    assert_eq!(decoded.data, [10, 20, 30, 40, 50, 60]);

    // 2x1 32-bit BI_BITFIELDS with 40-byte header + 12-byte RGBX masks (R in low byte!).
    let mut masks_rgb = Vec::new();
    masks_rgb.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // R
    masks_rgb.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // G
    masks_rgb.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // B
    let rows_rgbx = [10, 20, 30, 0, 40, 50, 60, 0];
    let bf_40 = make_bmp_raw(40, 2, 1, 1, 32, 3, 0, &masks_rgb, &[], &rows_rgbx);
    assert_eq!(header(&bf_40).expect("header").channels, 3);
    assert_eq!(
        decode(&bf_40, NO_LIMIT).expect("decodes").data,
        [10, 20, 30, 40, 50, 60]
    );

    // 1x1 32-bit BI_ALPHABITFIELDS with non-8-bit masks (10-bit R, 10-bit G, 10-bit B, 2-bit A).
    let mut masks_10 = Vec::new();
    masks_10.extend_from_slice(&0x0000_03FFu32.to_le_bytes()); // R: 10 bits
    masks_10.extend_from_slice(&0x000F_FC00u32.to_le_bytes()); // G: 10 bits
    masks_10.extend_from_slice(&0x3FF0_0000u32.to_le_bytes()); // B: 10 bits
    masks_10.extend_from_slice(&0xC000_0000u32.to_le_bytes()); // A: 2 bits
    let pixel_10: u32 = 1023 | (512 << 10) | (2 << 30);
    let bf_alpha = make_bmp_raw(
        40,
        1,
        1,
        1,
        32,
        6,
        0,
        &masks_10,
        &[],
        &pixel_10.to_le_bytes(),
    );
    assert_eq!(header(&bf_alpha).expect("header").channels, 4);
    let decoded = decode(&bf_alpha, NO_LIMIT).expect("decodes");
    assert_eq!(decoded.data, [255, 128, 0, 170]);

    // BITMAPV2INFOHEADER (52) and BITMAPV5HEADER (124) with BI_BITFIELDS.
    let v2 = make_bmp_raw(52, 2, 1, 1, 32, 3, 0, &masks_rgb, &[], &rows_rgbx);
    assert_eq!(
        decode(&v2, NO_LIMIT).expect("v2").data,
        [10, 20, 30, 40, 50, 60]
    );

    let mut masks_rgba = Vec::new();
    masks_rgba.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
    masks_rgba.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
    masks_rgba.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
    masks_rgba.extend_from_slice(&0xFF00_0000u32.to_le_bytes());
    let rows_bgra = [30, 20, 10, 128, 60, 50, 40, 200];
    let v5 = make_bmp_raw(124, 2, -1, 1, 32, 3, 0, &masks_rgba, &[], &rows_bgra);
    assert_eq!(header(&v5).expect("v5").channels, 4);
    assert_eq!(
        decode(&v5, NO_LIMIT).expect("v5").data,
        [10, 20, 30, 128, 40, 50, 60, 200]
    );
}

#[test]
fn bmp_decodes_1_4_and_8_bit_palettes() {
    // 1-bit palette: 5x2 bottom-up. Palette: 0=(10,20,30), 1=(200,210,220).
    let pal1 = [30, 20, 10, 0, 220, 210, 200, 0];
    // Bottom row (y=1): bits 01010 -> 0b0101_0000 = 0x50, padded to 4 bytes
    // Top row (y=0):    bits 10101 -> 0b1010_1000 = 0xA8, padded to 4 bytes
    let rows1 = [0x50, 0, 0, 0, 0xA8, 0, 0, 0];
    let bmp1 = make_bmp_raw(40, 5, 2, 1, 1, 0, 0, &[], &pal1, &rows1);
    let d1 = decode(&bmp1, NO_LIMIT).expect("1-bit");
    assert_eq!((d1.width, d1.height, d1.channels), (5, 2, 3));
    assert_eq!(&d1.data[0..6], [200, 210, 220, 10, 20, 30]);
    assert_eq!(&d1.data[15..21], [10, 20, 30, 200, 210, 220]);

    // 4-bit palette: 3x2 top-down with 3 custom colors.
    let pal4 = [
        0, 0, 255, 0, // 0: red
        0, 255, 0, 0, // 1: green
        255, 0, 0, 0, // 2: blue
    ];
    // Row 0: indices 0, 1, 2 -> [0x01, 0x20, 0, 0]
    // Row 1: indices 2, 0, 1 -> [0x20, 0x10, 0, 0]
    let rows4 = [0x01, 0x20, 0, 0, 0x20, 0x10, 0, 0];
    let bmp4 = make_bmp_raw(40, 3, -2, 1, 4, 0, 3, &[], &pal4, &rows4);
    let d4 = decode(&bmp4, NO_LIMIT).expect("4-bit");
    assert_eq!(
        d4.data,
        [
            255, 0, 0, 0, 255, 0, 0, 0, 255, //
            0, 0, 255, 255, 0, 0, 0, 255, 0,
        ]
    );

    // 8-bit palette: 3x2 bottom-up with 4 custom colors.
    let pal8 = [
        0, 0, 10, 0, // 0
        0, 20, 0, 0, // 1
        30, 0, 0, 0, // 2
        40, 50, 60, 0, // 3
    ];
    // Bottom row (y=1): [3, 2, 1, pad=0]
    // Top row (y=0):    [0, 1, 2, pad=0]
    let rows8 = [3, 2, 1, 0, 0, 1, 2, 0];
    let bmp8 = make_bmp_raw(40, 3, 2, 1, 8, 0, 4, &[], &pal8, &rows8);
    let d8 = decode(&bmp8, NO_LIMIT).expect("8-bit");
    assert_eq!(
        d8.data,
        [
            10, 0, 0, 0, 20, 0, 0, 0, 30, //
            60, 50, 40, 0, 0, 30, 0, 20, 0,
        ]
    );
}

#[test]
fn bmp_rejects_malformed_oversized_and_unsupported_inputs() {
    // Truncated headers.
    assert_eq!(header(b"BM").expect_err("short").code(), 1);
    assert_eq!(
        header(&[b'B', b'M', 0, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0])
            .expect_err("no dib")
            .code(),
        1
    );

    // OS/2 BITMAPCOREHEADER (12) and OS/2 v2 (64) -> Unsupported.
    let mut os2 = vec![0u8; 30];
    os2[0..2].copy_from_slice(b"BM");
    os2[14..18].copy_from_slice(&12u32.to_le_bytes());
    assert_eq!(decode(&os2, NO_LIMIT).expect_err("os2").code(), 2);

    // Invalid DIB size < 40 -> InvalidData.
    let mut small_dib = vec![0u8; 40];
    small_dib[0..2].copy_from_slice(b"BM");
    small_dib[14..18].copy_from_slice(&20u32.to_le_bytes());
    assert_eq!(
        decode(&small_dib, NO_LIMIT).expect_err("small dib").code(),
        1
    );

    // Unknown DIB size > 40 -> Unsupported.
    let mut unknown_dib = vec![0u8; 100];
    unknown_dib[0..2].copy_from_slice(b"BM");
    unknown_dib[14..18].copy_from_slice(&80u32.to_le_bytes());
    assert_eq!(
        decode(&unknown_dib, NO_LIMIT)
            .expect_err("unknown dib")
            .code(),
        2
    );

    // Zero width, negative width, zero height, i32::MIN height overflow!
    for (w, h) in [(0, 2), (-2, 2), (2, 0), (2, i32::MIN)] {
        let bad = make_bmp_raw(40, w, h, 1, 24, 0, 0, &[], &[], &[0; 16]);
        assert_eq!(decode(&bad, NO_LIMIT).expect_err("bad dims").code(), 1);
    }

    // Bad planes != 1.
    let bad_planes = make_bmp_raw(40, 1, 1, 2, 24, 0, 0, &[], &[], &[0; 4]);
    assert_eq!(decode(&bad_planes, NO_LIMIT).expect_err("planes").code(), 1);

    // Unsupported bpp (16) vs invalid bpp (0).
    let bpp16 = make_bmp_raw(40, 1, 1, 1, 16, 0, 0, &[], &[], &[0; 4]);
    assert_eq!(decode(&bpp16, NO_LIMIT).expect_err("16bpp").code(), 2);
    let bpp0 = make_bmp_raw(40, 1, 1, 1, 0, 0, 0, &[], &[], &[0; 4]);
    assert_eq!(decode(&bpp0, NO_LIMIT).expect_err("0bpp").code(), 1);

    // Unsupported compression (RLE8=1, RLE4=2, JPEG=4, PNG=5).
    for comp in [1, 2, 4, 5] {
        let rle = make_bmp_raw(40, 2, 2, 1, 8, comp, 0, &[], &[0; 1024], &[0; 8]);
        assert_eq!(decode(&rle, NO_LIMIT).expect_err("comp").code(), 2);
    }

    // BI_BITFIELDS on 24-bit is invalid; BI_ALPHABITFIELDS on 52-byte header is invalid.
    let bf_24 = make_bmp_raw(40, 1, 1, 1, 24, 3, 0, &[0; 12], &[], &[0; 4]);
    assert_eq!(decode(&bf_24, NO_LIMIT).expect_err("bf 24").code(), 1);
    let abf_52 = make_bmp_raw(52, 1, 1, 1, 32, 6, 0, &[0; 12], &[], &[0; 4]);
    assert_eq!(decode(&abf_52, NO_LIMIT).expect_err("abf 52").code(), 1);

    // Invalid bitfield masks: zero, overlapping, non-contiguous.
    for masks in [
        [0u32, 0xFF00, 0xFF],
        [0xFF00, 0xFF00, 0xFF],
        [0x0001_0001, 0xFF00, 0x00FE],
    ] {
        let mut raw = Vec::new();
        for m in masks {
            raw.extend_from_slice(&m.to_le_bytes());
        }
        let bad = make_bmp_raw(40, 1, 1, 1, 32, 3, 0, &raw, &[], &[0; 4]);
        assert_eq!(decode(&bad, NO_LIMIT).expect_err("bad masks").code(), 1);
    }

    // Oversized palette colors_used > (1 << bpp), and out-of-range palette index.
    let bad_pal_count = make_bmp_raw(40, 1, 1, 1, 4, 0, 17, &[], &[0; 68], &[0; 4]);
    assert_eq!(
        decode(&bad_pal_count, NO_LIMIT)
            .expect_err("pal count")
            .code(),
        1
    );
    let bad_pal_idx = make_bmp_raw(40, 1, 1, 1, 8, 0, 2, &[], &[0; 8], &[5, 0, 0, 0]);
    assert_eq!(
        decode(&bad_pal_idx, NO_LIMIT).expect_err("pal idx").code(),
        1
    );

    // Pixel offset before header end or truncated pixel data.
    let mut bad_offset = make_bmp_raw(40, 1, 1, 1, 24, 0, 0, &[], &[], &[0; 4]);
    bad_offset[10..14].copy_from_slice(&10u32.to_le_bytes());
    assert_eq!(decode(&bad_offset, NO_LIMIT).expect_err("offset").code(), 1);

    let trunc = make_bmp_raw(40, 4, 4, 1, 24, 0, 0, &[], &[], &[0; 8]);
    assert_eq!(decode(&trunc, NO_LIMIT).expect_err("trunc").code(), 1);

    // Exceeds pixel limit BEFORE body check / allocation.
    let huge = make_bmp_raw(40, 1000, 1000, 1, 24, 0, 0, &[], &[], &[]);
    assert_eq!(
        decode(&huge, 500).expect_err("too large"),
        ImageError::TooLarge { limit_pixels: 500 }
    );

    // encode_bmp refuses dimensions that do not fit BMP.
    assert_eq!(
        encode_bmp(i32::MAX as usize + 1, 1, 3, &[])
            .expect_err("too wide")
            .code(),
        2
    );
}

#[test]
fn gif_decodes_static_and_animated_with_offsets_transparency_and_disposal() {
    // 1. Pillow-generated 2x2 animated GIF.
    assert_eq!(sniff(GIF_ANIMATED_2X2), Some(Format::Gif));
    let head = header(GIF_ANIMATED_2X2).expect("gif header");
    assert_eq!(
        (head.format, head.width, head.height, head.channels),
        (Format::Gif, 2, 2, 4)
    );

    let first = decode(GIF_ANIMATED_2X2, NO_LIMIT).expect("gif first frame");
    let anim = decode_gif_frames(GIF_ANIMATED_2X2, NO_LIMIT, 1024).expect("gif frames");
    assert_eq!((anim.width, anim.height, anim.channels), (2, 2, 4));
    assert_eq!(anim.frames.len(), 2);
    assert_eq!(anim.frames[0].delay_ms, 100);
    assert_eq!(anim.frames[1].delay_ms, 200);
    assert_eq!(anim.frames[0].data, first.data);
    // Frame 0: (0,0)=red, (1,0)=green, (0,1)=red, (1,1)=red
    assert_eq!(
        anim.frames[0].data,
        [255, 0, 0, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255]
    );
    // Frame 1: all blue
    assert_eq!(
        anim.frames[1].data,
        [0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255]
    );

    // 2. Programmatic 4-frame GIF exercising sub-frame offsets, transparency, and Keep / Background / Previous disposal.
    let palette = [
        255, 0, 0, // 0: red
        0, 255, 0, // 1: green
        0, 0, 255, // 2: blue
        255, 255, 0, // 3: yellow
    ];
    let mut f0 = gif::Frame::from_indexed_pixels(4, 3, vec![0; 12], None);
    f0.delay = 10;
    f0.dispose = gif::DisposalMethod::Keep;

    // Frame 1: 2x2 at (1, 1), pixel (0,0) transparent (index 3), others green (index 1).
    let mut f1 = gif::Frame::from_indexed_pixels(2, 2, vec![3, 1, 1, 1], Some(3));
    f1.left = 1;
    f1.top = 1;
    f1.delay = 25;
    f1.dispose = gif::DisposalMethod::Background;

    // Frame 2: 2x2 at (0, 0) blue (index 2), DisposalMethod::Previous.
    let mut f2 = gif::Frame::from_indexed_pixels(2, 2, vec![2, 2, 2, 2], None);
    f2.left = 0;
    f2.top = 0;
    f2.delay = 5;
    f2.dispose = gif::DisposalMethod::Previous;

    // Frame 3: 1x1 at (3, 2) yellow (index 3), DisposalMethod::Any.
    let mut f3 = gif::Frame::from_indexed_pixels(1, 1, vec![3], None);
    f3.left = 3;
    f3.top = 2;
    f3.delay = 0;
    f3.dispose = gif::DisposalMethod::Any;

    let gif_bytes = encode_test_gif(4, 3, &palette, vec![f0, f1, f2, f3]);
    let anim = decode_gif_frames(&gif_bytes, NO_LIMIT, 1024).expect("4 frames");
    assert_eq!(anim.frames.len(), 4);
    assert_eq!(
        anim.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(),
        [100, 250, 50, 0]
    );
    let px = |frame: usize, x: usize, y: usize| -> [u8; 4] {
        let i = (y * 4 + x) * 4;
        anim.frames[frame].data[i..i + 4].try_into().unwrap()
    };
    // Frame 0: all red
    assert_eq!(px(0, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(0, 1, 1), [255, 0, 0, 255]);
    // Frame 1: (1,1) was transparent so stays red; (2,1),(1,2),(2,2) become green
    assert_eq!(px(1, 1, 1), [255, 0, 0, 255]);
    assert_eq!(px(1, 2, 1), [0, 255, 0, 255]);
    assert_eq!(px(1, 1, 2), [0, 255, 0, 255]);
    // Frame 2: after frame 1's Background disposal cleared [1..3, 1..3] to [0,0,0,0],
    // frame 2 painted [0..2, 0..2] blue. So (0,0) and (1,1) are blue, while (2,1) is transparent!
    assert_eq!(px(2, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(2, 1, 1), [0, 0, 255, 255]);
    assert_eq!(px(2, 2, 1), [0, 0, 0, 0]);
    // Frame 3: after frame 2's Previous disposal restored state before frame 2,
    // (0,0) is red again, (1,1) and (2,1) are transparent (from frame 1's Background disposal),
    // and (3,2) is yellow!
    assert_eq!(px(3, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(3, 1, 1), [0, 0, 0, 0]);
    assert_eq!(px(3, 2, 1), [0, 0, 0, 0]);
    assert_eq!(px(3, 3, 2), [255, 255, 0, 255]);
}

#[test]
fn gif_rejects_malformed_oversized_and_frame_cap_exceeded() {
    // Truncated GIFs -> InvalidData.
    assert_eq!(decode(b"GIF89a", NO_LIMIT).expect_err("trunc").code(), 1);
    assert_eq!(header(b"GIF89a").expect_err("trunc header").code(), 1);
    // Zero-frame GIF (header + LSD + trailer).
    let zero_frames = b"GIF89a\x02\x00\x02\x00\x00\x00\x00\x3b";
    assert_eq!(
        decode(zero_frames, NO_LIMIT).expect_err("0 frames").code(),
        1
    );
    assert_eq!(
        decode_gif_frames(zero_frames, NO_LIMIT, 1024)
            .expect_err("0 frames")
            .code(),
        1
    );
    // Zero dimensions.
    let zero_dims = b"GIF89a\x00\x00\x02\x00\x00\x00\x00\x3b";
    assert_eq!(header(zero_dims).expect_err("0 width").code(), 1);

    // Oversized header rejected BEFORE decoding pixels.
    let mut big_header = GIF_ANIMATED_2X2[..44].to_vec();
    big_header[6..8].copy_from_slice(&1000u16.to_le_bytes());
    big_header[8..10].copy_from_slice(&1000u16.to_le_bytes());
    assert_eq!(
        decode(&big_header, 500).expect_err("too large"),
        ImageError::TooLarge { limit_pixels: 500 }
    );
    assert_eq!(
        decode_gif_frames(&big_header, 500, 1024).expect_err("too large"),
        ImageError::TooLarge { limit_pixels: 500 }
    );

    // Cumulative pixel budget across animated frames (2x2 = 4 px/frame; 2 frames = 8 px > limit 6).
    assert_eq!(
        decode_gif_frames(GIF_ANIMATED_2X2, 6, 1024).expect_err("total pixels"),
        ImageError::TooLarge { limit_pixels: 6 }
    );

    // Frame count cap (2 frames > max_frames 1).
    let err = decode_gif_frames(GIF_ANIMATED_2X2, NO_LIMIT, 1).expect_err("too many frames");
    assert_eq!(err.code(), 2);
    assert!(err.to_string().contains("more than 1 frames"));

    // Non-GIF input to decode_gif_frames.
    assert_eq!(
        decode_gif_frames(b"", NO_LIMIT, 10)
            .expect_err("empty")
            .code(),
        1
    );
    assert_eq!(
        decode_gif_frames(WEBP_LOSSLESS_RGB, NO_LIMIT, 10)
            .expect_err("not gif")
            .code(),
        2
    );
}

#[test]
fn webp_decodes_lossy_and_lossless_rgb_and_rgba() {
    // Lossy VP8 RGB
    assert_eq!(sniff(WEBP_LOSSY_RGB), Some(Format::Webp));
    let head = header(WEBP_LOSSY_RGB).expect("lossy rgb header");
    assert_eq!(
        (head.format, head.width, head.height, head.channels),
        (Format::Webp, 4, 4, 3)
    );
    let rgb = decode(WEBP_LOSSY_RGB, NO_LIMIT).expect("lossy rgb decode");
    assert_eq!((rgb.width, rgb.height, rgb.channels), (4, 4, 3));
    assert_eq!(rgb.data.len(), 4 * 4 * 3);
    // Top-left pixel was (200, 100, 50); lossy decode stays close.
    assert!(rgb.data[0].abs_diff(200) <= 20);
    assert!(rgb.data[1].abs_diff(100) <= 20);
    assert!(rgb.data[2].abs_diff(50) <= 20);

    // Lossy VP8X + ALPH + VP8 RGBA
    let head = header(WEBP_LOSSY_RGBA).expect("lossy rgba header");
    assert_eq!(
        (head.format, head.width, head.height, head.channels),
        (Format::Webp, 4, 4, 4)
    );
    let rgba = decode(WEBP_LOSSY_RGBA, NO_LIMIT).expect("lossy rgba decode");
    assert_eq!((rgba.width, rgba.height, rgba.channels), (4, 4, 4));
    assert_eq!(rgba.data[3], 255); // (0,0) opaque
    assert_eq!(rgba.data[(3 * 4 + 3) * 4 + 3], 64); // (3,3) alpha 64

    // Lossless VP8L RGB (exact!)
    let head = header(WEBP_LOSSLESS_RGB).expect("lossless rgb header");
    assert_eq!(
        (head.format, head.width, head.height, head.channels),
        (Format::Webp, 2, 2, 3)
    );
    let rgb = decode(WEBP_LOSSLESS_RGB, NO_LIMIT).expect("lossless rgb decode");
    assert_eq!(rgb.data, [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);

    // Lossless VP8L RGBA (exact! Pillow zeroes RGB on fully-transparent pixels by default.)
    let head = header(WEBP_LOSSLESS_RGBA).expect("lossless rgba header");
    assert_eq!(
        (head.format, head.width, head.height, head.channels),
        (Format::Webp, 2, 2, 4)
    );
    let rgba = decode(WEBP_LOSSLESS_RGBA, NO_LIMIT).expect("lossless rgba decode");
    assert_eq!(
        rgba.data,
        [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 0, 0, 0, 0]
    );
}

#[test]
fn webp_rejects_animated_malformed_and_oversized_inputs() {
    // Animated WebP: header reads, decode returns Unsupported.
    let head = header(WEBP_ANIMATED).expect("anim webp header");
    assert_eq!((head.format, head.width, head.height), (Format::Webp, 2, 2));
    let err = decode(WEBP_ANIMATED, NO_LIMIT).expect_err("animated webp unsupported");
    assert_eq!(err.code(), 2);
    assert!(err.to_string().contains("animated WebP"));

    // Truncated WebP -> InvalidData.
    assert_eq!(
        decode(b"RIFF\x04\x00\x00\x00WEBP", NO_LIMIT)
            .expect_err("short")
            .code(),
        1
    );
    assert_eq!(
        decode(&WEBP_LOSSY_RGB[..25], NO_LIMIT)
            .expect_err("trunc vp8")
            .code(),
        1
    );
    assert_eq!(
        decode(&WEBP_LOSSLESS_RGB[..24], NO_LIMIT)
            .expect_err("trunc vp8l")
            .code(),
        1
    );

    // Pixel limit enforced BEFORE allocating.
    assert_eq!(
        decode(WEBP_LOSSY_RGB, 15).expect_err("too large"),
        ImageError::TooLarge { limit_pixels: 15 }
    );
    assert_eq!(
        decode(WEBP_LOSSLESS_RGBA, 3).expect_err("too large"),
        ImageError::TooLarge { limit_pixels: 3 }
    );
}

#[test]
fn every_byte_flip_of_gif_webp_and_bmp_is_handled_without_panicking() {
    let bmp24 = encode_bmp(3, 2, 3, &gradient(3, 2, 3)).expect("bmp24");
    let bmp32 = encode_bmp(2, 2, 4, &gradient(2, 2, 4)).expect("bmp32");
    for file in [
        GIF_ANIMATED_2X2,
        WEBP_LOSSY_RGB,
        WEBP_LOSSY_RGBA,
        WEBP_LOSSLESS_RGB,
        WEBP_LOSSLESS_RGBA,
        &bmp24,
        &bmp32,
    ] {
        for index in 0..file.len() {
            let mut changed = file.to_vec();
            changed[index] ^= 0x55;
            let _ = header(&changed);
            if let Ok(pixels) = decode(&changed, 1 << 16) {
                assert_eq!(
                    pixels.data.len(),
                    pixels.width * pixels.height * pixels.channels
                );
            }
            if sniff(&changed) == Some(Format::Gif) {
                if let Ok(anim) = decode_gif_frames(&changed, 1 << 16, 16) {
                    for frame in &anim.frames {
                        assert_eq!(frame.data.len(), anim.width * anim.height * anim.channels);
                    }
                }
            }
        }
    }
}

#[test]
fn gif_webp_and_bmp_enforce_truncation_exact_caps_and_memory_allowances() {
    // BMP truncated DIB header (claims 108-byte V4 header in 54 bytes).
    let mut trunc_v4 = make_bmp_raw(40, 1, 1, 1, 24, 0, 0, &[], &[], &[0; 4]);
    trunc_v4[14..18].copy_from_slice(&108u32.to_le_bytes());
    assert_eq!(decode(&trunc_v4, NO_LIMIT).expect_err("trunc v4").code(), 1);

    // BMP truncated palette (8-bit with 256 colors in only 60 bytes).
    let mut trunc_pal = make_bmp_raw(40, 1, 1, 1, 8, 0, 0, &[], &[0; 4], &[0; 4]);
    trunc_pal.truncate(60);
    assert_eq!(
        decode(&trunc_pal, NO_LIMIT).expect_err("trunc pal").code(),
        1
    );

    // BMP truncated bitfield masks (32-bit BI_BITFIELDS 40-byte header truncated at 60 bytes).
    let mut trunc_masks = make_bmp_raw(40, 1, 1, 1, 32, 3, 0, &[0; 12], &[], &[0; 4]);
    trunc_masks.truncate(60);
    assert_eq!(
        decode(&trunc_masks, NO_LIMIT)
            .expect_err("trunc masks")
            .code(),
        1
    );

    // Exact GIF frame cap (2 frames with max_frames=2 and exact pixel cap 8 succeeds!).
    let exact = decode_gif_frames(GIF_ANIMATED_2X2, 8, 2).expect("exact caps succeed");
    assert_eq!(exact.frames.len(), 2);

    // Direct error mapping for gif/webp memory and feature errors.
    assert_eq!(
        gif_decode_error(gif::DecodingError::OutOfMemory, 10).code(),
        2
    );
    assert_eq!(
        gif_decode_error(gif::DecodingError::MemoryLimit, 10),
        ImageError::TooLarge { limit_pixels: 10 }
    );
    assert_eq!(
        webp_decode_error(image_webp::DecodingError::MemoryLimitExceeded, 10),
        ImageError::TooLarge { limit_pixels: 10 }
    );
    assert_eq!(
        webp_decode_error(
            image_webp::DecodingError::UnsupportedFeature("x".into()),
            10
        )
        .code(),
        2
    );

    // Tight builtin_limit allowance refuses BMP, GIF, animated GIF, and WebP cleanly.
    let bmp24 = encode_bmp(4, 4, 3, &gradient(4, 4, 3)).expect("bmp");
    let _ = crate::builtin_limit::with_allowance(8, || {
        assert_eq!(
            decode(&bmp24, NO_LIMIT).expect_err("bmp allowance").code(),
            3
        );
        assert_eq!(
            decode(GIF_ANIMATED_2X2, NO_LIMIT)
                .expect_err("gif allowance")
                .code(),
            3
        );
        assert_eq!(
            decode_gif_frames(GIF_ANIMATED_2X2, NO_LIMIT, 10)
                .expect_err("gif frames allowance")
                .code(),
            3
        );
        assert_eq!(
            decode(WEBP_LOSSLESS_RGB, NO_LIMIT)
                .expect_err("webp allowance")
                .code(),
            3
        );
        assert_eq!(
            gif_decode_error(gif::DecodingError::MemoryLimit, 10),
            ImageError::TooLarge { limit_pixels: 10 }
        );
        Ok(())
    });
    // Allowance large enough for frame 1 (16 bytes) but too small for 2 frames (32 bytes).
    let _ = crate::builtin_limit::with_allowance(20, || {
        assert_eq!(
            decode_gif_frames(GIF_ANIMATED_2X2, NO_LIMIT, 10)
                .expect_err("gif 2nd frame allowance")
                .code(),
            3
        );
        Ok(())
    });
}
