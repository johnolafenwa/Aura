use super::*;
use flate2::write::GzEncoder;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let unique = format!(
            "aura-archive-test-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }

    fn path_str(&self, name: &str) -> String {
        self.path.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn call(name: &str, args: Vec<Value>) -> Result<Value> {
    archive_host_function(name).expect("archive builtin")(args, None)
}

fn s(text: &str) -> Value {
    Value::string(text)
}

fn i(n: i64) -> Value {
    int_val(n)
}

fn b(flag: bool) -> Value {
    Value::Bool(flag)
}

fn bs(data: &[u8]) -> Value {
    bytes_val(data.to_vec())
}

fn as_tuple(val: Value) -> Vec<Value> {
    match val {
        Value::Tuple(t) => t.elements,
        other => panic!("expected tuple, got {other:?}"),
    }
}

fn as_i64(val: &Value) -> i64 {
    match val {
        Value::Int(n) => n.as_i128().unwrap() as i64,
        other => panic!("expected int, got {other:?}"),
    }
}

fn as_bool(val: &Value) -> bool {
    match val {
        Value::Bool(v) => *v,
        other => panic!("expected bool, got {other:?}"),
    }
}

fn as_str(val: &Value) -> &str {
    match val {
        Value::String(v) => v.as_str(),
        other => panic!("expected str, got {other:?}"),
    }
}

fn as_bytes(val: &Value) -> Vec<u8> {
    match val {
        Value::Vec(v) => v.elements.as_uint8().unwrap().to_vec(),
        other => panic!("expected bytes, got {other:?}"),
    }
}

fn as_int_list(val: &Value) -> Vec<i64> {
    match val {
        Value::Vec(v) => v.elements.iter().map(|e| as_i64(&e)).collect(),
        other => panic!("expected int list, got {other:?}"),
    }
}

fn as_str_list(val: &Value) -> Vec<String> {
    match val {
        Value::Vec(v) => v.elements.iter().map(|e| as_str(&e).to_string()).collect(),
        other => panic!("expected str list, got {other:?}"),
    }
}

/// Crafts a raw 512-byte tar header block with an arbitrary path/link/type/size.
fn raw_tar_entry(path: &str, entry_type: u8, link: &str, payload: &[u8]) -> Vec<u8> {
    let mut block = [0u8; 512];
    let pbytes = path.as_bytes();
    let plen = pbytes.len().min(100);
    block[..plen].copy_from_slice(&pbytes[..plen]);
    block[100..107].copy_from_slice(b"0000644");
    block[108..115].copy_from_slice(b"0000000");
    block[116..123].copy_from_slice(b"0000000");
    let size_oct = format!("{:011o}", payload.len());
    block[124..135].copy_from_slice(size_oct.as_bytes());
    block[136..147].copy_from_slice(b"00000000000");
    block[148..156].copy_from_slice(b"        ");
    block[156] = entry_type;
    let lbytes = link.as_bytes();
    let llen = lbytes.len().min(100);
    block[157..157 + llen].copy_from_slice(&lbytes[..llen]);
    block[257..263].copy_from_slice(b"ustar\0");
    block[263..265].copy_from_slice(b"00");
    let cksum: u32 = block.iter().map(|&c| u32::from(c)).sum();
    let cksum_oct = format!("{cksum:06o}\0 ");
    block[148..156].copy_from_slice(cksum_oct.as_bytes());

    let mut out = Vec::new();
    out.extend_from_slice(&block);
    out.extend_from_slice(payload);
    let pad = (512 - (payload.len() % 512)) % 512;
    out.extend(std::iter::repeat_n(0u8, pad));
    out
}

fn finish_raw_tar(mut entries: Vec<u8>) -> Vec<u8> {
    entries.extend(std::iter::repeat_n(0u8, 1024));
    entries
}

fn make_raw_zip(entries: &[(&str, &[u8], CompressionMethod, Option<u32>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for &(name, data, method, unix_mode) in entries {
            let mut opts = SimpleFileOptions::default().compression_method(method);
            if unix_mode == Some(0o120777) {
                writer
                    .add_symlink(name, std::str::from_utf8(data).unwrap(), opts)
                    .unwrap();
                continue;
            }
            if let Some(mode) = unix_mode {
                opts = opts.unix_permissions(mode);
            }
            if name.ends_with('/') && data.is_empty() && unix_mode.is_none() {
                writer.add_directory(name, opts).unwrap();
            } else {
                writer.start_file(name, opts).unwrap();
                writer.write_all(data).unwrap();
            }
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn zip_roundtrip_stored_deflate_add_file_streaming_and_extract() {
    let dir = TempDir::new("zip-roundtrip");
    let src_path = dir.path.join("big.bin");
    let big_payload: Vec<u8> = (0..(STREAM_CHUNK_BYTES * 2 + 137))
        .map(|idx| (idx % 251) as u8)
        .collect();
    fs::write(&src_path, &big_payload).unwrap();

    let zip_path = dir.path_str("archive.zip");
    let created = as_tuple(call("zip::__aura_create", vec![s(&zip_path)]).unwrap());
    assert_eq!(as_i64(&created[0]), 0);
    let w = as_i64(&created[1]);

    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_add_dir", vec![i(w), s("sub")]).unwrap())[0]),
        0
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_add_dir", vec![i(w), s("sub2/")]).unwrap())[0]),
        0
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "zip::__aura_writer_add_bytes",
                    vec![i(w), s("sub/hello.txt"), bs(b"hello world"), i(8)],
                )
                .unwrap()
            )[0]
        ),
        0
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "zip::__aura_writer_add_bytes",
                    vec![i(w), s("raw.bin"), bs(b"\xff\xfe"), i(0)],
                )
                .unwrap()
            )[0]
        ),
        0
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "zip::__aura_writer_add_file",
                    vec![i(w), s("big.bin"), s(&src_path.to_string_lossy()), i(8),],
                )
                .unwrap()
            )[0]
        ),
        0
    );
    // Unsupported write method code returns Unsupported (8)
    let bad_method = as_tuple(
        call(
            "zip::__aura_writer_add_bytes",
            vec![i(w), s("bad.bin"), bs(b"x"), i(99)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&bad_method[0]), 8);
    // Unsafe write name with NUL returns UnsafePath (4)
    let bad_name = as_tuple(
        call(
            "zip::__aura_writer_add_bytes",
            vec![i(w), s("a\0b"), bs(b"x"), i(0)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&bad_name[0]), 4);

    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_finish", vec![i(w)]).unwrap())[0]),
        0
    );
    // Finishing again returns Closed (9)
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_finish", vec![i(w)]).unwrap())[0]),
        9
    );

    // Open file-backed reader
    let opened = as_tuple(call("zip::__aura_open", vec![s(&zip_path)]).unwrap());
    assert_eq!(as_i64(&opened[0]), 0);
    let r = as_i64(&opened[1]);

    let entries = as_tuple(call("zip::__aura_entries", vec![i(r)]).unwrap());
    assert_eq!(as_i64(&entries[0]), 0);
    assert_eq!(
        as_str_list(&entries[1]),
        vec!["sub/", "sub2/", "sub/hello.txt", "raw.bin", "big.bin"]
    );
    let meta = as_int_list(&entries[2]);
    assert_eq!(meta.len(), 20);
    assert_eq!(meta[2], 1); // sub/ is_dir
    assert_eq!(meta[11], 8); // sub/hello.txt Deflate
    assert_eq!(meta[15], 0); // raw.bin Stored

    let txt = as_tuple(
        call(
            "zip::__aura_read_entry_string",
            vec![i(r), s("sub/hello.txt"), i(1024)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&txt[0]), 0);
    assert_eq!(as_str(&txt[1]), "hello world");

    // Non-UTF8 entry via read_entry_string returns InvalidArchive (2)
    let non_utf8 = as_tuple(
        call(
            "zip::__aura_read_entry_string",
            vec![i(r), s("raw.bin"), i(1024)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&non_utf8[0]), 2);

    // read_entry with tight max_bytes returns TooLarge (6)
    let too_big =
        as_tuple(call("zip::__aura_read_entry", vec![i(r), s("big.bin"), i(100)]).unwrap());
    assert_eq!(as_i64(&too_big[0]), 6);
    assert_eq!(as_i64(&too_big[2]), 100);

    // Missing entry returns NotFound (3)
    let missing = as_tuple(
        call(
            "zip::__aura_read_entry",
            vec![i(r), s("missing.txt"), i(1024)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&missing[0]), 3);

    // Streaming EntryReader in small chunks
    let opened_entry = as_tuple(call("zip::__aura_open_entry", vec![i(r), s("big.bin")]).unwrap());
    assert_eq!(as_i64(&opened_entry[0]), 0);
    let eh = as_i64(&opened_entry[1]);
    let mut collected = Vec::new();
    loop {
        let ch = as_tuple(call("zip::__aura_entry_read_chunk", vec![i(eh), i(4096)]).unwrap());
        assert_eq!(as_i64(&ch[0]), 0);
        if !as_bool(&ch[1]) {
            break;
        }
        collected.extend_from_slice(&as_bytes(&ch[2]));
    }
    assert_eq!(collected, big_payload);
    // Repeated read after EOF returns None cleanly
    let eof_again = as_tuple(call("zip::__aura_entry_read_chunk", vec![i(eh), i(16)]).unwrap());
    assert_eq!(as_i64(&eof_again[0]), 0);
    assert!(!as_bool(&eof_again[1]));
    call("zip::__aura_entry_close", vec![i(eh)]).unwrap();

    // EntryReader read_all on Stored entry
    let stored_entry = as_tuple(call("zip::__aura_open_entry", vec![i(r), s("raw.bin")]).unwrap());
    let seh = as_i64(&stored_entry[1]);
    let all = as_tuple(call("zip::__aura_entry_read_all", vec![i(seh), i(10)]).unwrap());
    assert_eq!(as_i64(&all[0]), 0);
    assert_eq!(as_bytes(&all[1]), vec![0xff, 0xfe]);
    call("zip::__aura_entry_close", vec![i(seh)]).unwrap();

    // Extract all
    let out_dir = dir.path_str("extracted");
    let extracted = as_tuple(
        call(
            "zip::__aura_extract_all",
            vec![
                i(r),
                s(&out_dir),
                i(10 * 1024 * 1024),
                i(100),
                i(10 * 1024 * 1024),
                b(false),
            ],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&extracted[0]), 0);
    let counts = as_int_list(&extracted[1]);
    assert_eq!(counts[0], 5);
    assert_eq!(counts[1], 3);
    assert_eq!(counts[2], 2);
    assert_eq!(counts[3], 0);
    assert_eq!(counts[4], (11 + 2 + big_payload.len()) as i64);
    assert_eq!(
        fs::read(dir.path.join("extracted").join("big.bin")).unwrap(),
        big_payload
    );

    call("zip::__aura_close_reader", vec![i(r)]).unwrap();
    // Operations on closed reader return Closed (9)
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_entries", vec![i(r)]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_read_entry", vec![i(r), s("a"), i(10)]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(
            &as_tuple(call("zip::__aura_read_entry_string", vec![i(r), s("a"), i(10)]).unwrap())[0]
        ),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_open_entry", vec![i(r), s("a")]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "zip::__aura_extract_all",
                    vec![i(r), s(&out_dir), i(100), i(10), i(100), b(false)],
                )
                .unwrap()
            )[0]
        ),
        9
    );
}

