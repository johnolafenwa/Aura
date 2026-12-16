use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "aura-fs-host-{label}-{}-{stamp}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp dir created");
        Self { path }
    }

    fn path_str(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    fn child(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn child_str(&self, name: &str) -> String {
        self.child(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fn make_writable(dir: &std::path::Path) {
                if let Ok(meta) = fs::symlink_metadata(dir) {
                    if meta.file_type().is_symlink() {
                        return;
                    }
                    if meta.is_dir() {
                        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
                        if let Ok(entries) = fs::read_dir(dir) {
                            for entry in entries.flatten() {
                                make_writable(&entry.path());
                            }
                        }
                    } else {
                        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o644));
                    }
                }
            }
            make_writable(&self.path);
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn s(value: &str) -> Value {
    Value::string(value.to_string())
}

fn i(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

fn u8v(value: u8) -> Value {
    Value::Int(
        IntegerValue::from_typed_unsigned(u128::from(value), IntegerKind::Uint8)
            .expect("u8 fits uint8"),
    )
}

fn b(value: bool) -> Value {
    Value::Bool(value)
}

fn bytes_val(bytes: &[u8]) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::from_uint8(bytes.to_vec()),
        str_view: Default::default(),
    })
}

fn unwrap_ok(value: Value) -> Value {
    match value {
        Value::EnumVariant(variant)
            if variant.enum_name.as_str() == "Result" && variant.variant_name.as_str() == "Ok" =>
        {
            variant.payloads[0].clone()
        }
        other => panic!("expected Result.Ok, found {}", other.render()),
    }
}

fn unwrap_err_variant(value: Value) -> String {
    match value {
        Value::EnumVariant(variant)
            if variant.enum_name.as_str() == "Result" && variant.variant_name.as_str() == "Err" =>
        {
            match &variant.payloads[0] {
                Value::EnumVariant(err) if err.enum_name.as_str() == "io.Error" => {
                    err.variant_name.to_string()
                }
                other => panic!("expected io.Error payload, found {}", other.render()),
            }
        }
        other => panic!("expected Result.Err, found {}", other.render()),
    }
}

fn as_i64(value: &Value) -> i64 {
    match value {
        Value::Int(int) => int
            .as_i128()
            .and_then(|v| i64::try_from(v).ok())
            .expect("expected int64"),
        other => panic!("expected int64, found {}", other.render()),
    }
}

fn as_u8(value: &Value) -> u8 {
    match value {
        Value::Int(int) => int
            .as_i128()
            .and_then(|v| u8::try_from(v).ok())
            .expect("expected uint8"),
        other => panic!("expected uint8, found {}", other.render()),
    }
}

fn as_bool(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("expected bool, found {}", other.render()),
    }
}

fn as_bytes(value: &Value) -> Vec<u8> {
    match value {
        Value::Vec(vec) => {
            if vec.elements.is_empty() {
                Vec::new()
            } else {
                vec.elements
                    .as_uint8()
                    .expect("expected uint8 list")
                    .to_vec()
            }
        }
        other => panic!("expected list[uint8], found {}", other.render()),
    }
}

fn as_strings(value: &Value) -> Vec<String> {
    match value {
        Value::Vec(vec) => vec
            .elements
            .iter()
            .map(|item| match item.as_ref() {
                Value::String(text) => text.to_string(),
                other => panic!("expected str element, found {}", other.render()),
            })
            .collect(),
        other => panic!("expected list[str], found {}", other.render()),
    }
}

fn as_tuple(value: Value) -> Vec<Value> {
    match value {
        Value::Tuple(tuple) => tuple.elements,
        other => panic!("expected tuple, found {}", other.render()),
    }
}

#[test]
fn fs_host_function_registry_resolves_all_builtins() {
    for name in [
        "fs::__aura_truncate",
        "fs::__aura_metadata",
        "fs::__aura_permissions",
        "fs::__aura_set_permissions",
        "fs::__aura_create_dir_all",
        "fs::__aura_remove_dir",
        "fs::__aura_remove_dir_all",
        "fs::__aura_copy_file",
        "fs::__aura_copy_dir",
        "fs::__aura_walk",
        "fs::__aura_mmap_open",
        "fs::__aura_mmap_len",
        "fs::__aura_mmap_get",
        "fs::__aura_mmap_read_slice",
        "fs::__aura_mmap_to_bytes",
        "fs::__aura_mmap_set",
        "fs::__aura_mmap_write_slice",
        "fs::__aura_mmap_flush",
        "fs::__aura_mmap_close",
        "fs::__aura_watch",
        "fs::__aura_watcher_next",
        "fs::__aura_watcher_try_next",
        "fs::__aura_watcher_close",
    ] {
        assert!(
            fs_host_function(name).is_some(),
            "missing fs host builtin `{name}`"
        );
    }
    assert!(fs_host_function("fs::__aura_missing").is_none());
    assert!(fs_host_function("other::fn").is_none());
}

