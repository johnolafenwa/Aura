use super::*;

fn invoke(name: &str, args: Vec<Value>) -> Vec<Value> {
    as_tuple(call(name, args).unwrap())
}

fn success(name: &str, args: Vec<Value>) -> Vec<Value> {
    let result = invoke(name, args);
    assert_eq!(as_i64(&result[0]), 0, "{name}: {result:?}");
    result
}

fn pack(data: &[u8], level: i64) -> Vec<u8> {
    as_bytes(&call("zstd::compress", vec![bs(data), i(level)]).unwrap())
}

fn decode(data: &[u8], limit: i64) -> Vec<Value> {
    invoke("zstd::__aura_decompress", vec![bs(data), i(limit)])
}

#[test]
fn zstd_frames_are_bounded_across_members_and_reject_invalid_data() {
    // RFC 8878 frame with a single raw, final block of three bytes.
    let raw = [0x28, 0xb5, 0x2f, 0xfd, 0x20, 3, 25, 0, 0, 1, 2, 3];
    assert_eq!(as_bytes(&decode(&raw, 3)[1]), [1, 2, 3]);
    // A 256 MiB window exceeds the limit even with an empty final block.
    let oversized_window = [0x28, 0xb5, 0x2f, 0xfd, 0, 0x90, 1, 0, 0];
    assert_eq!(as_i64(&decode(&oversized_window, 0)[0]), 2);
    assert_eq!(as_i64(&decode(&pack(b"", 1), 0)[0]), 0);
    let mut frames = pack(b"first", 3);
    assert_eq!(&frames[..4], &raw[..4]);
    frames.extend(pack(b"second", 19));
    assert_eq!(as_bytes(&decode(&frames, 11)[1]), b"firstsecond");
    let too_large = decode(&frames, 10);
    assert_eq!(as_i64(&too_large[0]), 6);
    assert_eq!(as_i64(&too_large[2]), 10);
    assert!(matches!(&too_large[1], Value::Vec(list) if list.elements.is_empty()));
    assert_eq!(as_i64(&decode(&pack(&vec![7; 1 << 20], 1), 4)[0]), 6);
    for data in [&[][..], b"bad", &frames[..frames.len() - 1], &raw[..10]] {
        assert_eq!(as_i64(&decode(data, 1024)[0]), 2);
    }
    frames.extend(b"junk");
    assert_eq!(as_i64(&decode(&frames, 100)[0]), 2);
    for level in [0, 20, i64::MAX] {
        assert!(call("zstd::compress", vec![bs(b""), i(level)]).is_err());
    }
    assert!(call("zstd::__aura_decompress", vec![bs(&raw), i(-1)]).is_err());
}

#[test]
fn zstd_file_streams_keep_the_limit_between_reads() {
    let dir = TempDir::new("zstd");
    let file = dir.path_str("text.zst");
    let writer = as_i64(&success("zstd::__aura_create", vec![s(&file), i(3)])[1]);
    for part in [b"abc", b"def"] {
        success("zstd::__aura_write", vec![i(writer), bs(part)]);
    }
    success("zstd::__aura_finish", vec![i(writer)]);
    assert_eq!(
        as_i64(&invoke("zstd::__aura_finish", vec![i(writer)])[0]),
        9
    );
    for limit in [5, 6] {
        let reader = as_i64(&success("zstd::__aura_open", vec![s(&file), i(limit)])[1]);
        let mut output = Vec::new();
        loop {
            let chunk = invoke("zstd::__aura_read_chunk", vec![i(reader), i(2)]);
            if !as_bool(&chunk[1]) {
                assert_eq!(as_i64(&chunk[0]), if limit == 5 { 6 } else { 0 });
                break;
            }
            output.extend(as_bytes(&chunk[2]));
        }
        assert_eq!(output, &b"abcdef"[..limit as usize]);
        call("zstd::__aura_close", vec![i(reader)]).unwrap();
        assert_eq!(
            as_i64(&invoke("zstd::__aura_read_chunk", vec![i(reader), i(1)])[0]),
            9
        );
    }
}

#[test]
fn zstd_tar_streams_files_and_bytes_and_validates_the_frame_trailer() {
    let dir = TempDir::new("tar-zst");
    let file = dir.path_str("bundle.tar.zst");
    let writer = as_i64(&success("tar::__aura_create_zst", vec![s(&file), i(3)])[1]);
    success(
        "tar::__aura_writer_add_bytes",
        vec![i(writer), s("record"), bs(b"data")],
    );
    success("tar::__aura_writer_finish", vec![i(writer)]);
    let bytes = fs::read(&file).unwrap();
    assert_eq!(as_bytes(&decode(&bytes, 2048)[1]).len(), 2048);
    let reader = as_i64(&success("tar::__aura_open_zst", vec![s(&file), i(2048)])[1]);
    let entry = success("tar::__aura_next_entry", vec![i(reader)]);
    assert_eq!(as_str(&entry[3]), "record");
    let id = as_i64(&entry[2]);
    let payload = success("tar::__aura_entry_read_all", vec![i(id), i(4)]);
    assert_eq!(as_bytes(&payload[1]), b"data");
    call("tar::__aura_close_reader", vec![i(reader)]).unwrap();
    let mut corrupt = bytes.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    for (frame, limit, status) in [
        (&corrupt[..], 2048, 2),
        (&bytes[..], 2048, 0),
        (&bytes[..], 2047, 2),
        (&bytes[..bytes.len() - 1], 2048, 2),
        (b"invalid", 2048, 2),
    ] {
        let reader = as_i64(&success("tar::__aura_open_zst_bytes", vec![bs(frame), i(limit)])[1]);
        let entries = invoke("tar::__aura_entries", vec![i(reader)]);
        assert_eq!(as_i64(&entries[0]), status);
        call("tar::__aura_close_reader", vec![i(reader)]).unwrap();
    }
}

#[test]
fn zstd_file_errors_and_decoder_budget_are_reported() {
    let dir = TempDir::new("zstd-errors");
    let file = dir.path_str("bad.zst");
    assert_eq!(
        as_i64(&invoke("zstd::__aura_open", vec![s(&file), i(1)])[0]),
        1
    );
    fs::write(&file, b"invalid").unwrap();
    assert!(call("zstd::__aura_create", vec![s(&file), i(20)]).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"invalid");
    let reader = as_i64(&success("zstd::__aura_open", vec![s(&file), i(1)])[1]);
    assert!(call("zstd::__aura_read_chunk", vec![i(reader), i(0)]).is_err());
    assert_eq!(
        as_i64(&invoke("zstd::__aura_read_chunk", vec![i(reader), i(1)])[0]),
        2
    );
    call("zstd::__aura_close", vec![i(reader)]).unwrap();
    let data = pack(b"hello", 1);
    let err = crate::builtin_limit::with_allowance(4, || {
        call("zstd::__aura_decompress", vec![bs(&data), i(5)])
    })
    .unwrap_err();
    assert_eq!(err.code, "AU3028");
}