#[test]
fn zip_security_traversal_symlinks_bombs_and_corrupt_crc_skips_symlink_creation_without_windows_privilege(
) {
    let dir = TempDir::new("zip-security");

    // Path traversal variants
    for bad_path in [
        "../escape.txt",
        "/etc/passwd",
        "\\Windows\\win.ini",
        "C:\\evil.txt",
        "\\\\server\\share\\x",
        "a/../../escape.txt",
        "ok/bad\0name",
    ] {
        let zip_bytes = make_raw_zip(&[(bad_path, b"boom", CompressionMethod::Stored, None)]);
        let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&zip_bytes)]).unwrap())[1]);
        let out = dir.path_str("out_bad");
        let res = as_tuple(
            call(
                "zip::__aura_extract_all",
                vec![i(r), s(&out), i(1024), i(10), i(1024), b(false)],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&res[0]), 4, "expected UnsafePath for `{bad_path}`");
        call("zip::__aura_close_reader", vec![i(r)]).unwrap();
    }

    // Symlink in zip: rejected when allow_symlinks = false
    let symlink_mode = Some(0o120777);
    let safe_sym_zip = make_raw_zip(&[
        ("dir/target.txt", b"safe", CompressionMethod::Stored, None),
        (
            "dir/link",
            b"target.txt",
            CompressionMethod::Stored,
            symlink_mode,
        ),
    ]);
    let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&safe_sym_zip)]).unwrap())[1]);
    let out1 = dir.path_str("sym_blocked");
    let blocked = as_tuple(
        call(
            "zip::__aura_extract_all",
            vec![i(r), s(&out1), i(4096), i(10), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&blocked[0]), 5); // UnsafeLink
    assert_eq!(as_str(&blocked[3]), "dir/link");
    assert_eq!(as_str(&blocked[4]), "target.txt");

    if can_create_links(&dir) {
        // Allowed internal symlink when allow_symlinks = true
        let out2 = dir.path_str("sym_allowed");
        let allowed = as_tuple(
            call(
                "zip::__aura_extract_all",
                vec![i(r), s(&out2), i(4096), i(10), i(4096), b(true)],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&allowed[0]), 0);
        assert_eq!(as_int_list(&allowed[1])[3], 1); // 1 symlink
    }
    call("zip::__aura_close_reader", vec![i(r)]).unwrap();

    // Escaping symlink even with allow_symlinks = true
    for bad_target in ["../../etc/passwd", "/etc/passwd", "C:\\evil", ""] {
        let evil_sym = make_raw_zip(&[(
            "dir/link",
            bad_target.as_bytes(),
            CompressionMethod::Stored,
            symlink_mode,
        )]);
        let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&evil_sym)]).unwrap())[1]);
        let out = dir.path_str("sym_escape");
        let res = as_tuple(
            call(
                "zip::__aura_extract_all",
                vec![i(r), s(&out), i(4096), i(10), i(4096), b(true)],
            )
            .unwrap(),
        );
        assert_eq!(
            as_i64(&res[0]),
            5,
            "expected UnsafeLink for target `{bad_target}`"
        );
        call("zip::__aura_close_reader", vec![i(r)]).unwrap();
    }

    // Existing symlink inside target_dir is NEVER followed when extracting a file
    #[cfg(unix)]
    {
        let existing_out = dir.path.join("preexisting_sym");
        let outside = dir.path.join("outside_dir");
        fs::create_dir_all(&existing_out).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, existing_out.join("sub")).unwrap();

        let zip_bytes = make_raw_zip(&[("sub/pwn.txt", b"nope", CompressionMethod::Stored, None)]);
        let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&zip_bytes)]).unwrap())[1]);
        let res = as_tuple(
            call(
                "zip::__aura_extract_all",
                vec![
                    i(r),
                    s(&existing_out.to_string_lossy()),
                    i(4096),
                    i(10),
                    i(4096),
                    b(true),
                ],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&res[0]), 4); // UnsafePath
        assert!(!outside.join("pwn.txt").exists());
        call("zip::__aura_close_reader", vec![i(r)]).unwrap();
    }

    // Zip bomb: highly compressible zeros exceeding max_total_bytes and max_entry_bytes
    let zeros = vec![0u8; 256 * 1024];
    let bomb = make_raw_zip(&[
        ("a.bin", &zeros, CompressionMethod::Deflated, None),
        ("b.bin", &zeros, CompressionMethod::Deflated, None),
    ]);
    let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&bomb)]).unwrap())[1]);
    let out_bomb = dir.path_str("bomb_out");
    let res_entry = as_tuple(
        call(
            "zip::__aura_extract_all",
            vec![
                i(r),
                s(&out_bomb),
                i(1024 * 1024),
                i(10),
                i(64 * 1024),
                b(false),
            ],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res_entry[0]), 6); // TooLarge
    assert_eq!(as_i64(&res_entry[2]), 64 * 1024);
    assert!(!dir.path.join("bomb_out").join("a.bin").exists());

    let res_total = as_tuple(
        call(
            "zip::__aura_extract_all",
            vec![
                i(r),
                s(&out_bomb),
                i(300 * 1024),
                i(10),
                i(300 * 1024),
                b(false),
            ],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res_total[0]), 6);
    assert_eq!(as_i64(&res_total[2]), 300 * 1024);

    let res_entries = as_tuple(
        call(
            "zip::__aura_extract_all",
            vec![
                i(r),
                s(&out_bomb),
                i(1024 * 1024),
                i(1),
                i(1024 * 1024),
                b(false),
            ],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res_entries[0]), 7); // TooManyEntries
    assert_eq!(as_i64(&res_entries[2]), 1);
    call("zip::__aura_close_reader", vec![i(r)]).unwrap();

    // Corrupt stored payload byte -> CRC mismatch detected on streaming read
    let mut corrupt = make_raw_zip(&[("msg.txt", b"hello world", CompressionMethod::Stored, None)]);
    let pos = corrupt
        .windows(b"hello world".len())
        .position(|w| w == b"hello world")
        .unwrap();
    corrupt[pos] ^= 0xff;
    let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&corrupt)]).unwrap())[1]);
    let bad_crc =
        as_tuple(call("zip::__aura_read_entry", vec![i(r), s("msg.txt"), i(1024)]).unwrap());
    assert_eq!(as_i64(&bad_crc[0]), 2); // InvalidArchive
    call("zip::__aura_close_reader", vec![i(r)]).unwrap();
}

