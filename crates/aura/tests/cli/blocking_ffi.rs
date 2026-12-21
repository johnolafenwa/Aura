use super::{aura_bin, generated_binary, wait_with_timeout, TempDir};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn blocking_getchar_releases_the_only_worker_on_both_backends() {
    let temp = TempDir::new("aura-blocking-getchar");
    let src = temp.path().join("src");
    fs::create_dir(&src).unwrap();
    fs::write(
        temp.path().join("Aura.toml"),
        "[package]\nname = \"getchar_test\"\nversion = \"0.1.0\"\nedition = \"2026\"\nallow_ffi = true\n",
    )
    .unwrap();
    let source = src.join("main.au");
    fs::write(
        &source,
        r#"import io
import sync

extern "C" def getchar() -> int32 blocking

def peer(reading: sync.AtomicBool):
    while not reading.load():
        pass
    print("ready")
    _ = io.flush()

def main() -> int32:
    ensures result == 0
    reading = sync.AtomicBool(false)
    with TaskGroup() as group:
        group.start_soon(peer, reading)
        reading.store(true)
        print(getchar())
    return 0
"#,
    )
    .unwrap();
    let binary = temp.path().join("getchar-test");
    let build = Command::new(aura_bin())
        .args(["build", "--backend", "direct", "-o"])
        .arg(&binary)
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let mut mir = Command::new(aura_bin());
    mir.args(["run", "--backend", "mir"]).arg(&source);
    for (backend, mut command) in [("mir", mir), ("direct", generated_binary(&binary))] {
        let mut child = command
            .env("AURA_WORKERS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Only the peer can release getchar. If the call holds the sole
        // worker, the process watchdog catches the deadlock.
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let exchange = std::thread::spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            assert_eq!(lines.next().unwrap().unwrap(), "ready");
            stdin.write_all(b"A\n").unwrap();
            drop(stdin);
            assert_eq!(lines.next().unwrap().unwrap(), "65");
        });
        let status = wait_with_timeout(&mut child, Duration::from_secs(60)).unwrap_or_else(|| {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{backend} blocked the worker during getchar");
        });
        exchange.join().unwrap();
        assert!(status.success(), "{backend} exited with {status}");
    }
}

#[test]
fn blocking_ffi_example_runs_on_both_backends() {
    for backend in ["mir", "direct"] {
        let result = Command::new(aura_bin())
            .args(["run", "--backend", backend])
            .arg(super::repo_root().join("examples/packages/ffi_blocking/src/main.au"))
            .output()
            .unwrap();
        assert!(result.status.success(), "{backend}: {result:?}");
        assert_eq!(String::from_utf8(result.stdout).unwrap().trim(), "true");
    }
}
