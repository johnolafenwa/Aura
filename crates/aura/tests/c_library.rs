//! `aura build --lib` (ADR-0205): an Aura program built as a C library,
//! called from C and from Python on every host platform.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

fn aura_bin() -> &'static str {
    env!("CARGO_BIN_EXE_aura")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example(name: &str) -> PathBuf {
    repo_root().join("examples/c_library").join(name)
}

/// A directory under the system's temporary directory, removed when the
/// test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "aura-c-library-{label}-{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the test directory should be created");
        Self(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn assert_success(output: &Output, context: &str) {
    assert!(
        output.status.success(),
        "{context} should succeed; stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

/// The file name of the shared library `name` on this platform.
fn shared_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{name}.dylib")
    } else {
        format!("lib{name}.so")
    }
}

fn static_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.lib")
    } else {
        format!("lib{name}.a")
    }
}

fn build_library(source: &Path, output: &Path, extra: &[&str]) -> Output {
    Command::new(aura_bin())
        .arg("build")
        .arg("--lib")
        .args(extra)
        .arg("-o")
        .arg(output)
        .arg(source)
        .output()
        .expect("aura should start")
}

/// What the example's C and Python programs print.
const EXPECTED: &str = "mean = 2.50\n17 / 5 = 3 remainder 2\nwords = 3\nHello, {caller}!\nsum of squares = 285\nmean of nothing = 0.0, failed: yes\n";

/// Compiles `main` against the header in `include` and links it with
/// `libraries`, writing the program `program`.
#[cfg(not(windows))]
fn compile_c(main: &Path, include: &Path, program: &Path, libraries: &[String]) {
    let mut command = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    command
        .arg("-I")
        .arg(include)
        .arg(main)
        .arg("-o")
        .arg(program);
    command.args(libraries);
    let output = command.output().expect("the C compiler should start");
    assert_success(&output, "compiling the C program");
}

#[cfg(windows)]
fn compile_c(main: &Path, include: &Path, program: &Path, libraries: &[String]) {
    let mut command = find_msvc_tools::find("x86_64-pc-windows-msvc", "cl.exe")
        .expect("the Microsoft C compiler should be installed");
    let mut out = std::ffi::OsString::from("/Fe");
    out.push(program);
    let mut objects = std::ffi::OsString::from("/Fo");
    objects.push(program.parent().expect("the program has a directory"));
    objects.push("\\");
    command
        .arg("/nologo")
        .arg("/I")
        .arg(include)
        .arg(main)
        .arg(out)
        .arg(objects)
        .args(libraries);
    let output = command.output().expect("the C compiler should start");
    assert_success(&output, "compiling the C program");
}

/// The system libraries the header of a static library names.
fn header_link_libraries(header: &Path) -> Vec<String> {
    let text = fs::read_to_string(header).expect("the header should be readable");
    let line = text
        .lines()
        .find_map(|line| line.split_once("with these system libraries: "))
        .map(|(_, libraries)| libraries.to_string())
        .expect("a static library's header names its system libraries");
    line.split_whitespace().map(str::to_string).collect()
}

#[test]
fn c_calls_a_shared_aura_library() {
    let dir = TempDir::new("shared");
    let library = dir.join(&shared_name("stats"));
    let output = build_library(&example("stats.au"), &library, &[]);
    assert_success(&output, "building the library");
    assert!(library.is_file());
    let header = dir.join(&format!(
        "{}.h",
        library.file_stem().unwrap().to_string_lossy()
    ));
    // The example's C program includes `libstats.h`.
    if header != dir.join("libstats.h") {
        fs::copy(&header, dir.join("libstats.h")).expect("the header should be copied");
    }

    let program = dir.join(if cfg!(windows) { "main.exe" } else { "main" });
    let libraries = if cfg!(windows) {
        vec![dir.join("stats.lib").display().to_string()]
    } else {
        vec![
            format!("-L{}", dir.0.display()),
            "-lstats".to_string(),
            format!("-Wl,-rpath,{}", dir.0.display()),
        ]
    };
    compile_c(&example("main.c"), &dir.0, &program, &libraries);
    let run = Command::new(&program)
        .current_dir(&dir.0)
        .output()
        .expect("the C program should start");
    assert_success(&run, "running the C program");
    assert_eq!(stdout(&run), EXPECTED.replace("{caller}", "C"));
}

#[test]
fn c_links_a_static_aura_library() {
    let dir = TempDir::new("static");
    let library = dir.join(&static_name("stats"));
    let header = dir.join("libstats.h");
    let output = build_library(
        &example("stats.au"),
        &library,
        &["--header", &header.display().to_string()],
    );
    assert_success(&output, "building the static library");
    assert!(header.is_file());
    let program = dir.join(if cfg!(windows) { "main.exe" } else { "main" });
    let mut libraries = vec![library.display().to_string()];
    libraries.extend(header_link_libraries(&dir.join("libstats.h")));
    compile_c(&example("main.c"), &dir.0, &program, &libraries);
    let run = Command::new(&program)
        .output()
        .expect("the C program should start");
    assert_success(&run, "running the C program");
    assert_eq!(stdout(&run), EXPECTED.replace("{caller}", "C"));
}

