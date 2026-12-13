use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn aura_bin() -> &'static str {
    env!("CARGO_BIN_EXE_aura")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let unique = format!(
            "{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock should follow Unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("temp directory should be creatable");
        Self { path }
    }

    fn source(&self, label: &str, source: &str) -> PathBuf {
        let path = self.path.join(format!("{label}.au"));
        fs::write(&path, source).expect("test source should be writable");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_with_timeout(mut command: Command, timeout: Duration, context: &str) -> Output {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = command
        .spawn()
        .unwrap_or_else(|error| panic!("{context}: failed to start: {error}"));
    loop {
        if child
            .try_wait()
            .unwrap_or_else(|error| panic!("{context}: failed to poll: {error}"))
            .is_some()
        {
            return child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("{context}: failed to collect output: {error}"));
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let output = child
                .wait_with_output()
                .unwrap_or_else(|error| panic!("{context}: failed to collect timeout: {error}"));
            panic!(
                "{context} timed out after {timeout:?};\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run_mir(source: &Path, work_dir: &Path) -> Output {
    let mut cmd = Command::new(aura_bin());
    cmd.arg("run")
        .arg("--backend")
        .arg("mir")
        .arg(source)
        .env("AURA_ARCHIVES_WORK_DIR", work_dir);
    run_with_timeout(cmd, Duration::from_secs(60), "archives MIR run")
}

fn build_direct(temp: &TempDir, label: &str, source: &Path) -> PathBuf {
    let bin = temp.path.join(format!("{label}-direct"));
    let mut cmd = Command::new(aura_bin());
    cmd.arg("build")
        .arg("--backend")
        .arg("direct")
        .arg("-o")
        .arg(&bin)
        .arg(source);
    let output = run_with_timeout(cmd, Duration::from_secs(180), "archives direct build");
    assert!(
        output.status.success(),
        "direct build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    bin
}

fn run_direct(bin: &Path, work_dir: &Path) -> Output {
    let mut cmd = Command::new(bin);
    cmd.env("AURA_ARCHIVES_WORK_DIR", work_dir);
    run_with_timeout(cmd, Duration::from_secs(60), "archives direct run")
}

fn normalize_newlines(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

#[test]
fn pack_and_extract_example_runs_on_mir_and_direct_backends() {
    let example = repo_root()
        .join("examples")
        .join("archives")
        .join("pack_and_extract.au");
    let expected = "\
zip entries=3
zip streamed=15
zip extracted files=2 dirs=1 bytes=37
tar entries=3 streamed=40
tar extracted files=2 dirs=1 bytes=40
zip_file_ok=true
tar_file_ok=true
";

    let mir_temp = TempDir::new("archives-example-mir");
    let mir_work = mir_temp.path.join("work");
    let mir_out = run_mir(&example, &mir_work);
    assert!(
        mir_out.status.success(),
        "MIR run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&mir_out.stdout),
        String::from_utf8_lossy(&mir_out.stderr)
    );
    assert_eq!(normalize_newlines(&mir_out.stdout), expected);

    let direct_temp = TempDir::new("archives-example-direct");
    let direct_bin = build_direct(&direct_temp, "pack_and_extract", &example);
    let direct_work = direct_temp.path.join("work");
    let direct_out = run_direct(&direct_bin, &direct_work);
    assert!(
        direct_out.status.success(),
        "direct run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&direct_out.stdout),
        String::from_utf8_lossy(&direct_out.stderr)
    );
    assert_eq!(normalize_newlines(&direct_out.stdout), expected);
}

#[test]
fn hostile_archives_and_caps_enforce_security_on_mir_and_direct() {
    let temp = TempDir::new("archives-security");
    let source_text = r#"import path
import sys
import tar
import zip

def check_zip_caps(root: str) -> Result[None, zip.Error]:
    zip_out = path.join(root, "zip_out")
    zip_path = path.join(root, "caps.zip")
    mut w = try zip.create(zip_path)
    try w.add_bytes("a.txt", b"0123456789")
    try w.add_bytes("b.txt", b"0123456789")
    try w.finish()

    r = try zip.open(zip_path)
    match r.extract_all(zip_out, options=zip.ExtractOptions(max_entries=1)):
        case Result.Err(zip.Error.TooManyEntries(limit)):
            print(f"zip_too_many={limit}")
        case _:
            print("unexpected")
    match r.extract_all(zip_out, options=zip.ExtractOptions(max_total_bytes=12)):
        case Result.Err(zip.Error.TooLarge(limit)):
            print(f"zip_too_large={limit}")
        case _:
            print("unexpected")
    return Result.Ok(None)

def check_tar_caps(root: str) -> Result[None, tar.Error]:
    tar_out = path.join(root, "tar_out")
    tar_path = path.join(root, "caps.tar.gz")
    mut w = try tar.create_gz(tar_path)
    try w.add_bytes("a.txt", b"abcdefghij")
    try w.add_bytes("b.txt", b"abcdefghij")
    try w.finish()

    mut r1 = try tar.open_gz(tar_path)
    match r1.extract_all(tar_out, options=tar.ExtractOptions(max_entries=1)):
        case Result.Err(tar.Error.TooManyEntries(limit)):
            print(f"tar_too_many={limit}")
        case _:
            print("unexpected")

    mut r2 = try tar.open_gz(tar_path)
    match r2.extract_all(tar_out, options=tar.ExtractOptions(max_entry_bytes=5)):
        case Result.Err(tar.Error.TooLarge(limit)):
            print(f"tar_entry_too_large={limit}")
        case _:
            print("unexpected")
    return Result.Ok(None)

def main() -> int32:
    maybe_root = sys.env("AURA_ARCHIVES_WORK_DIR")
    if maybe_root is None:
        print("missing work dir")
        return 1
    root = maybe_root
    match check_zip_caps(root):
        case Result.Ok(_):
            pass
        case Result.Err(e):
            print(e)
            return 1
    match check_tar_caps(root):
        case Result.Ok(_):
            pass
        case Result.Err(e):
            print(e)
            return 1
    return 0
"#;
    let source = temp.source("security_caps", source_text);
    let expected = "\
zip_too_many=1
zip_too_large=12
tar_too_many=1
tar_entry_too_large=5
";

    let mir_work = temp.path.join("mir_work");
    fs::create_dir_all(&mir_work).expect("mir work dir");
    let mir_out = run_mir(&source, &mir_work);
    assert!(
        mir_out.status.success(),
        "MIR security test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&mir_out.stdout),
        String::from_utf8_lossy(&mir_out.stderr)
    );
    assert_eq!(normalize_newlines(&mir_out.stdout), expected);

    let direct_bin = build_direct(&temp, "security_caps", &source);
    let direct_work = temp.path.join("direct_work");
    fs::create_dir_all(&direct_work).expect("direct work dir");
    let direct_out = run_direct(&direct_bin, &direct_work);
    assert!(
        direct_out.status.success(),
        "direct security test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&direct_out.stdout),
        String::from_utf8_lossy(&direct_out.stderr)
    );
    assert_eq!(normalize_newlines(&direct_out.stdout), expected);
}

#[test]
fn zstd_streams_example_runs_on_mir_and_direct() {
    let example = repo_root()
        .join("examples")
        .join("archives")
        .join("zstd_streams.au");
    let mir = TempDir::new("aura-zstd-mir");
    let direct = TempDir::new("aura-zstd-direct");
    let binary = build_direct(&direct, "zstd_streams", &example);
    for output in [
        run_mir(&example, &mir.path),
        run_direct(&binary, &direct.path),
    ] {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(normalize_newlines(&output.stdout), "true\n11\n1\n");
    }
}