#[test]
fn truncate_shrinks_extends_and_rejects_invalid_inputs() {
    let dir = TempDir::new("truncate");
    let file = dir.child("data.bin");
    fs::write(&file, b"hello world").unwrap();
    let path = file.to_string_lossy().into_owned();

    // Shrink
    let res = host_fs_truncate(vec![s(&path), i(5)], None).unwrap();
    assert!(matches!(unwrap_ok(res), Value::Unit));
    assert_eq!(fs::read(&file).unwrap(), b"hello");

    // Extend with zero fill
    let res = host_fs_truncate(vec![s(&path), i(8)], None).unwrap();
    assert!(matches!(unwrap_ok(res), Value::Unit));
    assert_eq!(fs::read(&file).unwrap(), b"hello\0\0\0");

    // Truncate to zero
    let res = host_fs_truncate(vec![s(&path), i(0)], None).unwrap();
    assert!(matches!(unwrap_ok(res), Value::Unit));
    assert_eq!(fs::read(&file).unwrap(), b"");

    // Negative size -> InvalidInput
    let res = host_fs_truncate(vec![s(&path), i(-1)], None).unwrap();
    assert_eq!(unwrap_err_variant(res), "InvalidInput");

    // Missing file -> NotFound
    let missing = dir.child_str("missing.bin");
    let res = host_fs_truncate(vec![s(&missing), i(4)], None).unwrap();
    assert_eq!(unwrap_err_variant(res), "NotFound");

    // Wrong arity/types -> AU4001
    assert_eq!(
        host_fs_truncate(vec![s(&path)], None).unwrap_err().code,
        "AU4001"
    );
    assert_eq!(
        host_fs_truncate(vec![i(1), i(2)], None).unwrap_err().code,
        "AU4001"
    );
    assert_eq!(
        host_fs_truncate(vec![s(&path), s("5")], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
}

#[test]
fn metadata_and_symlink_metadata_report_file_dir_and_symlink_details() {
    let dir = TempDir::new("metadata");
    let file = dir.child("sample.txt");
    fs::write(&file, b"abcdef").unwrap();
    let sub = dir.child("sub");
    fs::create_dir(&sub).unwrap();

    // Regular file
    let parts = as_tuple(unwrap_ok(
        host_fs_metadata(vec![s(&file.to_string_lossy()), b(true)], None).unwrap(),
    ));
    assert_eq!(parts.len(), 10);
    assert_eq!(as_i64(&parts[0]), 6);
    assert_eq!(as_i64(&parts[1]), FILE_KIND_FILE);
    assert!(!as_bool(&parts[2]));
    #[cfg(unix)]
    assert!(as_i64(&parts[3]) >= 0 && as_i64(&parts[3]) <= 0o7777);
    #[cfg(windows)]
    assert_eq!(as_i64(&parts[3]), -1);
    assert!(as_bool(&parts[4])); // has_modified

    // Directory
    let parts = as_tuple(unwrap_ok(
        host_fs_metadata(vec![s(&sub.to_string_lossy()), b(true)], None).unwrap(),
    ));
    assert_eq!(as_i64(&parts[1]), FILE_KIND_DIRECTORY);

    // Symlink
    #[cfg(unix)]
    {
        let link = dir.child("link.txt");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let followed = as_tuple(unwrap_ok(
            host_fs_metadata(vec![s(&link.to_string_lossy()), b(true)], None).unwrap(),
        ));
        assert_eq!(as_i64(&followed[1]), FILE_KIND_FILE);
        assert_eq!(as_i64(&followed[0]), 6);

        let unfollowed = as_tuple(unwrap_ok(
            host_fs_metadata(vec![s(&link.to_string_lossy()), b(false)], None).unwrap(),
        ));
        assert_eq!(as_i64(&unfollowed[1]), FILE_KIND_SYMLINK);
    }

    // Missing path
    let res = host_fs_metadata(vec![s(&dir.child_str("nope")), b(true)], None).unwrap();
    assert_eq!(unwrap_err_variant(res), "NotFound");

    // Pre-epoch and post-epoch SystemTime conversion helpers
    let after = UNIX_EPOCH + Duration::from_millis(12345);
    assert_eq!(system_time_to_unix_ms(after), Some(12345));
    let before = UNIX_EPOCH - Duration::from_millis(2500);
    assert_eq!(system_time_to_unix_ms(before), Some(-2500));

    // Wrong arg types
    assert_eq!(
        host_fs_metadata(vec![s(&dir.path_str()), i(1)], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
}

#[test]
fn permissions_read_and_write_readonly_and_mode() {
    let dir = TempDir::new("perms");
    let file = dir.child("perm.txt");
    fs::write(&file, b"ok").unwrap();
    let path = file.to_string_lossy().into_owned();

    // Read initial permissions
    let parts = as_tuple(unwrap_ok(
        host_fs_permissions(vec![s(&path)], None).unwrap(),
    ));
    assert!(!as_bool(&parts[0]));
    #[cfg(unix)]
    assert!(as_i64(&parts[1]) >= 0);

    // Set readonly = true without mode
    unwrap_ok(host_fs_set_permissions(vec![s(&path), b(true), b(false), i(0)], None).unwrap());
    let parts = as_tuple(unwrap_ok(
        host_fs_permissions(vec![s(&path)], None).unwrap(),
    ));
    assert!(as_bool(&parts[0]));

    // Set readonly = false without mode
    unwrap_ok(host_fs_set_permissions(vec![s(&path), b(false), b(false), i(0)], None).unwrap());
    let parts = as_tuple(unwrap_ok(
        host_fs_permissions(vec![s(&path)], None).unwrap(),
    ));
    assert!(!as_bool(&parts[0]));

    // Set explicit mode
    unwrap_ok(host_fs_set_permissions(vec![s(&path), b(false), b(true), i(0o640)], None).unwrap());
    let parts = as_tuple(unwrap_ok(
        host_fs_permissions(vec![s(&path)], None).unwrap(),
    ));
    #[cfg(unix)]
    assert_eq!(as_i64(&parts[1]), 0o640);
    assert!(!as_bool(&parts[0]));

    // Invalid mode values rejected on all platforms
    assert_eq!(
        unwrap_err_variant(
            host_fs_set_permissions(vec![s(&path), b(false), b(true), i(-1)], None).unwrap()
        ),
        "InvalidInput"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_set_permissions(vec![s(&path), b(false), b(true), i(0o10000)], None).unwrap()
        ),
        "InvalidInput"
    );

    // Missing path
    let missing = dir.child_str("absent");
    assert_eq!(
        unwrap_err_variant(host_fs_permissions(vec![s(&missing)], None).unwrap()),
        "NotFound"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_set_permissions(vec![s(&missing), b(true), b(false), i(0)], None).unwrap()
        ),
        "NotFound"
    );
}

#[test]
fn directory_operations_and_symlink_safe_remove_dir_all() {
    let dir = TempDir::new("dirs");
    let nested = dir.child("a").join("b").join("c");
    let nested_str = nested.to_string_lossy().into_owned();

    // create_dir_all (and idempotency)
    unwrap_ok(host_fs_create_dir_all(vec![s(&nested_str)], None).unwrap());
    unwrap_ok(host_fs_create_dir_all(vec![s(&nested_str)], None).unwrap());
    assert!(nested.is_dir());

    // remove_dir fails when non-empty, succeeds when empty
    let parent_str = dir.child("a").to_string_lossy().into_owned();
    assert_ne!(
        unwrap_err_variant(host_fs_remove_dir(vec![s(&parent_str)], None).unwrap()),
        "NotFound"
    );
    unwrap_ok(host_fs_remove_dir(vec![s(&nested_str)], None).unwrap());
    assert!(!nested.exists());

    // remove_dir_all on regular file fails (not a directory)
    let plain = dir.child("plain.txt");
    fs::write(&plain, b"stay").unwrap();
    let plain_err = host_fs_remove_dir_all(vec![s(&plain.to_string_lossy())], None).unwrap();
    assert_eq!(unwrap_err_variant(plain_err), "Other");
    assert!(plain.exists());

    // Symlink safety: remove_dir_all never follows symlinks (root or child)
    #[cfg(unix)]
    {
        let external = TempDir::new("external-target");
        let precious = external.child("keep.txt");
        fs::write(&precious, b"do not delete").unwrap();

        // Child symlink inside removed directory
        let tree = dir.child("tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        fs::write(tree.join("sub").join("file.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(&external.path, tree.join("ext_link")).unwrap();
        unwrap_ok(host_fs_remove_dir_all(vec![s(&tree.to_string_lossy())], None).unwrap());
        assert!(!tree.exists());
        assert!(precious.exists());

        // Root itself is a symlink to external directory
        let root_link = dir.child("root_link");
        std::os::unix::fs::symlink(&external.path, &root_link).unwrap();
        unwrap_ok(host_fs_remove_dir_all(vec![s(&root_link.to_string_lossy())], None).unwrap());
        assert!(fs::symlink_metadata(&root_link).is_err());
        assert!(precious.exists());
    }

    // Missing path
    assert_eq!(
        unwrap_err_variant(host_fs_remove_dir_all(vec![s(&dir.child_str("gone"))], None).unwrap()),
        "NotFound"
    );
}

#[test]
fn copy_file_and_copy_dir_handle_trees_self_copy_and_symlinks() {
    let dir = TempDir::new("copy");
    let src_file = dir.child("one.bin");
    let dst_file = dir.child("two.bin");
    fs::write(&src_file, b"0123456789").unwrap();

    let copied = unwrap_ok(
        host_fs_copy_file(
            vec![
                s(&src_file.to_string_lossy()),
                s(&dst_file.to_string_lossy()),
            ],
            None,
        )
        .unwrap(),
    );
    assert_eq!(as_i64(&copied), 10);
    assert_eq!(fs::read(&dst_file).unwrap(), b"0123456789");

    // Build source tree
    let src_dir = dir.child("src_tree");
    fs::create_dir_all(src_dir.join("sub")).unwrap();
    fs::write(src_dir.join("a.txt"), b"alpha").unwrap();
    fs::write(src_dir.join("sub").join("b.txt"), b"beta").unwrap();

    let dst_dir = dir.child("dst_tree");
    unwrap_ok(
        host_fs_copy_dir(
            vec![
                s(&src_dir.to_string_lossy()),
                s(&dst_dir.to_string_lossy()),
                b(false),
            ],
            None,
        )
        .unwrap(),
    );
    assert_eq!(fs::read(dst_dir.join("a.txt")).unwrap(), b"alpha");
    assert_eq!(
        fs::read(dst_dir.join("sub").join("b.txt")).unwrap(),
        b"beta"
    );

    // Self-copy and descendant-copy rejected with InvalidInput
    assert_eq!(
        unwrap_err_variant(
            host_fs_copy_dir(
                vec![
                    s(&src_dir.to_string_lossy()),
                    s(&src_dir.to_string_lossy()),
                    b(false),
                ],
                None,
            )
            .unwrap()
        ),
        "InvalidInput"
    );
    let inside = src_dir.join("nested_target").join("copy");
    assert_eq!(
        unwrap_err_variant(
            host_fs_copy_dir(
                vec![
                    s(&src_dir.to_string_lossy()),
                    s(&inside.to_string_lossy()),
                    b(false),
                ],
                None,
            )
            .unwrap()
        ),
        "InvalidInput"
    );

    // Non-directory source rejected
    assert_eq!(
        unwrap_err_variant(
            host_fs_copy_dir(
                vec![
                    s(&src_file.to_string_lossy()),
                    s(&dir.child_str("bad_dst")),
                    b(false),
                ],
                None,
            )
            .unwrap()
        ),
        "InvalidInput"
    );

    #[cfg(unix)]
    {
        // Symlink preservation vs following vs cycle detection
        let link_src = dir.child("link_src");
        fs::create_dir_all(&link_src).unwrap();
        let target_file = dir.child("ext_file.txt");
        fs::write(&target_file, b"linked").unwrap();
        std::os::unix::fs::symlink(&target_file, link_src.join("ref.txt")).unwrap();

        // follow_symlinks = false recreates symlink
        let preserved = dir.child("link_preserved");
        unwrap_ok(
            host_fs_copy_dir(
                vec![
                    s(&link_src.to_string_lossy()),
                    s(&preserved.to_string_lossy()),
                    b(false),
                ],
                None,
            )
            .unwrap(),
        );
        assert!(fs::symlink_metadata(preserved.join("ref.txt"))
            .unwrap()
            .file_type()
            .is_symlink());

        // follow_symlinks = true copies file content as regular file
        let followed = dir.child("link_followed");
        unwrap_ok(
            host_fs_copy_dir(
                vec![
                    s(&link_src.to_string_lossy()),
                    s(&followed.to_string_lossy()),
                    b(true),
                ],
                None,
            )
            .unwrap(),
        );
        assert!(fs::symlink_metadata(followed.join("ref.txt"))
            .unwrap()
            .file_type()
            .is_file());
        assert_eq!(fs::read(followed.join("ref.txt")).unwrap(), b"linked");

        // Cycle detection when follow_symlinks = true
        let cyclic = dir.child("cyclic");
        fs::create_dir_all(&cyclic).unwrap();
        std::os::unix::fs::symlink(&cyclic, cyclic.join("loop")).unwrap();
        assert_eq!(
            unwrap_err_variant(
                host_fs_copy_dir(
                    vec![
                        s(&cyclic.to_string_lossy()),
                        s(&dir.child_str("cyclic_out")),
                        b(true),
                    ],
                    None,
                )
                .unwrap()
            ),
            "InvalidInput"
        );
    }
}

#[test]
fn walk_is_sorted_respects_max_depth_and_detects_symlink_cycles() {
    let dir = TempDir::new("walk");
    fs::create_dir_all(dir.child("b_dir").join("deep")).unwrap();
    fs::write(dir.child("z.txt"), b"z").unwrap();
    fs::write(dir.child("a.txt"), b"a").unwrap();
    fs::write(dir.child("b_dir").join("c.txt"), b"c").unwrap();
    fs::write(dir.child("b_dir").join("deep").join("d.txt"), b"d").unwrap();

    // Full walk: sorted pre-order
    let parts = as_tuple(unwrap_ok(
        host_fs_walk(vec![s(&dir.path_str()), b(false), i(-1)], None).unwrap(),
    ));
    assert_eq!(parts.len(), 5);
    let names = as_strings(&parts[1]);
    assert_eq!(
        names,
        vec!["a.txt", "b_dir", "c.txt", "deep", "d.txt", "z.txt"]
    );

    // max_depth = 1 -> immediate children only
    let parts = as_tuple(unwrap_ok(
        host_fs_walk(vec![s(&dir.path_str()), b(false), i(1)], None).unwrap(),
    ));
    assert_eq!(as_strings(&parts[1]), vec!["a.txt", "b_dir", "z.txt"]);

    // max_depth = 0 -> empty list
    let parts = as_tuple(unwrap_ok(
        host_fs_walk(vec![s(&dir.path_str()), b(false), i(0)], None).unwrap(),
    ));
    assert!(as_strings(&parts[1]).is_empty());

    // max_depth < -1 -> InvalidInput
    assert_eq!(
        unwrap_err_variant(host_fs_walk(vec![s(&dir.path_str()), b(false), i(-2)], None).unwrap()),
        "InvalidInput"
    );

    // Non-directory root -> InvalidInput
    assert_eq!(
        unwrap_err_variant(
            host_fs_walk(vec![s(&dir.child_str("a.txt")), b(false), i(-1)], None).unwrap()
        ),
        "InvalidInput"
    );

    #[cfg(unix)]
    {
        let ext = TempDir::new("walk-ext");
        fs::write(ext.child("inside.txt"), b"ok").unwrap();
        let sym_root = dir.child("sym_root");
        fs::create_dir(&sym_root).unwrap();
        std::os::unix::fs::symlink(&ext.path, sym_root.join("link_dir")).unwrap();

        // follow_symlinks = false does not descend
        let parts = as_tuple(unwrap_ok(
            host_fs_walk(vec![s(&sym_root.to_string_lossy()), b(false), i(-1)], None).unwrap(),
        ));
        assert_eq!(as_strings(&parts[1]), vec!["link_dir"]);

        // follow_symlinks = true descends into linked directory
        let parts = as_tuple(unwrap_ok(
            host_fs_walk(vec![s(&sym_root.to_string_lossy()), b(true), i(-1)], None).unwrap(),
        ));
        assert_eq!(as_strings(&parts[1]), vec!["link_dir", "inside.txt"]);

        // Cycle rejected when follow_symlinks = true
        std::os::unix::fs::symlink(&sym_root, sym_root.join("cycle")).unwrap();
        assert_eq!(
            unwrap_err_variant(
                host_fs_walk(vec![s(&sym_root.to_string_lossy()), b(true), i(-1)], None).unwrap()
            ),
            "InvalidInput"
        );
    }
}

#[test]
fn mmap_read_write_empty_and_error_paths() {
    let dir = TempDir::new("mmap");
    let file = dir.child("map.bin");
    fs::write(&file, b"ABCDEF").unwrap();
    let path = file.to_string_lossy().into_owned();

    // Read-only mapping
    let ro = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&path), b(false)], None).unwrap(),
    ));
    assert!(ro > 0);
    assert_eq!(as_i64(&host_fs_mmap_len(vec![i(ro)], None).unwrap()), 6);
    assert_eq!(
        as_u8(&host_fs_mmap_get(vec![i(ro), i(0)], None).unwrap()),
        b'A'
    );
    assert_eq!(
        as_u8(&host_fs_mmap_get(vec![i(ro), i(5)], None).unwrap()),
        b'F'
    );
    assert_eq!(
        as_bytes(&unwrap_ok(
            host_fs_mmap_read_slice(vec![i(ro), i(1), i(4)], None).unwrap()
        )),
        b"BCD"
    );
    assert_eq!(
        as_bytes(&unwrap_ok(
            host_fs_mmap_to_bytes(vec![i(ro)], None).unwrap()
        )),
        b"ABCDEF"
    );

    // Out-of-bounds read_slice and get
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_read_slice(vec![i(ro), i(-1), i(2)], None).unwrap()),
        "InvalidInput"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_read_slice(vec![i(ro), i(4), i(2)], None).unwrap()),
        "InvalidInput"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_read_slice(vec![i(ro), i(0), i(7)], None).unwrap()),
        "InvalidInput"
    );
    assert_eq!(
        host_fs_mmap_get(vec![i(ro), i(6)], None).unwrap_err().code,
        "AU4001"
    );
    assert_eq!(
        host_fs_mmap_get(vec![i(ro), i(-1)], None).unwrap_err().code,
        "AU4001"
    );

    // Write operations rejected on read-only mapping
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_set(vec![i(ro), i(0), u8v(b'Z')], None).unwrap()),
        "PermissionDenied"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_write_slice(vec![i(ro), i(0), bytes_val(b"XY")], None).unwrap()
        ),
        "PermissionDenied"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_flush(vec![i(ro)], None).unwrap()),
        "PermissionDenied"
    );

    // Close read-only mapping (idempotent) and verify closed behavior
    host_fs_mmap_close(vec![i(ro)], None).unwrap();
    host_fs_mmap_close(vec![i(ro)], None).unwrap();
    assert_eq!(as_i64(&host_fs_mmap_len(vec![i(ro)], None).unwrap()), 0);
    assert_eq!(
        host_fs_mmap_get(vec![i(ro), i(0)], None).unwrap_err().code,
        "AU4005"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_read_slice(vec![i(ro), i(0), i(0)], None).unwrap()),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_to_bytes(vec![i(ro)], None).unwrap()),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_set(vec![i(ro), i(0), u8v(1)], None).unwrap()),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_write_slice(vec![i(ro), i(0), bytes_val(b"a")], None).unwrap()
        ),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_flush(vec![i(ro)], None).unwrap()),
        "Closed"
    );

    // Read-write mapping
    let rw = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&path), b(true)], None).unwrap(),
    ));
    unwrap_ok(host_fs_mmap_set(vec![i(rw), i(0), u8v(b'Z')], None).unwrap());
    unwrap_ok(host_fs_mmap_write_slice(vec![i(rw), i(2), bytes_val(b"xy")], None).unwrap());
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_set(vec![i(rw), i(6), u8v(0)], None).unwrap()),
        "InvalidInput"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_write_slice(vec![i(rw), i(5), bytes_val(b"ab")], None).unwrap()
        ),
        "InvalidInput"
    );
    unwrap_ok(host_fs_mmap_flush(vec![i(rw)], None).unwrap());
    host_fs_mmap_close(vec![i(rw)], None).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"ZBxyEF");

    // Empty file mapping (read-only and read-write, no OS mmap UB)
    let empty = dir.child("empty.bin");
    fs::write(&empty, b"").unwrap();
    let empty_path = empty.to_string_lossy().into_owned();
    let e_ro = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&empty_path), b(false)], None).unwrap(),
    ));
    assert_eq!(as_i64(&host_fs_mmap_len(vec![i(e_ro)], None).unwrap()), 0);
    assert!(as_bytes(&unwrap_ok(
        host_fs_mmap_to_bytes(vec![i(e_ro)], None).unwrap()
    ))
    .is_empty());
    assert!(as_bytes(&unwrap_ok(
        host_fs_mmap_read_slice(vec![i(e_ro), i(0), i(0)], None).unwrap()
    ))
    .is_empty());
    assert_eq!(
        host_fs_mmap_get(vec![i(e_ro), i(0)], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    host_fs_mmap_close(vec![i(e_ro)], None).unwrap();

    let e_rw = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&empty_path), b(true)], None).unwrap(),
    ));
    unwrap_ok(host_fs_mmap_write_slice(vec![i(e_rw), i(0), bytes_val(b"")], None).unwrap());
    unwrap_ok(host_fs_mmap_flush(vec![i(e_rw)], None).unwrap());
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_set(vec![i(e_rw), i(0), u8v(1)], None).unwrap()),
        "InvalidInput"
    );
    host_fs_mmap_close(vec![i(e_rw)], None).unwrap();

    // Missing file
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_open(vec![s(&dir.child_str("missing")), b(false)], None).unwrap()
        ),
        "NotFound"
    );
}

