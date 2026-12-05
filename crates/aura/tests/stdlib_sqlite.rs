use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn aura_bin() -> &'static str {
    env!("CARGO_BIN_EXE_aura")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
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
            "aura-stdlib-sqlite-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock should follow Unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("temp directory should exist");
        Self { path }
    }

    fn source(&self, label: &str, source: &str) -> PathBuf {
        let path = self.path.join(format!("{label}.au"));
        fs::write(&path, source).expect("source file should be writable");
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
                "{context} timed out after {timeout:?}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn mir_run(source: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(aura_bin());
    command.arg("run").arg("--backend").arg("mir").arg(source);
    if !args.is_empty() {
        command.arg("--").args(args);
    }
    run_with_timeout(command, Duration::from_secs(60), "sqlite MIR run")
}

fn direct_build(temp: &TempDir, label: &str, source: &Path) -> PathBuf {
    let binary = temp.path.join(if cfg!(windows) {
        format!("{label}-direct.exe")
    } else {
        format!("{label}-direct")
    });
    let mut command = Command::new(aura_bin());
    command
        .arg("build")
        .arg("--backend")
        .arg("direct")
        .arg("-o")
        .arg(&binary)
        .arg(source);
    let output = run_with_timeout(command, Duration::from_secs(240), "sqlite direct build");
    assert!(
        output.status.success(),
        "sqlite direct build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    binary
}

fn direct_run(binary: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(binary);
    command.args(args);
    run_with_timeout(command, Duration::from_secs(60), "sqlite direct run")
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn assert_success(output: &Output, label: &str) {
    assert!(
        output.status.success(),
        "{label} failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn tasks_db_example_matches_on_mir_and_direct_backends() {
    let example = repo_root()
        .join("examples")
        .join("sqlite")
        .join("tasks_db.au");
    let temp = TempDir::new("tasks-example");

    let expected = concat!(
        "rolled back on constraint code 19\n",
        "task 1: design schema (p1, hours=1.5, note_bytes=2, done=1)\n",
        "task 2: write tests (p2, hours=none, note_bytes=0, done=0)\n",
        "task 3: ship release (p3, hours=2.25, note_bytes=0, done=0)\n",
        "tuple: (1, design schema, 1)\n",
        "tuple: (2, write tests, 0)\n",
        "tuple: (3, ship release, 0)\n",
        "done dict: design schema\n",
    );

    // Run in-memory on MIR.
    let mir_mem = mir_run(&example, &[]);
    assert_success(&mir_mem, "tasks_db MIR in-memory");
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&mir_mem.stdout)),
        expected
    );

    // Build and run in-memory on direct native backend.
    let binary = direct_build(&temp, "tasks_db", &example);
    let direct_mem = direct_run(&binary, &[]);
    assert_success(&direct_mem, "tasks_db direct in-memory");
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&direct_mem.stdout)),
        expected
    );

    // Also run file-backed on both backends using separate temp DB files.
    let mir_db = temp.path.join("mir_tasks.db");
    let mir_db_str = mir_db.to_string_lossy().into_owned();
    let mir_file = mir_run(&example, &[&mir_db_str]);
    assert_success(&mir_file, "tasks_db MIR file-backed");
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&mir_file.stdout)),
        expected
    );
    assert!(
        mir_db.exists(),
        "MIR run should create the SQLite database file"
    );

    let direct_db = temp.path.join("direct_tasks.db");
    let direct_db_str = direct_db.to_string_lossy().into_owned();
    let direct_file = direct_run(&binary, &[&direct_db_str]);
    assert_success(&direct_file, "tasks_db direct file-backed");
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&direct_file.stdout)),
        expected
    );
    assert!(
        direct_db.exists(),
        "direct run should create the SQLite database file"
    );
}

#[test]
fn file_persistence_readonly_and_fallthrough_rollback_match_across_backends() {
    let temp = TempDir::new("persistence");
    let program = temp.source(
        "persist",
        r#"import path
import sqlite
import sys


def run_check(dir_path: str) -> Result[None, sqlite.Error]:
    db_path = path.join(dir_path, "state.sqlite")
    with db = try sqlite.open(db_path):
        try db.execute_batch(
            "CREATE TABLE entries (id INTEGER PRIMARY KEY, label TEXT NOT NULL);"
        )
        with tx = try db.transaction():
            _ = try tx.execute("INSERT INTO entries (label) VALUES (?)", [sqlite.Value.Text("kept")])
            try tx.commit()
        with tx = try db.transaction():
            _ = try tx.execute("INSERT INTO entries (label) VALUES (?)", [sqlite.Value.Text("dropped")])
            # Fall through without committing: must auto-rollback.
            pass

    with ro = try sqlite.open_read_only(db_path):
        rows = try ro.query("SELECT id, label FROM entries ORDER BY id", [])
        print(f"count={rows.len()}")
        for row in rows:
            print(f"entry={try row.get_int(0)}:{try row.get_str(1)}")
        match ro.execute("INSERT INTO entries (label) VALUES (?)", [sqlite.Value.Text("denied")]):
            case Result.Err(sqlite.Error.Sqlite(code, _, _)):
                print(f"readonly_code={code}")
            case other:
                print(f"unexpected={other}")

    return Result.Ok(None)


def main():
    args = sys.args()
    match run_check(args[0]):
        case Result.Ok(_):
            print("ok")
        case Result.Err(error):
            print(f"err:{error}")
"#,
    );

    let mir_dir = temp.path.join("mir-out");
    fs::create_dir_all(&mir_dir).unwrap();
    let mir_dir_str = mir_dir.to_string_lossy().into_owned();
    let mir_out = mir_run(&program, &[&mir_dir_str]);
    assert_success(&mir_out, "persistence MIR");

    let direct_dir = temp.path.join("direct-out");
    fs::create_dir_all(&direct_dir).unwrap();
    let direct_dir_str = direct_dir.to_string_lossy().into_owned();
    let binary = direct_build(&temp, "persist", &program);
    let direct_out = direct_run(&binary, &[&direct_dir_str]);
    assert_success(&direct_out, "persistence direct");

    let expected = "count=1\nentry=1:kept\nreadonly_code=8\nok\n";
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&mir_out.stdout)),
        expected
    );
    assert_eq!(
        normalize_newlines(&String::from_utf8_lossy(&direct_out.stdout)),
        expected
    );
}
