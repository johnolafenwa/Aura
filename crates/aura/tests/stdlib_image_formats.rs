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
                .expect("system clock should follow the Unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("test temp directory should exist");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn normalize_newlines(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

fn command_output_with_timeout(mut command: Command, timeout: Duration, context: &str) -> Output {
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
                "{context} timed out after {timeout:?}; stdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run_on_both_backends(source: &Path, label: &str, expected: &str) {
    let mut mir = Command::new(aura_bin());
    mir.arg("run").arg("--backend").arg("mir").arg(source);
    let mir_out = command_output_with_timeout(mir, Duration::from_secs(60), "MIR run");
    assert!(
        mir_out.status.success(),
        "MIR run failed for {label}:\n{}",
        String::from_utf8_lossy(&mir_out.stderr)
    );
    assert_eq!(normalize_newlines(&mir_out.stdout), expected, "MIR stdout");

    let temp = TempDir::new(label);
    let binary = temp.path.join(if cfg!(windows) {
        format!("{label}.exe")
    } else {
        label.to_string()
    });
    let mut build = Command::new(aura_bin());
    build
        .arg("build")
        .arg("--backend")
        .arg("direct")
        .arg("-o")
        .arg(&binary)
        .arg(source);
    let build_out = command_output_with_timeout(build, Duration::from_secs(120), "direct build");
    assert!(
        build_out.status.success(),
        "direct build failed for {label}:\n{}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let direct_out =
        command_output_with_timeout(Command::new(&binary), Duration::from_secs(30), "direct run");
    assert!(
        direct_out.status.success(),
        "direct run failed for {label}:\n{}",
        String::from_utf8_lossy(&direct_out.stderr)
    );
    assert_eq!(
        normalize_newlines(&direct_out.stdout),
        expected,
        "direct stdout"
    );
}

#[test]
fn image_formats_example_runs_on_mir_and_direct_backends() {
    let example = repo_root()
        .join("examples")
        .join("io")
        .join("image_formats.au");
    let expected = "\
bmp true 3x2x4 exact=true
gif true 2x2x4 frames=2
frame delay=100 rgb=255,0,0
frame delay=200 rgb=0,0,255
webp_lossless true 2x2x3 r0=255
webp_lossy 4x4x3 red_near_200=true
webp write unsupported
";
    run_on_both_backends(&example, "image-formats-example", expected);
}

#[test]
fn image_formats_file_io_works_on_mir_and_direct_backends() {
    let temp = TempDir::new("image-formats-io");
    let bmp_path = temp.path.join("sample.bmp");
    let gif_path = temp.path.join("anim.gif");
    let gif_bytes: &[u8] = &[
        71, 73, 70, 56, 57, 97, 2, 0, 2, 0, 129, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 33,
        255, 11, 78, 69, 84, 83, 67, 65, 80, 69, 50, 46, 48, 3, 1, 0, 0, 0, 33, 249, 4, 0, 10, 0,
        0, 0, 44, 0, 0, 0, 0, 2, 0, 2, 0, 0, 8, 7, 0, 1, 4, 0, 0, 32, 32, 0, 33, 249, 4, 1, 20, 0,
        1, 0, 44, 0, 0, 0, 0, 2, 0, 2, 0, 129, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 6, 0, 1, 8,
        4, 16, 16, 0, 59,
    ];
    fs::write(&gif_path, gif_bytes).expect("write gif fixture");

    let escape = |path: &Path| path.to_string_lossy().replace('\\', "\\\\");
    let source = format!(
        r#"import image

def run() -> Result[None, image.Error]:
    mut pic = image.Image.filled(3, 2, 3, 90)
    pic.set(1, 1, 0, 200)
    try image.write("{bmp}", pic)
    back = try image.read("{bmp}")
    print(f"bmp_disk {{back.width}}x{{back.height}}x{{back.channels}} eq={{back.pixels == pic.pixels}}")

    frames = try image.read_gif_frames("{gif}")
    print(f"gif_disk frames={{frames.len()}} d0={{frames[0].delay_ms}} d1={{frames[1].delay_ms}}")

    match image.write("{gif}", pic):
        case Result.Err(image.Error.Unsupported(_)):
            print("gif_write_refused")
        case _:
            print("unexpected")
    return Result.Ok(None)

def main() -> int32:
    match run():
        case Result.Ok(_):
            return 0
        case Result.Err(_):
            print("failed")
            return 1
"#,
        bmp = escape(&bmp_path),
        gif = escape(&gif_path),
    );
    let source_path = temp.path.join("disk_io.au");
    fs::write(&source_path, source).expect("write source");

    let expected = "\
bmp_disk 3x2x3 eq=true
gif_disk frames=2 d0=100 d1=200
gif_write_refused
";
    run_on_both_backends(&source_path, "image-formats-disk-io", expected);
}