#[test]
fn watcher_reports_events_timeouts_close_wakeup_and_kind_mapping() {
    let dir = TempDir::new("watch");
    for capacity in [0, -1] {
        let err = host_fs_watch(vec![s(&dir.path_str()), b(false), i(capacity)], None).unwrap();
        assert_eq!(unwrap_err_variant(err), "InvalidInput");
    }
    let handle = as_i64(&unwrap_ok(
        host_fs_watch(vec![s(&dir.path_str()), b(true), i(65_536)], None).unwrap(),
    ));

    // Drain any initial OS startup events (for example, macOS FSEvents can
    // report the newly created temporary directory right after watch starts).
    for _ in 0..8 {
        let parts = as_tuple(unwrap_ok(
            host_fs_watcher_next(vec![i(handle), b(true), Value::Duration(30_000_000)], None)
                .unwrap(),
        ));
        if !as_bool(&parts[0]) {
            break;
        }
    }

    // Empty try_next returns (false, ...)
    let parts = as_tuple(unwrap_ok(
        host_fs_watcher_try_next(vec![i(handle)], None).unwrap(),
    ));
    assert!(!as_bool(&parts[0]));

    // Short timeout on idle directory returns (false, ...)
    let parts = as_tuple(unwrap_ok(
        host_fs_watcher_next(vec![i(handle), b(true), Value::Duration(20_000_000)], None).unwrap(),
    ));
    assert!(!as_bool(&parts[0]));

    // Negative timeout returns InvalidInput
    assert_eq!(
        unwrap_err_variant(
            host_fs_watcher_next(vec![i(handle), b(true), Value::Duration(-1)], None).unwrap()
        ),
        "InvalidInput"
    );

    // Create, modify, rename, remove files in watched dir
    let target = dir.child("watched.txt");
    let renamed = dir.child("watched_renamed.txt");
    fs::write(&target, b"v1").unwrap();
    fs::write(&target, b"v2").unwrap();
    fs::rename(&target, &renamed).unwrap();
    fs::remove_file(&renamed).unwrap();

    let mut saw_event = false;
    for _ in 0..8 {
        let parts = as_tuple(unwrap_ok(
            host_fs_watcher_next(
                vec![i(handle), b(true), Value::Duration(2_000_000_000)],
                None,
            )
            .unwrap(),
        ));
        if as_bool(&parts[0]) {
            saw_event = true;
            assert!(!as_strings(&parts[2]).is_empty());
            break;
        }
    }
    assert!(saw_event, "expected at least one watcher event");

    // Closing from another thread wakes blocked next_event with Closed.
    // Loop past any initial OS startup events (such as macOS FSEvents reporting
    // the freshly created directory itself) until Closed arrives.
    let dir2 = TempDir::new("watch-close");
    let h2 = as_i64(&unwrap_ok(
        host_fs_watch(vec![s(&dir2.path_str()), b(false), i(65_536)], None).unwrap(),
    ));
    let closer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        host_fs_watcher_close(vec![i(h2)], None).unwrap();
    });
    let mut closed_outcome = None;
    for _ in 0..16 {
        let outcome =
            host_fs_watcher_next(vec![i(h2), b(true), Value::Duration(5_000_000_000)], None)
                .unwrap();
        if matches!(
            outcome,
            Value::EnumVariant(ref variant)
                if variant.enum_name.as_str() == "Result"
                    && variant.variant_name.as_str() == "Err"
        ) {
            closed_outcome = Some(outcome);
            break;
        }
    }
    closer.join().unwrap();
    assert_eq!(
        unwrap_err_variant(closed_outcome.expect("watcher should wake with Closed")),
        "Closed"
    );

    // Subsequent calls on closed handle return Closed
    assert_eq!(
        unwrap_err_variant(host_fs_watcher_try_next(vec![i(h2)], None).unwrap()),
        "Closed"
    );
    host_fs_watcher_close(vec![i(h2)], None).unwrap();
    host_fs_watcher_close(vec![i(handle)], None).unwrap();

    // Missing path fails
    let err = host_fs_watch(
        vec![s(&dir.child_str("no_such_dir")), b(false), i(65_536)],
        None,
    )
    .unwrap();
    assert_eq!(unwrap_err_variant(err), "NotFound");

    // Event kind mapping unit coverage
    use notify::event::{AccessKind, CreateKind, DataChange, ModifyKind, RemoveKind, RenameMode};
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Create(CreateKind::File)),
        WATCH_KIND_CREATE
    );
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Modify(ModifyKind::Data(
            DataChange::Content
        ))),
        WATCH_KIND_MODIFY
    );
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Modify(ModifyKind::Name(
            RenameMode::Both
        ))),
        WATCH_KIND_RENAME
    );
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Remove(RemoveKind::File)),
        WATCH_KIND_REMOVE
    );
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Access(AccessKind::Read)),
        WATCH_KIND_OTHER
    );
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Other),
        WATCH_KIND_OTHER
    );
    assert_eq!(
        watch_event_kind_code(&notify::EventKind::Any),
        WATCH_KIND_OTHER
    );

    // Notify error mapping unit coverage
    assert_eq!(
        notify_error_to_io(notify::Error::path_not_found()).kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        notify_error_to_io(notify::Error::generic("boom")).kind(),
        io::ErrorKind::Other
    );
    assert_eq!(
        notify_error_to_io(notify::Error::watch_not_found()).kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(
        notify_error_to_io(notify::Error::new(notify::ErrorKind::MaxFilesWatch)).kind(),
        io::ErrorKind::Other
    );
    assert_eq!(
        notify_error_to_io(notify::Error::new(notify::ErrorKind::InvalidConfig(
            notify::Config::default()
        )))
        .kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        notify_error_to_io(notify::Error::io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "denied"
        )))
        .kind(),
        io::ErrorKind::PermissionDenied
    );

    // Zero timeout and out-of-range i128 timeouts
    let dir3 = TempDir::new("watch-edge");
    let h3 = as_i64(&unwrap_ok(
        host_fs_watch(vec![s(&dir3.path_str()), b(false), i(1)], None).unwrap(),
    ));
    // Route reads to a queue that receives only our synthetic events.
    // The OS callback keeps its original queue, including any startup events.
    let shared = Arc::new(WatcherShared::new(1));
    {
        let mut table = lock_unpoisoned(watcher_table());
        let entry = table.get_mut(&h3).unwrap();
        assert_eq!(lock_unpoisoned(&entry.shared.queue).capacity, 1);
        entry.shared = Arc::clone(&shared);
    }
    let next = || {
        as_tuple(unwrap_ok(
            host_fs_watcher_next(vec![i(h3), b(true), Value::Duration(0)], None).unwrap(),
        ))
    };
    let poll = || {
        as_tuple(unwrap_ok(
            host_fs_watcher_try_next(vec![i(h3)], None).unwrap(),
        ))
    };
    for poll_first in [true, false] {
        for path in ["lost", "kept"] {
            push_watcher_event(
                &shared,
                Ok(notify::Event::new(EventKind::Any).add_path(PathBuf::from(path))),
            );
        }
        let overflow = if poll_first { poll() } else { next() };
        assert!(as_bool(&overflow[0]));
        assert_eq!(as_i64(&overflow[1]), -2);
        assert!(as_strings(&overflow[2]).is_empty());
        let kept = if poll_first { next() } else { poll() };
        assert_eq!(as_strings(&kept[2]), vec!["kept"]);
    }
    let zero_parts = next();
    assert!(!as_bool(&zero_parts[0]));
    assert_eq!(
        unwrap_err_variant(
            host_fs_watcher_next(vec![i(h3), b(true), Value::Duration(i128::MAX)], None).unwrap()
        ),
        "InvalidInput"
    );
    host_fs_watcher_close(vec![i(h3)], None).unwrap();
}