#[test]
fn tar_and_tar_gz_roundtrip_streaming_pax_gnu_and_security() {
    let dir = TempDir::new("tar-roundtrip");
    let src_path = dir.path.join("streamed.dat");
    let payload: Vec<u8> = (0..(STREAM_CHUNK_BYTES + 500))
        .map(|idx| (idx % 199) as u8)
        .collect();
    fs::write(&src_path, &payload).unwrap();

    for (gzip, filename) in [(false, "plain.tar"), (true, "compressed.tar.gz")] {
        let archive_path = dir.path_str(filename);
        let created =
            as_tuple(call("tar::__aura_create", vec![s(&archive_path), b(gzip), i(6)]).unwrap());
        assert_eq!(as_i64(&created[0]), 0);
        let w = as_i64(&created[1]);

        assert_eq!(
            as_i64(
                &as_tuple(call("tar::__aura_writer_add_dir", vec![i(w), s("docs")]).unwrap())[0]
            ),
            0
        );
        assert_eq!(
            as_i64(
                &as_tuple(
                    call(
                        "tar::__aura_writer_add_bytes",
                        vec![i(w), s("docs/note.txt"), bs(b"hello tar")],
                    )
                    .unwrap()
                )[0]
            ),
            0
        );
        assert_eq!(
            as_i64(
                &as_tuple(
                    call(
                        "tar::__aura_writer_add_file",
                        vec![i(w), s("docs/streamed.dat"), s(&src_path.to_string_lossy()),],
                    )
                    .unwrap()
                )[0]
            ),
            0
        );
        // Reject unsafe write path on tar writer
        let bad_w = as_tuple(
            call(
                "tar::__aura_writer_add_bytes",
                vec![i(w), s("../bad.txt"), bs(b"x")],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&bad_w[0]), 4);

        assert_eq!(
            as_i64(&as_tuple(call("tar::__aura_writer_finish", vec![i(w)]).unwrap())[0]),
            0
        );
        assert_eq!(
            as_i64(&as_tuple(call("tar::__aura_writer_finish", vec![i(w)]).unwrap())[0]),
            9
        );

        // Stream entries via next_entry + read_string + read_chunk
        let opened = as_tuple(call("tar::__aura_open", vec![s(&archive_path), b(gzip)]).unwrap());
        assert_eq!(as_i64(&opened[0]), 0);
        let r = as_i64(&opened[1]);

        let e1 = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
        assert_eq!(as_i64(&e1[0]), 0);
        assert!(as_bool(&e1[1]));
        assert_eq!(as_str(&e1[3]), "docs/");
        assert_eq!(as_i64(&e1[5]), 1); // is_dir
        let eh1 = as_i64(&e1[2]);

        let e2 = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
        assert_eq!(as_i64(&e2[0]), 0);
        assert_eq!(as_str(&e2[3]), "docs/note.txt");
        let eh2 = as_i64(&e2[2]);
        // Superseded entry handle eh1 must now return Closed (9)
        assert_eq!(
            as_i64(&as_tuple(call("tar::__aura_entry_read_all", vec![i(eh1), i(100)]).unwrap())[0]),
            9
        );
        let txt = as_tuple(call("tar::__aura_entry_read_string", vec![i(eh2), i(100)]).unwrap());
        assert_eq!(as_i64(&txt[0]), 0);
        assert_eq!(as_str(&txt[1]), "hello tar");

        let e3 = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
        assert_eq!(as_i64(&e3[0]), 0);
        assert_eq!(as_str(&e3[3]), "docs/streamed.dat");
        let eh3 = as_i64(&e3[2]);
        let mut streamed = Vec::new();
        loop {
            let ch = as_tuple(call("tar::__aura_entry_read_chunk", vec![i(eh3), i(8192)]).unwrap());
            assert_eq!(as_i64(&ch[0]), 0);
            if !as_bool(&ch[1]) {
                break;
            }
            streamed.extend_from_slice(&as_bytes(&ch[2]));
        }
        assert_eq!(streamed, payload);
        call("tar::__aura_entry_close", vec![i(eh3)]).unwrap();

        let eof = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
        assert_eq!(as_i64(&eof[0]), 0);
        assert!(!as_bool(&eof[1]));
        call("tar::__aura_close_reader", vec![i(r)]).unwrap();

        // entries() helper + extract_all()
        let r2 = as_i64(
            &as_tuple(call("tar::__aura_open", vec![s(&archive_path), b(gzip)]).unwrap())[1],
        );
        let listed = as_tuple(call("tar::__aura_entries", vec![i(r2)]).unwrap());
        assert_eq!(as_i64(&listed[0]), 0);
        assert_eq!(
            as_str_list(&listed[1]),
            vec!["docs/", "docs/note.txt", "docs/streamed.dat"]
        );
        call("tar::__aura_close_reader", vec![i(r2)]).unwrap();

        let r3 = as_i64(
            &as_tuple(call("tar::__aura_open", vec![s(&archive_path), b(gzip)]).unwrap())[1],
        );
        let out = dir.path_str(&format!("out_{gzip}"));
        let extracted = as_tuple(
            call(
                "tar::__aura_extract_all",
                vec![
                    i(r3),
                    s(&out),
                    i(10 * 1024 * 1024),
                    i(100),
                    i(10 * 1024 * 1024),
                    b(false),
                ],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&extracted[0]), 0);
        let counts = as_int_list(&extracted[1]);
        assert_eq!(counts[0], 3);
        assert_eq!(counts[1], 2);
        assert_eq!(counts[2], 1);
        assert_eq!(
            fs::read(dir.path.join(&out).join("docs").join("streamed.dat")).unwrap(),
            payload
        );
        call("tar::__aura_close_reader", vec![i(r3)]).unwrap();
    }
}

