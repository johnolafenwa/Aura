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
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "aura-stdlib-file-ops-{label}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temp dir created");
        Self { path }
    }

    fn source(&self, label: &str, source: &str) -> PathBuf {
        let path = self.path.join(format!("{label}.au"));
        fs::write(&path, source).expect("source written");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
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

fn run_mir(source: &Path, timeout: Duration) -> Output {
    let mut command = Command::new(aura_bin());
    command.arg("run").arg("--backend").arg("mir").arg(source);
    command_output_with_timeout(command, timeout, "stdlib_file_ops MIR run")
}

fn run_direct(temp: &TempDir, label: &str, source: &Path, timeout: Duration) -> Output {
    let binary = temp.path.join(if cfg!(windows) {
        format!("{label}-direct.exe")
    } else {
        format!("{label}-direct")
    });
    let mut build = Command::new(aura_bin());
    build
        .arg("build")
        .arg("--backend")
        .arg("direct")
        .arg("-o")
        .arg(&binary)
        .arg(source);
    let build_out = command_output_with_timeout(
        build,
        Duration::from_secs(120),
        "stdlib_file_ops direct build",
    );
    assert!(
        build_out.status.success(),
        "direct build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );
    let run = Command::new(&binary);
    command_output_with_timeout(run, timeout, "stdlib_file_ops direct run")
}

#[test]
fn file_operations_example_matches_on_mir_and_direct_native() {
    let example = repo_root()
        .join("examples")
        .join("io")
        .join("file_operations.au");
    let expected = concat!(
        "meta:5:true:false\n",
        "readonly:true\n",
        "walk:1:alpha.txt,1:nested,2:beta.txt\n",
        "copied:5\n",
        "mmap:5:72:5\n",
        "watched:true\n",
        "cleaned:true\n",
    );

    let mir_out = run_mir(&example, Duration::from_secs(30));
    assert!(
        mir_out.status.success(),
        "MIR run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&mir_out.stdout),
        String::from_utf8_lossy(&mir_out.stderr)
    );
    let mir_stdout = String::from_utf8_lossy(&mir_out.stdout).replace("\r\n", "\n");
    assert_eq!(mir_stdout, expected);

    let temp = TempDir::new("example");
    let direct_out = run_direct(&temp, "file_operations", &example, Duration::from_secs(30));
    assert!(
        direct_out.status.success(),
        "direct run failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&direct_out.stdout),
        String::from_utf8_lossy(&direct_out.stderr)
    );
    let direct_stdout = String::from_utf8_lossy(&direct_out.stdout).replace("\r\n", "\n");
    assert_eq!(direct_stdout, expected);
}

#[test]
fn mmap_with_cleanup_and_watcher_task_group_cooperation_work_on_both_backends() {
    let temp = TempDir::new("with-and-watch");
    let watched_dir = temp.path.join("watch_target");
    fs::create_dir_all(&watched_dir).unwrap();
    let mmap_file = temp.path.join("with_map.bin");
    fs::write(&mmap_file, b"abcd").unwrap();

    let watch_str = watched_dir
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let mmap_str = mmap_file
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let trigger_str = watched_dir
        .join("ping.txt")
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");

    let source = format!(
        r#"import fs
import io

def mutate_in_with(p: str) -> Result[None, io.Error]:
    with rw = try fs.mmap_write(p):
        try rw.set(0, 90)
        try rw.flush()
    return Result.Ok(None)

def trigger_change(p: str, go: Queue[bool]) -> Result[None, io.Error]:
    match go.get(timeout=5s):
        case QueueReceive.Item(_):
            try fs.write_string(p, "ping")
            return Result.Ok(None)
        case _:
            return Result.Err(io.Error.TimedOut)

def run() -> Result[None, io.Error]:
    try mutate_in_with("{mmap_str}")
    text = try fs.read_to_string("{mmap_str}")
    print(f"closed:{{text}}")

    with w = try fs.watch("{watch_str}", recursive=false):
        with TaskGroup() as group:
            go = Queue[bool](capacity=1)
            t = group.start(trigger_change, "{trigger_str}", go)
            _ = go.put(true)
            mut got = false
            mut tries = 0
            while tries < 5 and not got:
                match try w.next_event(timeout=2s):
                    case fs.WatchEvent as ev:
                        if not ev.paths.is_empty():
                            got = true
                    case None:
                        pass
                tries += 1
            match own t.result():
                case TaskResult.Ready(res):
                    try res
                case _:
                    return Result.Err(io.Error.TimedOut)
            print(f"task_watch:{{got}}")
    return Result.Ok(None)

def main() -> int32:
    match run():
        case Result.Ok(_):
            return 0
        case Result.Err(error):
            print(error)
            return 1
"#
    );
    let src_path = temp.source("with_and_watch", &source);
    let expected = "closed:Zbcd\ntask_watch:true\n";

    let mir_out = run_mir(&src_path, Duration::from_secs(30));
    assert!(
        mir_out.status.success(),
        "MIR failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&mir_out.stdout),
        String::from_utf8_lossy(&mir_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&mir_out.stdout).replace("\r\n", "\n"),
        expected
    );

    // Reset file before direct native run.
    fs::write(&mmap_file, b"abcd").unwrap();
    let _ = fs::remove_file(watched_dir.join("ping.txt"));

    let direct_out = run_direct(&temp, "drop_and_watch", &src_path, Duration::from_secs(30));
    assert!(
        direct_out.status.success(),
        "direct failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&direct_out.stdout),
        String::from_utf8_lossy(&direct_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&direct_out.stdout).replace("\r\n", "\n"),
        expected
    );
}