#[test]
fn fs_host_argument_validation_and_boxed_bytes_paths() {
    let dir = TempDir::new("arg-validation");
    let file = dir.child("boxed.bin");
    fs::write(&file, b"abcd").unwrap();
    let path = file.to_string_lossy().into_owned();

    // Opening a directory with mmap_open (read or write) or truncate returns IsDirectory on all platforms
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_open(vec![s(&dir.path_str()), b(false)], None).unwrap()),
        "IsDirectory"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_open(vec![s(&dir.path_str()), b(true)], None).unwrap()),
        "IsDirectory"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_truncate(vec![s(&dir.path_str()), i(0)], None).unwrap()),
        "IsDirectory"
    );

    // Boxed list[uint8] elements path in bytes_arg
    let rw = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&path), b(true)], None).unwrap(),
    ));
    let boxed = Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::Values(vec![u8v(b'X'), u8v(b'Y')].into()),
        str_view: Default::default(),
    });
    unwrap_ok(host_fs_mmap_write_slice(vec![i(rw), i(1), boxed], None).unwrap());
    assert_eq!(
        as_bytes(&unwrap_ok(
            host_fs_mmap_to_bytes(vec![i(rw)], None).unwrap()
        )),
        b"aXYd"
    );
    // Negative offset and overflow offset rejected
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_write_slice(vec![i(rw), i(-1), bytes_val(b"a")], None).unwrap()
        ),
        "InvalidInput"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_write_slice(vec![i(rw), i(i64::MAX), bytes_val(b"a")], None).unwrap()
        ),
        "InvalidInput"
    );
    // Non-list / non-byte / wrong-type args rejected with AU4001
    assert_eq!(
        host_fs_mmap_write_slice(vec![i(rw), i(0), s("not-bytes")], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    let bad_boxed = Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::Values(vec![s("bad")].into()),
        str_view: Default::default(),
    });
    assert_eq!(
        host_fs_mmap_write_slice(vec![i(rw), i(0), bad_boxed], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    let oob_boxed = Value::Vec(VecValue {
        element_type: SharedType::named("uint8"),
        elements: ListElements::Values(vec![i(300)].into()),
        str_view: Default::default(),
    });
    assert_eq!(
        host_fs_mmap_write_slice(vec![i(rw), i(0), oob_boxed], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    assert_eq!(
        host_fs_mmap_set(vec![i(rw), i(0), i(300)], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    assert_eq!(
        host_fs_mmap_set(vec![i(rw), i(0), s("x")], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    assert_eq!(
        host_fs_watcher_next(vec![i(1), b(true), i(10)], None)
            .unwrap_err()
            .code,
        "AU4001"
    );
    host_fs_mmap_close(vec![i(rw)], None).unwrap();
    host_fs_mmap_close(vec![i(0)], None).unwrap();
    host_fs_watcher_close(vec![i(0)], None).unwrap();
}

#[test]
fn fs_host_edge_states_closed_handles_cancellation_and_queue_bounds() {
    // Closed MmapStorage methods directly
    let mut closed_storage = MmapStorage::Closed;
    assert_eq!(
        closed_storage.as_slice().unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(
        closed_storage.as_mut_slice().unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(
        closed_storage.flush().unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );

    // Non-positive handle ids in lookup_mmap / lookup_watcher
    assert_eq!(as_i64(&host_fs_mmap_len(vec![i(0)], None).unwrap()), 0);
    assert_eq!(
        host_fs_mmap_get(vec![i(0), i(0)], None).unwrap_err().code,
        "AU4005"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_watcher_next(vec![i(0), b(false), Value::Duration(0)], None).unwrap()
        ),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_watcher_try_next(vec![i(0)], None).unwrap()),
        "Closed"
    );

    // Closed MmapStorage entry observed while still present in mmap_table
    let closed_mmap_handle = next_handle_id();
    lock_unpoisoned(mmap_table()).insert(
        closed_mmap_handle,
        Arc::new(Mutex::new(MmapStorage::Closed)),
    );
    assert_eq!(
        host_fs_mmap_get(vec![i(closed_mmap_handle), i(0)], None)
            .unwrap_err()
            .code,
        "AU4005"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_read_slice(vec![i(closed_mmap_handle), i(0), i(0)], None).unwrap()
        ),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_to_bytes(vec![i(closed_mmap_handle)], None).unwrap()),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_set(vec![i(closed_mmap_handle), i(0), u8v(1)], None).unwrap()
        ),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_write_slice(vec![i(closed_mmap_handle), i(0), bytes_val(b"a")], None)
                .unwrap()
        ),
        "Closed"
    );
    host_fs_mmap_close(vec![i(closed_mmap_handle)], None).unwrap();

    // Relative path resolution in resolve_target_path
    let rel = resolve_target_path(Path::new("nonexistent-aura-fs-rel-target/child")).unwrap();
    assert!(rel.is_absolute());
    assert!(rel.ends_with("nonexistent-aura-fs-rel-target/child"));

    // Unix character device exercises FILE_KIND_OTHER; copy_dir overwrites existing symlink
    #[cfg(unix)]
    {
        if Path::new("/dev/null").exists() {
            let meta = as_tuple(unwrap_ok(
                host_fs_metadata(vec![s("/dev/null"), b(true)], None).unwrap(),
            ));
            assert_eq!(as_i64(&meta[1]), FILE_KIND_OTHER);
        }

        let dir = TempDir::new("overwrite-symlink");
        let src = dir.child("src");
        let dst = dir.child("dst");
        fs::create_dir_all(&src).unwrap();
        let target = dir.child("target.txt");
        fs::write(&target, b"ok").unwrap();
        std::os::unix::fs::symlink(&target, src.join("link.txt")).unwrap();
        unwrap_ok(
            host_fs_copy_dir(
                vec![
                    s(&src.to_string_lossy()),
                    s(&dst.to_string_lossy()),
                    b(false),
                ],
                None,
            )
            .unwrap(),
        );
        // Second copy hits existing symlink removal before re-creating it
        unwrap_ok(
            host_fs_copy_dir(
                vec![
                    s(&src.to_string_lossy()),
                    s(&dst.to_string_lossy()),
                    b(false),
                ],
                None,
            )
            .unwrap(),
        );
        assert!(fs::symlink_metadata(dst.join("link.txt"))
            .unwrap()
            .file_type()
            .is_symlink());
    }

    // Watcher push_watcher_event: queue cap eviction, error delivery, and closed drop
    let shared = Arc::new(WatcherShared::new(2));
    {
        let mut guard = lock_unpoisoned(&shared.queue);
        for idx in 0..2 {
            guard
                .events
                .push_back(Ok((WATCH_KIND_OTHER, vec![format!("p{idx}")])));
        }
    }
    push_watcher_event(
        &shared,
        Ok(
            notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File))
                .add_path(PathBuf::from("fresh.txt")),
        ),
    );
    {
        let mut guard = lock_unpoisoned(&shared.queue);
        assert_eq!(guard.events.len(), 2);
        assert_eq!(guard.pop_front().unwrap().unwrap(), (-2, Vec::new()));
        guard.events.clear();
    }
    push_watcher_event(&shared, Err(notify::Error::path_not_found()));
    let err_item = wait_for_watcher_event(&shared, None, None).unwrap_err();
    assert_eq!(err_item.kind(), io::ErrorKind::NotFound);

    // Wait with deadline=None woken by another thread pushing an event
    let waiter_shared = Arc::clone(&shared);
    let pusher = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        push_watcher_event(
            &waiter_shared,
            Ok(
                notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File))
                    .add_path(PathBuf::from("woke.txt")),
            ),
        );
    });
    let woken = wait_for_watcher_event(&shared, None, None)
        .unwrap()
        .expect("woken event");
    pusher.join().unwrap();
    assert_eq!(woken.0, WATCH_KIND_CREATE);
    assert_eq!(woken.1, vec!["woke.txt".to_string()]);

    // Cancelled wait_for_watcher_event returns Interrupted
    let group = crate::runtime_value::TaskGroupValue::new(&CancellationContext::default());
    group.cancel();
    let cancel_ctx = group.child_cancellation();
    let cancelled = wait_for_watcher_event(&shared, None, Some(&cancel_ctx)).unwrap_err();
    assert_eq!(cancelled.kind(), io::ErrorKind::Interrupted);

    // Closed watcher ignores subsequent push_watcher_event calls
    {
        let mut guard = lock_unpoisoned(&shared.queue);
        guard.closed = true;
    }
    push_watcher_event(&shared, Err(notify::Error::generic("ignored")));
    assert!(lock_unpoisoned(&shared.queue).events.is_empty());

    // Live watcher: host_fs_watcher_next with has_timeout=false, try_next with queued event, and closed-in-table state
    let watch_dir = TempDir::new("watch-no-timeout");
    let handle = as_i64(&unwrap_ok(
        host_fs_watch(vec![s(&watch_dir.path_str()), b(false), i(65_536)], None).unwrap(),
    ));
    let live_shared = lookup_watcher(handle).expect("live watcher shared");
    let bg_shared = Arc::clone(&live_shared);
    let bg = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        push_watcher_event(
            &bg_shared,
            Ok(
                notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::File))
                    .add_path(PathBuf::from("async.txt")),
            ),
        );
    });
    // Drain past any initial OS startup event (for example, macOS FSEvents
    // reporting the newly created directory) until our synthetic event arrives.
    let mut matched_async = None;
    for _ in 0..16 {
        let parts = as_tuple(unwrap_ok(
            host_fs_watcher_next(vec![i(handle), b(false), Value::Duration(0)], None).unwrap(),
        ));
        if as_bool(&parts[0]) && as_strings(&parts[2]) == vec!["async.txt"] {
            matched_async = Some(parts);
            break;
        }
    }
    bg.join().unwrap();
    let no_timeout_parts = matched_async.expect("expected synthetic async.txt watcher event");
    assert!(as_bool(&no_timeout_parts[0]));
    assert_eq!(as_i64(&no_timeout_parts[1]), WATCH_KIND_CREATE);
    assert_eq!(as_strings(&no_timeout_parts[2]), vec!["async.txt"]);

    // Queued event read via host_fs_watcher_try_next
    {
        let mut guard = lock_unpoisoned(&live_shared.queue);
        guard.events.clear();
    }
    push_watcher_event(
        &live_shared,
        Ok(
            notify::Event::new(notify::EventKind::Remove(notify::event::RemoveKind::File))
                .add_path(PathBuf::from("gone.txt")),
        ),
    );
    let mut matched_gone = None;
    for _ in 0..16 {
        let parts = as_tuple(unwrap_ok(
            host_fs_watcher_try_next(vec![i(handle)], None).unwrap(),
        ));
        if !as_bool(&parts[0]) {
            break;
        }
        if as_strings(&parts[2]) == vec!["gone.txt"] {
            matched_gone = Some(parts);
            break;
        }
    }
    let try_parts = matched_gone.expect("expected synthetic gone.txt watcher event");
    assert!(as_bool(&try_parts[0]));
    assert_eq!(as_i64(&try_parts[1]), WATCH_KIND_REMOVE);
    assert_eq!(as_strings(&try_parts[2]), vec!["gone.txt"]);

    // Closed queue flag observed while handle is still in table
    {
        let mut guard = lock_unpoisoned(&live_shared.queue);
        guard.events.clear();
        guard.closed = true;
    }
    assert_eq!(
        unwrap_err_variant(
            host_fs_watcher_next(vec![i(handle), b(false), Value::Duration(0)], None).unwrap()
        ),
        "Closed"
    );
    assert_eq!(
        unwrap_err_variant(host_fs_watcher_try_next(vec![i(handle)], None).unwrap()),
        "Closed"
    );
    host_fs_watcher_close(vec![i(handle)], None).unwrap();

    // Sparse file exceeding 256 MiB exercises MAX_READ_BYTES caps without allocating RAM
    let sparse_dir = TempDir::new("mmap-cap");
    let sparse_path = sparse_dir.child("sparse.bin");
    let over_cap = (MAX_READ_BYTES as u64) + 1;
    let sparse_file = fs::File::create(&sparse_path).unwrap();
    sparse_file.set_len(over_cap).unwrap();
    drop(sparse_file);
    let sparse_handle = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&sparse_path.to_string_lossy()), b(false)], None).unwrap(),
    ));
    assert_eq!(
        unwrap_err_variant(host_fs_mmap_to_bytes(vec![i(sparse_handle)], None).unwrap()),
        "InvalidData"
    );
    assert_eq!(
        unwrap_err_variant(
            host_fs_mmap_read_slice(vec![i(sparse_handle), i(0), i(over_cap as i64)], None)
                .unwrap()
        ),
        "InvalidData"
    );
    host_fs_mmap_close(vec![i(sparse_handle)], None).unwrap();

    // copy_dir with follow_symlinks=true skips non-regular, non-directory entries
    #[cfg(unix)]
    if Path::new("/dev/null").exists() {
        let special_dir = TempDir::new("copy-special");
        let special_src = special_dir.child("src");
        let special_dst = special_dir.child("dst");
        fs::create_dir_all(&special_src).unwrap();
        std::os::unix::fs::symlink("/dev/null", special_src.join("null_dev")).unwrap();
        unwrap_ok(
            host_fs_copy_dir(
                vec![
                    s(&special_src.to_string_lossy()),
                    s(&special_dst.to_string_lossy()),
                    b(true),
                ],
                None,
            )
            .unwrap(),
        );
        assert!(!special_dst.join("null_dev").exists());
    }
}