#[test]
fn tar_security_traversal_symlinks_hardlinks_pax_gnu_and_bombs_skips_symlink_creation_without_windows_privilege(
) {
    let dir = TempDir::new("tar-security");

    // Path traversal + root dot dir no-op + unsupported FIFO
    for bad in ["../escape", "/abs/path", "C:\\win", "a/../../escape"] {
        let raw = finish_raw_tar(raw_tar_entry(bad, b'0', "", b"bad"));
        let r =
            as_i64(&as_tuple(call("tar::__aura_open_bytes", vec![bs(&raw), b(false)]).unwrap())[1]);
        let out = dir.path_str("bad_path");
        let res = as_tuple(
            call(
                "tar::__aura_extract_all",
                vec![i(r), s(&out), i(4096), i(10), i(4096), b(false)],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&res[0]), 4, "expected UnsafePath for `{bad}`");
        call("tar::__aura_close_reader", vec![i(r)]).unwrap();
    }

    // `.` directory entry is safely skipped, regular file succeeds
    let mut dot_tar = raw_tar_entry("./", b'5', "", b"");
    dot_tar.extend_from_slice(&raw_tar_entry("./ok.txt", b'0', "", b"hi"));
    let dot_tar = finish_raw_tar(dot_tar);
    let r =
        as_i64(&as_tuple(call("tar::__aura_open_bytes", vec![bs(&dot_tar), b(false)]).unwrap())[1]);
    let out_dot = dir.path_str("dot_ok");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_dot), i(4096), i(10), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 0);
    assert_eq!(as_int_list(&res[1])[1], 1);
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Symlink & hardlink blocked by default, safe ones allowed when allow_symlinks = true
    let mut links_tar = raw_tar_entry("a/base.txt", b'0', "", b"hello");
    links_tar.extend_from_slice(&raw_tar_entry("a/sym", b'2', "base.txt", b""));
    links_tar.extend_from_slice(&raw_tar_entry("a/hard", b'1', "a/base.txt", b""));
    let links_tar = finish_raw_tar(links_tar);

    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&links_tar), b(false)]).unwrap())[1],
    );
    let out_no = dir.path_str("links_no");
    let blocked = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_no), i(4096), i(10), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&blocked[0]), 5); // UnsafeLink
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    if can_create_links(&dir) {
        let r = as_i64(
            &as_tuple(call("tar::__aura_open_bytes", vec![bs(&links_tar), b(false)]).unwrap())[1],
        );
        let out_yes = dir.path_str("links_yes");
        let allowed = as_tuple(
            call(
                "tar::__aura_extract_all",
                vec![i(r), s(&out_yes), i(4096), i(10), i(4096), b(true)],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&allowed[0]), 0);
        let counts = as_int_list(&allowed[1]);
        assert_eq!(counts[1], 2); // base + hardlink
        assert_eq!(counts[3], 1); // symlink
        call("tar::__aura_close_reader", vec![i(r)]).unwrap();
    }
    // Escaping hardlink rejected even with allow_symlinks = true
    let evil_hard = finish_raw_tar(raw_tar_entry("a/h", b'1', "../outside", b""));
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&evil_hard), b(false)]).unwrap())[1],
    );
    let out_eh = dir.path_str("evil_hard");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_eh), i(4096), i(10), i(4096), b(true)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 5);
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Unsupported FIFO entry returns Unsupported (8)
    let fifo_tar = finish_raw_tar(raw_tar_entry("pipe", b'6', "", b""));
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&fifo_tar), b(false)]).unwrap())[1],
    );
    let out_fifo = dir.path_str("fifo");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_fifo), i(4096), i(10), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 8);
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // GNU LongName ('L'), GNU LongLink ('K'), PAX ('x'), PAX global ('g')
    let long_name = format!("deep/{}.txt", "a".repeat(120));
    let mut ext_tar = raw_tar_entry(
        "././@LongLink",
        b'L',
        "",
        format!("{long_name}\0").as_bytes(),
    );
    ext_tar.extend_from_slice(&raw_tar_entry("truncated", b'0', "", b"long-ok"));
    let pax_record = "25 path=pax/override.txt\n";
    ext_tar.extend_from_slice(&raw_tar_entry("PaxHeader", b'x', "", pax_record.as_bytes()));
    ext_tar.extend_from_slice(&raw_tar_entry("ignored", b'0', "", b"pax-ok"));
    let global_record = "10 size=3\n";
    ext_tar.extend_from_slice(&raw_tar_entry("Global", b'g', "", global_record.as_bytes()));
    ext_tar.extend_from_slice(&raw_tar_entry("g.txt", b'0', "", b"xyz"));
    let ext_tar = finish_raw_tar(ext_tar);

    let r =
        as_i64(&as_tuple(call("tar::__aura_open_bytes", vec![bs(&ext_tar), b(false)]).unwrap())[1]);
    let listed = as_tuple(call("tar::__aura_entries", vec![i(r)]).unwrap());
    assert_eq!(as_i64(&listed[0]), 0);
    assert_eq!(
        as_str_list(&listed[1]),
        vec![
            long_name,
            "pax/override.txt".to_string(),
            "g.txt".to_string()
        ]
    );
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Tar.gz bomb exceeding max_total_bytes
    let zeros = vec![0u8; 200 * 1024];
    let raw_bomb = finish_raw_tar(raw_tar_entry("bomb.bin", b'0', "", &zeros));
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&raw_bomb).unwrap();
    let gz_bomb = enc.finish().unwrap();
    let r =
        as_i64(&as_tuple(call("tar::__aura_open_bytes", vec![bs(&gz_bomb), b(true)]).unwrap())[1]);
    let out_bomb = dir.path_str("tar_bomb");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![
                i(r),
                s(&out_bomb),
                i(32 * 1024),
                i(10),
                i(300 * 1024),
                b(false),
            ],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 6); // TooLarge
    assert!(!dir.path.join("tar_bomb").join("bomb.bin").exists());
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Corrupt tar checksum & truncated payload
    let mut bad_cksum = raw_tar_entry("a.txt", b'0', "", b"abc");
    bad_cksum[0] ^= 0x55;
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&bad_cksum), b(false)]).unwrap())[1],
    );
    let err = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
    assert_eq!(as_i64(&err[0]), 2); // InvalidArchive
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    let mut truncated = raw_tar_entry("a.txt", b'0', "", b"abcdef");
    truncated.truncate(514); // header + only 2 of 6 payload bytes
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&truncated), b(false)]).unwrap())[1],
    );
    let e = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
    let eh = as_i64(&e[2]);
    let read_err = as_tuple(call("tar::__aura_entry_read_all", vec![i(eh), i(100)]).unwrap());
    assert_eq!(as_i64(&read_err[0]), 2);
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();
}

