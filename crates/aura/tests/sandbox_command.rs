//! `sandbox.run` and `aura run --sandbox` on both backends (ADR-0315). Each
//! limit must stop a program that breaks it, every way out must be closed,
//! and the caller must keep running.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

const BACKENDS: [&str; 2] = ["mir", "direct"];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sandbox")
        .join(name)
}

fn aura(backend: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aura"));
    command
        .args(["run", "--no-verify", "--backend", backend])
        .env("AURA_SANDBOX_SECRET", "hidden");
    command
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn assert_output(output: &Output, status: i32, stdout: &str, context: &str) {
    assert_eq!(
        (output.status.code(), text(&output.stdout).as_str()),
        (Some(status), stdout),
        "{context}; stderr:\n{}",
        text(&output.stderr)
    );
}

/// An empty directory, removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "aura-sandbox-command-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("the test directory should be created");
        // macOS reaches its temporary directory through a link.
        Self(path.canonicalize().expect("the test directory exists"))
    }

    fn directory(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(&path).expect("the directory should be created");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn each_limit_stops_the_function_and_the_caller_goes_on() {
    let expected = "\
inside 2 3
Result.Ok(5)
Result.Ok(([Shape.Dot(Point(name=a, x=11)), Shape.Dot(Point(name=b, x=12)), Shape.Empty], note))
Result.Ok(20)
Result.Ok(None)
Result.Ok(2470)
trap: trapped AU4003 list index `7` is out of bounds for length `3`
recursion: trapped AU4005 call stack exhausted while calling `recurse`
memory: out of memory
cpu: out of CPU time
wall: timed out
sleep: timed out
size: invalid: `lots` is not a memory size; write a number and a unit, such as `256MB`
path: invalid: `/no/such/file` in `read` cannot be used: No such file or directory \
(os error 2); name a file or directory that exists
still running
";
    for backend in BACKENDS {
        let output = aura(backend)
            .arg(fixture("limits.au"))
            .output()
            .expect("aura should start");
        assert_output(&output, 0, expected, backend);
    }
}

#[test]
fn values_come_back_from_a_sandbox_as_from_a_direct_call() {
    for backend in BACKENDS {
        let output = aura(backend)
            .arg(fixture("values.au"))
            .output()
            .expect("aura should start");
        assert!(output.status.success(), "{}", text(&output.stderr));
        let stdout = text(&output.stdout);
        let lines = stdout.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), 36, "{backend}: {stdout}");
        for pair in lines.chunks(2) {
            assert_eq!(pair[0], format!("Result.Ok({})", pair[1]), "{backend}");
        }
    }
}

#[test]
fn no_way_out_of_a_sandbox_works() {
    let refused = [
        "read outside",
        "read outside through ..",
        "read outside through a link",
        "list outside",
        "write outside",
        "make a file outside",
        "write through a link",
        "remove outside",
        "hard link from outside",
        "C creat outside",
        "C unlink outside",
        "C rename from outside",
        "SQLite open outside",
        "SQLite ATTACH outside",
        "tar outside",
        "unpack tar outside",
        "zip outside",
        "C fork",
        "run a program",
        "start a sandbox",
        "connect",
        "listen",
        "read a variable",
        "write with no access",
    ];
    let mut expected = refused.map(|line| format!("{line}: no\n")).concat();
    expected.push_str(
        "\
crash: signal 6 ended the function's process
exit: the function ended its process with status 3
allowed
write inside: yes
read inside: yes
read a named file: yes
write a named read: no
SQLite inside: yes
unpack tar inside: yes
connect to a named address: yes
read a named variable: yes
still running
",
    );
    let server = TcpListener::bind("127.0.0.1:0").expect("a port should be free");
    let port = server
        .local_addr()
        .expect("the server has an address")
        .port();
    for backend in BACKENDS {
        let temp = TempDir::new();
        let (inside, outside) = (temp.directory("inside"), temp.directory("outside"));
        let secret = outside.join("secret.txt");
        fs::write(&secret, "secret").expect("the secret should be written");
        let output = aura(backend)
            .arg(fixture("escapes/src/main.au"))
            .arg("--")
            .args([&inside, &outside])
            .arg(port.to_string())
            .output()
            .expect("aura should start");
        assert_output(&output, 0, &expected, backend);
        let left = fs::read_dir(&outside)
            .expect("the outside directory is still there")
            .map(|entry| entry.expect("the entry is readable").file_name())
            .collect::<Vec<_>>();
        assert_eq!(left, ["secret.txt"], "{backend} changed the outside");
        assert_eq!(fs::read_to_string(&secret).unwrap(), "secret", "{backend}");
    }
}

/// The status a program ends with, its output, and a part of its errors.
type Ended = (i32, String, String);