/// The Python interpreter, if the machine has one.
fn python() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|candidate| {
        Command::new(candidate)
            .arg("-c")
            .arg("import ctypes")
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

#[test]
fn python_calls_a_shared_aura_library_through_ctypes() {
    let Some(python) = python() else {
        eprintln!("skipped: no Python interpreter on PATH");
        return;
    };
    let dir = TempDir::new("python");
    let output = build_library(&example("stats.au"), &dir.join(&shared_name("stats")), &[]);
    assert_success(&output, "building the library");
    let run = Command::new(python)
        .arg(example("main.py"))
        .arg(&dir.0)
        .output()
        .expect("Python should start");
    assert_success(&run, "running the Python program");
    assert_eq!(stdout(&run), EXPECTED.replace("{caller}", "Python"));
}

#[test]
fn the_header_declares_every_export_and_the_library_functions() {
    let dir = TempDir::new("header");
    let library = dir.join(&shared_name("stats"));
    let output = build_library(
        &example("stats.au"),
        &library,
        &[
            "--name",
            "stats",
            "--header",
            &dir.join("include/stats.h").display().to_string(),
        ],
    );
    assert_success(&output, "building the library");
    let header = fs::read_to_string(dir.join("include/stats.h")).expect("the header is written");
    for declaration in [
        "#ifndef STATS_H",
        "int stats_init(void);",
        "void stats_shutdown(void);",
        "const char *stats_last_error(void);",
        "void stats_free(char *text);",
        "double mean(double total, int64_t count);",
        "int64_t divide(int64_t a, int64_t b, int64_t *remainder);",
        "int64_t word_count(const char *text);",
        "char *greet(const char *name);",
        "int64_t sum_of_squares(int64_t n);",
    ] {
        assert!(
            header.contains(declaration),
            "missing `{declaration}` in:\n{header}"
        );
    }
    assert!(
        !header.contains("square("),
        "a function without `export` stays out"
    );
}

#[test]
fn library_builds_refuse_what_c_cannot_call() {
    let dir = TempDir::new("refusals");
    let cases = [
        (
            "def main():\n    pass\n",
            "libnone.so",
            "AU2098",
            "at least one `export \"C\" def`",
        ),
        (
            "export \"C\" def f() -> int64:\n    return 1\nprint(f())\n",
            "libscript.so",
            "AU2098",
            "cannot run top-level statements",
        ),
        (
            "export \"C\" def clash_init() -> int64:\n    return 1\n",
            "libclash.so",
            "AU2098",
            "has the name of the library's own `clash_init`",
        ),
    ];
    for (source, output, code, message) in cases {
        let path = dir.join("lib.au");
        fs::write(&path, source).expect("the source is written");
        let result = build_library(&path, &dir.join(output), &[]);
        assert!(!result.status.success(), "{source} should not build");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(code) && stderr.contains(message),
            "{source}: {stderr}"
        );
    }
    let path = dir.join("lib.au");
    fs::write(&path, "export \"C\" def f() -> int64:\n    return 1\n").unwrap();
    let result = build_library(&path, &dir.join("library.bin"), &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("is neither"));
    let result = build_library(&path, &dir.join("libf.so"), &["--debug"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("`--debug` does not apply"));
    let result = Command::new(aura_bin())
        .args(["build", "--name", "x", "-o"])
        .arg(dir.join("x"))
        .arg(&path)
        .output()
        .expect("aura should start");
    assert!(String::from_utf8_lossy(&result.stderr).contains("apply only to `aura build --lib`"));
}

/// A library loads into a process with a C program that calls it from
/// several threads at once, and each thread reads its own failures.
#[cfg(unix)]
#[test]
fn threads_call_one_library_at_once() {
    let dir = TempDir::new("threads");
    let source = dir.join("work.au");
    fs::write(
        &source,
        concat!(
            "export \"C\" def total(n: int64) -> int64:\n",
            "    mut sum: int64 = 0\n",
            "    mut i: int64 = 0\n",
            "    while i < n:\n",
            "        sum = sum + i\n",
            "        i = i + 1\n",
            "    return sum\n",
            "\n",
            "export \"C\" def half(n: int64) -> int64:\n",
            "    assert n % 2 == 0, \"odd\"\n",
            "    return n // 2\n",
        ),
    )
    .unwrap();
    let library = dir.join(&shared_name("work"));
    assert_success(
        &build_library(&source, &library, &["--no-verify"]),
        "building the library",
    );
    let main = dir.join("main.c");
    fs::write(
        &main,
        r#"#include <pthread.h>
#include <stdio.h>
#include <string.h>
#include "libwork.h"

static void *run(void *arg) {
    long id = (long)arg;
    for (int i = 0; i < 200; i++) {
        if (total(100) != 4950) return (void *)1;
        if (half(2 * id) != id || work_last_error() != NULL) return (void *)2;
        if (half(3) != 0 || work_last_error() == NULL) return (void *)3;
        if (strstr(work_last_error(), "odd") == NULL) return (void *)4;
    }
    return NULL;
}

int main(void) {
    if (work_init() != 0) return 9;
    pthread_t threads[8];
    for (long t = 0; t < 8; t++) pthread_create(&threads[t], NULL, run, (void *)t);
    long failures = 0;
    for (int t = 0; t < 8; t++) { void *out; pthread_join(threads[t], &out); failures += (long)out; }
    work_shutdown();
    long long after = (long long)total(3);
    const char *refused = work_last_error() ? "refused" : "ran";
    printf("failures %ld, after shutdown %lld, %s\n", failures, after, refused);
    return 0;
}
"#,
    )
    .unwrap();
    let program = dir.join("main");
    compile_c(
        &main,
        &dir.0,
        &program,
        &[
            format!("-L{}", dir.0.display()),
            "-lwork".to_string(),
            format!("-Wl,-rpath,{}", dir.0.display()),
            "-lpthread".to_string(),
        ],
    );
    let run = Command::new(&program).output().expect("the program starts");
    assert_success(&run, "running the threaded program");
    assert_eq!(stdout(&run), "failures 0, after shutdown 0, refused\n");
}