#[test]
fn archive_host_validates_arguments_and_unknown_dispatch() {
    assert!(archive_host_function("zip::__aura_missing").is_none());
    assert!(archive_host_function("tar::__aura_missing").is_none());

    // Arity mismatch -> AU4001
    assert_eq!(call("zip::__aura_open", vec![]).unwrap_err().code, "AU4001");
    // Wrong arg types -> AU4001
    assert_eq!(
        call("zip::__aura_open", vec![i(1)]).unwrap_err().code,
        "AU4001"
    );
    assert_eq!(
        call("zip::__aura_entries", vec![s("x")]).unwrap_err().code,
        "AU4001"
    );
    assert_eq!(
        call("tar::__aura_open", vec![s("x"), i(1)])
            .unwrap_err()
            .code,
        "AU4001"
    );
    assert_eq!(
        call("zip::__aura_open_bytes", vec![s("x")])
            .unwrap_err()
            .code,
        "AU4001"
    );
    // Negative limit / invalid chunk size / invalid gzip level -> AU4001
    assert_eq!(
        call("zip::__aura_read_entry", vec![i(9999), s("a"), i(-1)])
            .unwrap_err()
            .code,
        "AU4001"
    );
    assert_eq!(
        call("zip::__aura_entry_read_chunk", vec![i(9999), i(0)])
            .unwrap_err()
            .code,
        "AU4001"
    );
    assert_eq!(
        call("tar::__aura_create", vec![s("out.tar.gz"), b(true), i(12)])
            .unwrap_err()
            .code,
        "AU4001"
    );

    // Closed writer / entry handles return Closed (9)
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "zip::__aura_writer_add_bytes",
                    vec![i(99999), s("a"), bs(b"x"), i(0)],
                )
                .unwrap()
            )[0]
        ),
        9
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "zip::__aura_writer_add_file",
                    vec![i(99999), s("a"), s("b"), i(0)],
                )
                .unwrap()
            )[0]
        ),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_add_dir", vec![i(99999), s("a")]).unwrap())[0]),
        9
    );
    call("zip::__aura_writer_close", vec![i(99999)]).unwrap();
    call("tar::__aura_writer_close", vec![i(99999)]).unwrap();
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "tar::__aura_writer_add_bytes",
                    vec![i(99999), s("a"), bs(b"x")]
                )
                .unwrap()
            )[0]
        ),
        9
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "tar::__aura_writer_add_file",
                    vec![i(99999), s("a"), s("b")]
                )
                .unwrap()
            )[0]
        ),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_writer_add_dir", vec![i(99999), s("a")]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_entries", vec![i(99999)]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(
            &as_tuple(
                call(
                    "tar::__aura_extract_all",
                    vec![i(99999), s("out"), i(100), i(10), i(100), b(false)],
                )
                .unwrap()
            )[0]
        ),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_entry_read_all", vec![i(99999), i(10)]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_entry_read_chunk", vec![i(99999), i(10)]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_entry_read_chunk", vec![i(99999), i(10)]).unwrap())[0]),
        9
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_entry_read_string", vec![i(99999), i(10)]).unwrap())[0]),
        9
    );
}