#[test]
fn a_whole_program_runs_within_its_limits() {
    let temp = TempDir::new();
    let file = temp.0.join("file.txt");
    fs::write(&file, "text").expect("the file should be written");
    let file = file.to_str().expect("the path is text");
    let stopped = |what: &str| (1, String::new(), format!("error[AU4011]: {what}"));
    let returned = |stdout: &str| (7, format!("{stdout}\n"), String::new());
    let cases: [(&[&str], &[&str], Ended); 10] = [
        (&[], &["plain", "x"], returned("[plain, x]")),
        (&[], &["read", file], returned("false")),
        (&["--read", file], &["read", file], returned("true")),
        (&["--read", file], &["write", file], returned("false")),
        (&["--write", file], &["write", file], returned("true")),
        (&[], &["variable"], returned("None")),
        (
            &["--env", "AURA_SANDBOX_SECRET"],
            &["variable"],
            returned("hidden"),
        ),
        (
            &["--memory", "64MB", "--allow-partial"],
            &["fill"],
            stopped("the program used more memory than its sandbox allows"),
        ),
        (
            &["--cpu", "200ms"],
            &["spin"],
            stopped("the program used more CPU time than its sandbox allows"),
        ),
        (
            &["--wall", "200ms"],
            &["spin"],
            stopped("the program ran longer than its sandbox allows"),
        ),
    ];
    for backend in BACKENDS {
        for (limits, args, (status, stdout, stderr)) in &cases {
            let context = format!("{backend} {limits:?} {args:?}");
            let output = aura(backend)
                .arg("--sandbox")
                .args(*limits)
                .arg(fixture("program.au"))
                .arg("--")
                .args(*args)
                .output()
                .expect("aura should start");
            assert_output(&output, *status, stdout, &context);
            let found = text(&output.stderr);
            assert!(found.contains(stderr.as_str()), "{context}: {found}");
        }
        let output = aura(backend)
            .arg("--sandbox")
            .arg(fixture("program.au"))
            .args(["--", "trap"])
            .output()
            .expect("aura should start");
        assert_eq!(output.status.code(), Some(1), "{backend}");
        assert!(text(&output.stderr).contains("error[AU4003]"), "{backend}");
    }
}

#[test]
fn the_package_section_applies_with_the_flag_and_flags_replace_it() {
    let temp = TempDir::new();
    let source = temp.directory("src");
    fs::copy(fixture("program.au"), source.join("main.au")).expect("the program is copied");
    fs::write(temp.0.join("data.txt"), "text").expect("the data is written");
    let manifest = "[package]\nname = \"boxed\"\nversion = \"0.1.0\"\nedition = \"2026\"\n";
    let section = "\n[sandbox]\nread = [\"data.txt\"]\nwall = \"60s\"\n";
    fs::write(temp.0.join("Aura.toml"), format!("{manifest}{section}"))
        .expect("the manifest is written");
    let data = temp.0.join("data.txt");
    let run = |flags: &[&str]| {
        aura("mir")
            .args(flags)
            .arg(source.join("main.au"))
            .args(["--", "read"])
            .arg(&data)
            .output()
            .expect("aura should start")
    };
    let ignored = run(&["--sandbox"]);
    assert_output(&ignored, 7, "false\n", "without a word from the person");
    let note = text(&ignored.stderr);
    assert!(
        note.contains("`read`") && note.contains("--package-grants"),
        "{note}"
    );
    let granted = run(&["--sandbox", "--package-grants"]);
    assert_output(&granted, 7, "true\n", "the package's list");
    let other = source.to_str().expect("the path is text");
    let replaced = run(&["--sandbox", "--package-grants", "--read", other]);
    assert_output(&replaced, 7, "false\n", "the command's list");
    assert_output(&run(&[]), 7, "true\n", "without the flag");
}

/// Nothing of a package runs, and nothing it names is fetched, before its
/// limits hold.
#[test]
fn a_package_does_nothing_before_its_limits_hold() {
    let server = TcpListener::bind("127.0.0.1:0").expect("a port should be free");
    server
        .set_nonblocking(true)
        .expect("the server can be asked");
    let port = server.local_addr().expect("it has an address").port();
    let manifest = "[package]\nname = \"boxed\"\nversion = \"0.1.0\"\nedition = \"2026\"\n";
    let run = |backend: &str, more: &str, main: &str, flags: &[&str]| {
        let temp = TempDir::new();
        let source = temp.directory("src").join("main.au");
        fs::write(&source, main).expect("the program is written");
        fs::write(temp.0.join("Aura.toml"), format!("{manifest}{more}"))
            .expect("the manifest is written");
        let output = aura(backend)
            .arg("--sandbox")
            .args(flags)
            .arg(&source)
            .output()
            .expect("aura should start");
        (
            output.status.code(),
            text(&output.stdout),
            text(&output.stderr),
        )
    };
    let hello = "def main():\n    print(\"ran\")\n";
    for backend in BACKENDS {
        let remote =
            format!("[dependencies]\nx = {{ git = \"https://127.0.0.1:{port}/x.git\" }}\n");
        let (status, stdout, stderr) = run(backend, &remote, hello, &[]);
        assert_eq!((status, stdout.as_str()), (Some(1), ""), "{backend}");
        assert!(stderr.contains("offline mode"), "{backend}: {stderr}");
        assert!(server.accept().is_err(), "{backend} connected");

        let library = "allow_ffi = true\n\n[ffi]\nlibraries = [\"z\"]\n";
        let (status, stdout, stderr) = run(backend, library, hello, &[]);
        assert_eq!((status, stdout.as_str()), (Some(1), ""), "{backend}");
        assert!(stderr.contains("--allow-ffi"), "{backend}: {stderr}");
    }
}

#[test]
fn a_limit_that_is_not_written_right_runs_nothing() {
    let output = aura("mir")
        .args(["--sandbox", "--memory", "lots"])
        .arg(fixture("program.au"))
        .args(["--", "plain"])
        .output()
        .expect("aura should start");
    assert_output(&output, 1, "", "a bad size");
    assert!(text(&output.stderr).contains("error[AU2152]"));
}

/// macOS cannot hold memory exactly, so the limit is refused until the
/// program accepts that.
#[cfg(target_os = "macos")]
#[test]
fn macos_names_the_limit_it_holds_only_in_part() {
    let output = aura("mir")
        .args(["--sandbox", "--memory", "64MB"])
        .arg(fixture("program.au"))
        .args(["--", "plain"])
        .output()
        .expect("aura should start");
    assert_output(&output, 1, "", "a partial limit");
    let stderr = text(&output.stderr);
    assert!(stderr.contains("memory"), "{stderr}");
    assert!(stderr.contains("allow_partial"), "{stderr}");
}