#[test]
fn watcher_overflow_precedes_retained_events_and_reading_continues() {
    let shared = WatcherShared::new(2);
    let push = |name: &str| {
        push_watcher_event(
            &shared,
            Ok(notify::Event::new(EventKind::Any).add_path(PathBuf::from(name))),
        );
    };
    let read = || wait_for_watcher_event(&shared, Some(Instant::now()), None).unwrap();
    push("first");
    push("old");
    assert_eq!(read(), Some((WATCH_KIND_OTHER, vec!["first".to_string()])));
    push("lost");
    push("new");
    push("newer");
    assert_eq!(read(), Some((-3, Vec::new())));
    assert_eq!(read(), Some((WATCH_KIND_OTHER, vec!["new".to_string()])));
    assert_eq!(read(), Some((WATCH_KIND_OTHER, vec!["newer".to_string()])));
    assert_eq!(read(), None);
    push("later");
    assert_eq!(read(), Some((WATCH_KIND_OTHER, vec!["later".to_string()])));
    push("evicted");
    push("kept");
    push_watcher_event(&shared, Err(notify::Error::path_not_found()));
    assert_eq!(read(), Some((-2, Vec::new())));
    assert_eq!(read(), Some((WATCH_KIND_OTHER, vec!["kept".to_string()])));
    assert_eq!(
        wait_for_watcher_event(&shared, Some(Instant::now()), None)
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(read(), None);
}

#[test]
fn watcher_preserves_a_backend_rescan_request_in_order() {
    let shared = WatcherShared::new(2);
    push_watcher_event(&shared, Ok(notify::Event::new(EventKind::Any)));
    push_watcher_event(
        &shared,
        Ok(notify::Event::new(EventKind::Other).set_flag(notify::event::Flag::Rescan)),
    );
    let read = || wait_for_watcher_event(&shared, Some(Instant::now()), None).unwrap();
    assert_eq!(read(), Some((WATCH_KIND_OTHER, Vec::new())));
    assert_eq!(read(), Some((WATCH_KIND_RESCAN, Vec::new())));
    assert_eq!(read(), None);
}

#[test]
fn watcher_overflow_count_saturates_without_wrapping() {
    let shared = WatcherShared::new(1);
    push_watcher_event(&shared, Ok(notify::Event::new(EventKind::Any)));
    lock_unpoisoned(&shared.queue).dropped = i64::MAX;
    push_watcher_event(&shared, Ok(notify::Event::new(EventKind::Any)));
    let read = || wait_for_watcher_event(&shared, Some(Instant::now()), None).unwrap();
    assert_eq!(read(), Some((i64::MIN, Vec::new())));
    assert_eq!(read(), Some((WATCH_KIND_OTHER, Vec::new())));
}

#[test]
fn mmap_view_lends_the_mapped_bytes_and_keeps_the_mapping_alive() {
    let dir = TempDir::new("mmap-view");
    let file = dir.child("view.bin");
    fs::write(&file, b"VIEWED").unwrap();
    let path = file.to_string_lossy().into_owned();
    let map = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&path), b(false)], None).unwrap(),
    ));
    let view = host_fs_mmap_view(vec![i(map)], None).unwrap();
    let mapped = {
        let entry = lookup_mmap(map).expect("open mapping");
        let guard = lock_unpoisoned(&entry);
        guard.as_slice().unwrap().as_ptr()
    };
    let Value::Vec(list) = &view else {
        panic!("a view is a list");
    };
    let ListElements::Uint8(bytes) = &list.elements else {
        panic!("a view keeps bytes");
    };
    assert!(bytes.is_external());
    assert_eq!(
        bytes.as_ptr(),
        mapped,
        "the view reads the mapping in place"
    );
    assert_eq!(&***bytes, b"VIEWED");

    // Closing the handle leaves the bytes readable while the view lives.
    host_fs_mmap_close(vec![i(map)], None).unwrap();
    assert_eq!(as_i64(&host_fs_mmap_len(vec![i(map)], None).unwrap()), 0);
    assert_eq!(&***bytes, b"VIEWED");
    drop(view);

    // A closed handle has no bytes to lend.
    assert_eq!(
        host_fs_mmap_view(vec![i(map)], None).unwrap_err().code,
        "AU4005"
    );
    assert_eq!(
        host_fs_mmap_view(vec![i(0)], None).unwrap_err().code,
        "AU4005"
    );

    // An empty file lends an empty list of its own.
    let empty = dir.child("empty.bin");
    fs::write(&empty, b"").unwrap();
    let empty_map = as_i64(&unwrap_ok(
        host_fs_mmap_open(vec![s(&empty.to_string_lossy()), b(true)], None).unwrap(),
    ));
    let Value::Vec(list) = host_fs_mmap_view(vec![i(empty_map)], None).unwrap() else {
        panic!("a view is a list");
    };
    assert_eq!(list.elements.len(), 0);
    host_fs_mmap_close(vec![i(empty_map)], None).unwrap();

    // Arity is checked.
    assert!(host_fs_mmap_view(vec![], None).is_err());
}