#[test]
fn archive_host_edge_cases_io_errors_links_pax_and_truncation_skips_symlink_creation_without_windows_privilege(
) {
    let dir = TempDir::new("edge-cases");

    // 1. ArchiveError::Io, map_zip_error variants, and zip_method_code
    assert_eq!(ArchiveError::from(io::Error::other("boom")).parts().0, 1);
    assert_eq!(
        map_zip_error(ZipError::Io(io::Error::other("io")), None)
            .parts()
            .0,
        1
    );
    assert_eq!(
        map_zip_error(ZipError::InvalidArchive("bad".into()), None)
            .parts()
            .0,
        2
    );
    assert_eq!(
        map_zip_error(ZipError::UnsupportedArchive("nope"), None)
            .parts()
            .0,
        8
    );
    assert_eq!(map_zip_error(ZipError::InvalidPassword, None).parts().0, 8);
    #[allow(deprecated)]
    {
        assert_eq!(zip_method_code(CompressionMethod::Unsupported(99)), 99);
    }

    // Missing paths produce Io (1)
    let missing = dir.path_str("does_not_exist.zip");
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_open", vec![s(&missing)]).unwrap())[0]),
        1
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_open", vec![s(&missing), b(false)]).unwrap())[0]),
        1
    );

    // 2. bytes_arg non-Uint8 fallback (Int64 list valid, out-of-range, and non-int)
    let valid_int_list = Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements: ListElements::Int64(vec![b'P' as i64, b'K' as i64].into()),
        str_view: Default::default(),
    });
    assert_eq!(
        bytes_arg(&[valid_int_list], 0, "test").unwrap(),
        vec![b'P', b'K']
    );
    let out_of_range = Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements: ListElements::Int64(vec![300].into()),
        str_view: Default::default(),
    });
    assert_eq!(
        bytes_arg(&[out_of_range], 0, "test").unwrap_err().code,
        "AU4001"
    );
    let non_int_list = Value::Vec(VecValue {
        element_type: SharedType::named("str"),
        elements: ListElements::from(vec![Value::string("bad")]),
        str_view: Default::default(),
    });
    assert_eq!(
        bytes_arg(&[non_int_list], 0, "test").unwrap_err().code,
        "AU4001"
    );

    // 3. ZipBackingReader EOF, SeekFrom::Current, negative seek, and read_all_bounded limit
    let sample_file = dir.path.join("backing.bin");
    fs::write(&sample_file, b"abcd").unwrap();
    let file_backing = ZipBacking::File {
        file: Arc::new(Mutex::new(File::open(&sample_file).unwrap())),
        len: 4,
    };
    let mut fr = file_backing.reader_at(4);
    let mut tmp = [0u8; 4];
    assert_eq!(fr.read(&mut tmp).unwrap(), 0);
    assert_eq!(fr.seek(SeekFrom::Current(-2)).unwrap(), 2);
    assert!(fr.seek(SeekFrom::Current(-10)).is_err());

    let bytes_backing = ZipBacking::Bytes(Arc::new(b"abcd".to_vec()));
    let mut br = bytes_backing.reader_at(4);
    assert_eq!(br.read(&mut tmp).unwrap(), 0);

    let too_big = read_all_bounded(Cursor::new(b"123456"), 4);
    assert!(matches!(too_big, Err(ArchiveError::TooLarge(4))));

    // 4. Path/symlink/directory filesystem conflict edge cases
    assert!(matches!(
        validate_extract_path(".", false),
        Err(ArchiveError::UnsafePath(_))
    ));
    assert!(matches!(
        ExtractionRoot::prepare(""),
        Err(ArchiveError::UnsafePath(_))
    ));
    let file_as_target = dir.path.join("not_a_dir");
    fs::write(&file_as_target, b"x").unwrap();
    assert!(matches!(
        ExtractionRoot::prepare(file_as_target.to_str().unwrap()),
        Err(ArchiveError::Io(_))
    ));

    let conflict_root = dir.path.join("conflicts");
    let root = ExtractionRoot::prepare(conflict_root.to_str().unwrap()).unwrap();
    fs::write(conflict_root.join("parent_file"), b"x").unwrap();
    assert!(matches!(
        root.output(
            &["parent_file".to_string(), "child.txt".to_string()],
            "parent_file/child.txt",
        ),
        Err(ArchiveError::Io(_))
    ));
    assert!(matches!(
        root.directory(&["parent_file".to_string()], "parent_file"),
        Err(ArchiveError::Io(_))
    ));
    fs::create_dir_all(conflict_root.join("existing_dir")).unwrap();
    assert!(root
        .directory(&["existing_dir".to_string()], "existing_dir",)
        .is_ok());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            conflict_root.join("existing_dir"),
            conflict_root.join("sym_dir"),
        )
        .unwrap();
        assert!(matches!(
            root.directory(&["sym_dir".to_string()], "sym_dir"),
            Err(ArchiveError::UnsafePath(_))
        ));
        std::os::unix::fs::symlink(
            conflict_root.join("parent_file"),
            conflict_root.join("sym_leaf"),
        )
        .unwrap();
        assert!(matches!(
            ensure_leaf_not_symlink(&conflict_root.join("sym_leaf"), "sym_leaf"),
            Err(ArchiveError::UnsafePath(_))
        ));
    }

    // 5. ZIP edge cases: dot dir skip, symlink overwrite when allow_symlinks=true,
    // non-UTF-8 symlink target, add_dir trailing slash, unsupported method in zip header
    if can_create_links(&dir) {
        let dot_zip = make_raw_zip(&[
            ("./", b"", CompressionMethod::Stored, None),
            ("base.txt", b"hello", CompressionMethod::Stored, None),
            (
                "link.txt",
                b"base.txt",
                CompressionMethod::Stored,
                Some(0o120777),
            ),
        ]);
        let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&dot_zip)]).unwrap())[1]);
        let zip_out = dir.path.join("zip_overwrite");
        fs::create_dir_all(&zip_out).unwrap();
        fs::write(zip_out.join("link.txt"), b"old").unwrap();
        let res = as_tuple(
            call(
                "zip::__aura_extract_all",
                vec![
                    i(r),
                    s(zip_out.to_str().unwrap()),
                    i(4096),
                    i(10),
                    i(4096),
                    b(true),
                ],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&res[0]), 0);
        assert_eq!(as_int_list(&res[1])[3], 1);
        call("zip::__aura_close_reader", vec![i(r)]).unwrap();
    }
    // Non-UTF-8 symlink target in zip
    let mut bad_utf8_zip = {
        let cursor = Cursor::new(Vec::new());
        let mut writer = ZipWriter::new(cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.add_symlink("badlink", "abc", opts).unwrap();
        writer.finish().unwrap().into_inner()
    };
    if let Some(pos) = bad_utf8_zip.windows(3).position(|w| w == b"abc") {
        bad_utf8_zip[pos] = 0xff;
    }
    let r = as_i64(&as_tuple(call("zip::__aura_open_bytes", vec![bs(&bad_utf8_zip)]).unwrap())[1]);
    let bad_utf8_out = dir.path_str("bad_utf8_zip");
    let res = as_tuple(
        call(
            "zip::__aura_extract_all",
            vec![i(r), s(&bad_utf8_out), i(4096), i(10), i(4096), b(true)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 2); // InvalidArchive (bad CRC or UTF-8)
    call("zip::__aura_close_reader", vec![i(r)]).unwrap();

    // ZIP writer add_dir with trailing slash
    let zip_slash_path = dir.path_str("slash.zip");
    let w = as_i64(&as_tuple(call("zip::__aura_create", vec![s(&zip_slash_path)]).unwrap())[1]);
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_add_dir", vec![i(w), s("sub/")]).unwrap())[0]),
        0
    );
    assert_eq!(
        as_i64(&as_tuple(call("zip::__aura_writer_finish", vec![i(w)]).unwrap())[0]),
        0
    );

    // 6. TAR edge cases: GNU LongLink ('K'), PAX linkpath + unknown key + malformed PAX,
    // oversized metadata, truncated metadata/header/payload, TooManyEntries, TooLarge,
    // hardlink with allow_symlinks=false and empty target, overwriting files with links,
    // add_dir trailing slash, next_entry after EOF, close_reader with active entry.
    let mut gnu_k_tar = raw_tar_entry("././@LongLink", b'K', "", b"base.txt\0");
    gnu_k_tar.extend_from_slice(&raw_tar_entry("a/klink", b'2', "short", b""));
    let pax_link_rec = "21 linkpath=base.txt\n14 custom=val\n";
    gnu_k_tar.extend_from_slice(&raw_tar_entry("PaxLink", b'x', "", pax_link_rec.as_bytes()));
    gnu_k_tar.extend_from_slice(&raw_tar_entry("a/plink", b'2', "ignored", b""));
    let gnu_k_tar = finish_raw_tar(gnu_k_tar);

    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&gnu_k_tar), b(false)]).unwrap())[1],
    );
    let listed = as_tuple(call("tar::__aura_entries", vec![i(r)]).unwrap());
    assert_eq!(as_i64(&listed[0]), 0);
    assert_eq!(
        as_str_list(&listed[2]),
        vec!["base.txt".to_string(), "base.txt".to_string()]
    );
    // Calling next_entry again after EOF returns found=false cleanly
    let after_eof = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
    assert_eq!(as_i64(&after_eof[0]), 0);
    assert_eq!(after_eof[1], Value::Bool(false));
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Malformed PAX records & oversized / truncated metadata
    let mut pax_out = PaxOverrides::default();
    assert!(matches!(
        parse_pax_records(b"no_space_here", &mut pax_out),
        Err(ArchiveError::InvalidArchive(_))
    ));
    assert!(matches!(
        parse_pax_records(b"999 a=b\n", &mut pax_out),
        Err(ArchiveError::InvalidArchive(_))
    ));
    assert!(matches!(
        read_tar_metadata_block(
            &mut Cursor::new(Vec::<u8>::new()),
            MAX_TAR_METADATA_BYTES + 1
        ),
        Err(ArchiveError::TooLarge(_))
    ));
    assert!(matches!(
        read_tar_metadata_block(&mut Cursor::new(b"ab"), 10),
        Err(ArchiveError::InvalidArchive(_))
    ));
    assert!(matches!(
        read_exact_or_eof(&mut Cursor::new(b"partial"), &mut [0u8; 512]),
        Err(ArchiveError::InvalidArchive(_))
    ));
    assert!(matches!(
        read_exact_or_eof(&mut Cursor::new(b""), &mut [0u8; 512]),
        Ok(false)
    ));
    assert!(matches!(
        skip_exact(&mut Cursor::new(b"short"), 100),
        Err(ArchiveError::InvalidArchive(_))
    ));

    // TAR extract_all: TooManyEntries, hardlink rejected when allow_symlinks=false,
    // hardlink empty target rejected when allow_symlinks=true, symlink & hardlink overwrite
    let mut multi_tar = raw_tar_entry("one.txt", b'0', "", b"1");
    multi_tar.extend_from_slice(&raw_tar_entry("two.txt", b'0', "", b"2"));
    let multi_tar = finish_raw_tar(multi_tar);
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&multi_tar), b(false)]).unwrap())[1],
    );
    let out_many = dir.path_str("tar_many");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_many), i(4096), i(1), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 7); // TooManyEntries
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Hardlink blocked when allow_symlinks = false
    let hard_only = finish_raw_tar(raw_tar_entry("h.txt", b'1', "base.txt", b""));
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&hard_only), b(false)]).unwrap())[1],
    );
    let out_hl = dir.path_str("tar_hl_no");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_hl), i(4096), i(10), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 5); // UnsafeLink
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // Symlink + hardlink overwriting existing files when allow_symlinks = true
    let mut ow_tar = raw_tar_entry("base.txt", b'0', "", b"payload");
    ow_tar.extend_from_slice(&raw_tar_entry("sym.txt", b'2', "base.txt", b""));
    ow_tar.extend_from_slice(&raw_tar_entry("hard.txt", b'1', "base.txt", b""));
    let ow_tar = finish_raw_tar(ow_tar);
    if can_create_links(&dir) {
        let out_ow = dir.path.join("tar_ow");
        fs::create_dir_all(&out_ow).unwrap();
        fs::write(out_ow.join("sym.txt"), b"old1").unwrap();
        fs::write(out_ow.join("hard.txt"), b"old2").unwrap();
        let r = as_i64(
            &as_tuple(call("tar::__aura_open_bytes", vec![bs(&ow_tar), b(false)]).unwrap())[1],
        );
        let res = as_tuple(
            call(
                "tar::__aura_extract_all",
                vec![
                    i(r),
                    s(out_ow.to_str().unwrap()),
                    i(4096),
                    i(10),
                    i(4096),
                    b(true),
                ],
            )
            .unwrap(),
        );
        assert_eq!(as_i64(&res[0]), 0);
        call("tar::__aura_close_reader", vec![i(r)]).unwrap();
    }
    // Truncated tar payload during extract_all
    let mut trunc_extract = raw_tar_entry("big.txt", b'0', "", b"0123456789");
    trunc_extract.truncate(515);
    let r = as_i64(
        &as_tuple(call("tar::__aura_open_bytes", vec![bs(&trunc_extract), b(false)]).unwrap())[1],
    );
    let out_trunc = dir.path_str("tar_trunc");
    let res = as_tuple(
        call(
            "tar::__aura_extract_all",
            vec![i(r), s(&out_trunc), i(4096), i(10), i(4096), b(false)],
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&res[0]), 2); // InvalidArchive
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();

    // TAR read_entry_all TooLarge, closed entry after close_reader, and add_dir trailing slash
    let r =
        as_i64(&as_tuple(call("tar::__aura_open_bytes", vec![bs(&ow_tar), b(false)]).unwrap())[1]);
    let e = as_tuple(call("tar::__aura_next_entry", vec![i(r)]).unwrap());
    let eh = as_i64(&e[2]);
    let too_large = as_tuple(call("tar::__aura_entry_read_all", vec![i(eh), i(2)]).unwrap());
    assert_eq!(as_i64(&too_large[0]), 6); // TooLarge
                                          // Closing reader invalidates its active entry handle
    call("tar::__aura_close_reader", vec![i(r)]).unwrap();
    let after_close = as_tuple(call("tar::__aura_entry_read_chunk", vec![i(eh), i(4)]).unwrap());
    assert_eq!(as_i64(&after_close[0]), 9); // Closed

    let tar_slash_path = dir.path_str("slash.tar");
    let w = as_i64(
        &as_tuple(
            call(
                "tar::__aura_create",
                vec![s(&tar_slash_path), b(false), i(0)],
            )
            .unwrap(),
        )[1],
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_writer_add_dir", vec![i(w), s("sub/")]).unwrap())[0]),
        0
    );
    assert_eq!(
        as_i64(&as_tuple(call("tar::__aura_writer_finish", vec![i(w)]).unwrap())[0]),
        0
    );
}

#[path = "zstd_tests.rs"]
mod zstd_tests;

fn extract_with_links(dir: &TempDir, format: &str, bytes: &[u8]) -> Vec<Value> {
    let mut args = vec![bs(bytes)];
    if format == "tar" {
        args.push(b(false));
    }
    let opened = as_tuple(call(&format!("{format}::__aura_open_bytes"), args).unwrap());
    assert_eq!(as_i64(&opened[0]), 0);
    let reader = as_i64(&opened[1]);
    let result = as_tuple(
        call(
            &format!("{format}::__aura_extract_all"),
            vec![
                i(reader),
                s(&dir.path_str("out")),
                i(4096),
                i(10),
                i(4096),
                b(true),
            ],
        )
        .unwrap(),
    );
    call(&format!("{format}::__aura_close_reader"), vec![i(reader)]).unwrap();
    result
}

fn can_create_links(dir: &TempDir) -> bool {
    #[cfg(not(windows))]
    let _ = dir;
    #[cfg(windows)]
    {
        let probe = dir.path.join("probe");
        match std::os::windows::fs::symlink_file("relative", &probe) {
            Ok(()) => fs::remove_file(probe).unwrap(),
            Err(error) if error.raw_os_error() == Some(1314) => return false,
            Err(error) => panic!("symlink probe failed: {error}"),
        }
    }
    true
}

#[test]
fn zip_writes_inside_folder_through_link_skips_without_windows_privilege() {
    let dir = TempDir::new("zip-directory");
    if !can_create_links(&dir) {
        return;
    }
    let folder = dir.path.join("out").join("data");
    fs::create_dir_all(&folder).unwrap();
    let bytes = make_raw_zip(&[
        ("alias", b"data", CompressionMethod::Stored, Some(0o120777)),
        ("alias/file", b"contents", CompressionMethod::Stored, None),
    ]);
    let result = extract_with_links(&dir, "zip", &bytes);
    assert_eq!(as_i64(&result[0]), 0);
    assert_eq!(fs::read(folder.join("file")).unwrap(), b"contents");
    assert_eq!(
        fs::read(dir.path.join("out").join("alias").join("file")).unwrap(),
        b"contents"
    );
}

#[test]
fn tar_resolves_chain_and_hard_link_skips_without_windows_privilege() {
    let dir = TempDir::new("tar-chain");
    if !can_create_links(&dir) {
        return;
    }
    let mut bytes = raw_tar_entry("data", b'0', "", b"one");
    bytes.extend(raw_tar_entry("sub/link", b'2', "../data", b""));
    bytes.extend(raw_tar_entry("alias", b'2', "sub/link", b""));
    bytes.extend(raw_tar_entry("hard", b'1', "alias", b""));
    bytes.extend(raw_tar_entry("alias", b'0', "", b"two"));
    let result = extract_with_links(&dir, "tar", &finish_raw_tar(bytes));
    assert_eq!(as_i64(&result[0]), 0);
    for name in ["data", "hard", "alias"] {
        assert_eq!(fs::read(dir.path.join("out").join(name)).unwrap(), b"two");
    }
}

#[test]
fn zip_checks_parent_after_link_resolution_skips_without_windows_privilege() {
    let dir = TempDir::new("zip-parent");
    if !can_create_links(&dir) {
        return;
    }
    let bytes = make_raw_zip(&[
        ("folder", b".", CompressionMethod::Stored, Some(0o120777)),
        (
            "alias",
            b"folder/../data",
            CompressionMethod::Stored,
            Some(0o120777),
        ),
    ]);
    let result = extract_with_links(&dir, "zip", &bytes);
    assert_eq!(as_i64(&result[0]), 5);
    assert_eq!(as_str(&result[3]), "alias");
    assert!(!dir.path.join("out").join("alias").is_symlink());
}

#[test]
fn tar_checks_existing_targets_skips_without_windows_privilege() {
    let dir = TempDir::new("tar-existing");
    if !can_create_links(&dir) {
        return;
    }
    let folder = dir.path.join("out");
    fs::create_dir(&folder).unwrap();
    fs::write(dir.path.join("data"), b"old").unwrap();
    let target = Path::new("..").join("data");
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, folder.join("old")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(target, folder.join("old")).unwrap();
    for kind in [b'1', b'2'] {
        let data = finish_raw_tar(raw_tar_entry("entry", kind, "old", b""));
        let result = extract_with_links(&dir, "tar", &data);
        assert_eq!(as_i64(&result[0]), 5);
        assert_eq!(as_str(&result[3]), "entry");
        assert_eq!(as_str(&result[4]), "old");
        assert!(!folder.join("entry").exists());
    }
}

#[test]
fn tar_rejects_absolute_and_parent_link_targets_without_creating_links() {
    let dir = TempDir::new("tar-paths");
    for kind in [b'1', b'2'] {
        for target in ["../data", "/data", "C:\\data"] {
            let data = finish_raw_tar(raw_tar_entry("entry", kind, target, b""));
            let result = extract_with_links(&dir, "tar", &data);
            assert_eq!(as_i64(&result[0]), 5);
            assert_eq!(as_str(&result[3]), "entry");
            assert_eq!(as_str(&result[4]), target);
        }
    }
}

#[test]
fn tar_checks_link_destination_and_chain_limit_skips_without_windows_privilege() {
    let dir = TempDir::new("tar-limit");
    if !can_create_links(&dir) {
        return;
    }
    let mut root = ExtractionRoot::prepare(&dir.path_str("out")).unwrap();
    let mut previous = "data".to_owned();
    for n in 0..41 {
        let name = format!("link{n}");
        root.symlink(std::slice::from_ref(&name), &name, &previous)
            .unwrap();
        previous = name;
    }
    assert!(matches!(
        root.output(&[previous], "link40"),
        Err(ArchiveError::UnsafePath(path)) if path == "link40"
    ));

    let mut bytes = raw_tar_entry("folder", b'2', ".", b"");
    bytes.extend(raw_tar_entry("folder/alias", b'2', "../data", b""));
    let result = extract_with_links(&dir, "tar", &finish_raw_tar(bytes));
    assert_eq!(as_i64(&result[0]), 5);
    assert_eq!(as_str(&result[3]), "folder/alias");
}

#[test]
fn tar_rejects_a_link_cycle_skips_without_windows_privilege() {
    let dir = TempDir::new("tar-cycle");
    if !can_create_links(&dir) {
        return;
    }
    let mut bytes = raw_tar_entry("first", b'2', "second", b"");
    bytes.extend(raw_tar_entry("second", b'2', "first", b""));
    let result = extract_with_links(&dir, "tar", &finish_raw_tar(bytes));
    assert_eq!(as_i64(&result[0]), 5);
    assert_eq!(as_str(&result[3]), "second");
}
