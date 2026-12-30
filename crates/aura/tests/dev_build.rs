//! `aura build --dev`: builds that are quick to repeat after an edit
//! (ADR-0330, ADR-0331).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "aura-dev-{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn write(&self, text: &str) {
        fs::write(self.0.join("main.au"), text).expect("write source");
    }

    fn binary(&self) -> PathBuf {
        self.0.join(format!("app{}", std::env::consts::EXE_SUFFIX))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Ran {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn run(command: &mut Command) -> Ran {
    let output = command.output().expect("run the command");
    Ran {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code(),
    }
}

/// Runs `aura build` on `main.au` in `dir`, with its own cache.
fn build(dir: &TempDir, flags: &[&str]) -> Ran {
    run(Command::new(env!("CARGO_BIN_EXE_aura"))
        .current_dir(&dir.0)
        .env("AURA_CACHE_DIR", dir.0.join("cache"))
        .arg("build")
        .args(flags)
        .arg("-o")
        .arg(dir.binary())
        .arg("main.au"))
}

/// Builds with `--dev` and gives the units it compiled and had.
fn dev(dir: &TempDir) -> (usize, usize) {
    let built = build(dir, &["--dev", "--no-verify"]);
    assert_eq!(built.code, Some(0), "{}", built.stderr);
    units(&built.stderr)
}

fn units(stderr: &str) -> (usize, usize) {
    let (_, rest) = stderr
        .split_once("(dev, compiled ")
        .unwrap_or_else(|| panic!("no unit count in {stderr}"));
    let numbers = rest
        .split(|letter: char| !letter.is_ascii_digit())
        .filter_map(|word| word.parse().ok())
        .collect::<Vec<usize>>();
    (numbers[0], numbers[1])
}

fn program(dir: &TempDir) -> Ran {
    run(Command::new(dir.binary()).current_dir(&dir.0))
}

/// A program that reads past the end of a list, with enough functions to
/// split into units.
fn source() -> String {
    let mut text =
        String::from("def pick(items: list[int64], at: int64) -> int64:\n    return items[at]\n\n");
    for index in 0..40 {
        text.push_str(&format!("def step_{index}(items: list[int64], at: int64) -> int64:\n    if at < 0:\n        print(\"step {index}\")\n    return items[at] * items[at + 1] + {index}\n\n"));
    }
    text.push_str("def main():\n    items = [10, 20, 30]\n    mut total = 0\n");
    for index in 0..40 {
        text.push_str(&format!("    total = total + step_{index}(items, 1)\n"));
    }
    text.push_str(
        "    print(total)\n    print(f\"picked {pick(items, 1)}\")\n    print(pick(items, 3))\n",
    );
    text
}

#[test]
fn a_rebuild_compiles_what_changed_and_the_program_follows_the_edit() {
    let temp = TempDir::new("edit");
    let source = source();
    temp.write(&source);
    let (compiled, all) = dev(&temp);
    assert_eq!(compiled, all, "a first build compiles every unit");
    let first = program(&temp);
    assert_eq!(first.stdout, "24780\npicked 20\n");
    assert_eq!(first.code, Some(1));

    assert_eq!(dev(&temp).0, 0, "nothing changed");
    assert_eq!(program(&temp).stderr, first.stderr);

    temp.write(&source.replace("return items[at]\n", "return items[at] * 2\n"));
    let (compiled, all) = dev(&temp);
    assert!(0 < compiled && compiled < all, "{compiled} of {all}");
    assert_eq!(program(&temp).stdout, "24780\npicked 40\n");
}

#[test]
fn a_trap_names_the_lines_of_the_edited_source() {
    let temp = TempDir::new("lines");
    let source = source();
    temp.write(&source);
    dev(&temp);
    temp.write(&format!("# One\n# Two\n# Three\n{source}"));
    let (compiled, all) = dev(&temp);
    assert!(compiled < all, "{compiled} of {all}");
    let moved = program(&temp);
    assert_eq!(build(&temp, &["--no-verify"]).code, Some(0));
    let release = program(&temp);
    assert!(release.stderr.contains("main.au:5"), "{}", release.stderr);
    assert_eq!(moved.stderr, release.stderr);
    assert_eq!(moved.stdout, release.stdout);
    assert_eq!(moved.code, release.code);
}

#[test]
fn a_program_that_does_not_compile_or_verify_is_not_linked() {
    let temp = TempDir::new("refused");
    temp.write("def main():\n    print(missing)\n");
    let failed = build(&temp, &["--dev", "--no-verify"]);
    assert_eq!(failed.code, Some(1));
    assert!(failed.stderr.contains("missing"), "{}", failed.stderr);
    assert!(!temp.binary().exists());

    // Without a solver the build warns and goes on.
    temp.write("def wrong(x: int64) -> int64:\n    requires x > 0\n    ensures result > 5\n    return x\n\ndef main():\n    print(wrong(6))\n");
    let stopped = build(&temp, &["--dev"]);
    if stopped.stderr.contains("AU5152") {
        return;
    }
    assert_eq!(stopped.code, Some(1), "{}", stopped.stderr);
    assert!(!temp.binary().exists());
}

#[test]
fn a_verified_build_keeps_its_checks_and_reports_in_json() {
    let temp = TempDir::new("json");
    temp.write("def main():\n    print(1 + 2)\n");
    let built = build(&temp, &["--dev", "--format", "json"]);
    assert_eq!(built.code, Some(0), "{}{}", built.stdout, built.stderr);
    assert!(!built.stderr.contains("compiled "), "{}", built.stderr);
    assert_eq!(program(&temp).stdout, "3\n");
}

#[test]
fn options_that_do_not_go_with_dev_are_refused() {
    let temp = TempDir::new("options");
    temp.write("def main():\n    print(1)\n");
    for flag in [
        "--debug",
        "--lib",
        "--remove-proved-checks",
        "--freestanding",
    ] {
        let refused = build(&temp, &["--dev", flag]);
        assert_eq!(refused.code, Some(2), "{flag}: {}", refused.stderr);
        assert!(refused.stderr.contains("--dev"), "{}", refused.stderr);
        assert!(!temp.binary().exists());
    }
}

#[test]
fn two_builds_of_one_program_at_once_both_work() {
    let temp = TempDir::new("together");
    let source = source();
    temp.write(&source);
    dev(&temp);
    let spawn = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_aura"))
            .current_dir(&temp.0)
            .env("AURA_CACHE_DIR", temp.0.join("cache"))
            .args(["build", "--dev", "--no-verify", "-o", name, "main.au"])
            .spawn()
            .expect("start aura")
    };
    temp.write(&source.replace("picked", "chose"));
    let names = ["one.exe", "two.exe"];
    for mut child in names.map(spawn) {
        assert!(child.wait().expect("wait").success());
    }
    for name in names {
        assert_eq!(output_of(&temp.0.join(name)), "24780\nchose 20\n");
    }
}

fn output_of(path: &Path) -> String {
    run(&mut Command::new(path)).stdout
}

/// The runtime of a development build is a library, which the system loads
/// at another distance from the program in each process.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_development_build_runs_a_function_in_a_sandbox() {
    let dir = TempDir::new("sandbox");
    dir.write(
        "import sandbox\n\n\
         def add(a: int64, b: int64) -> int64:\n    return a + b\n\n\
         def main() -> None:\n    for i in range(3):\n        \
         print(sandbox.run(sandbox.Limits(), add, i, 2))\n",
    );
    dev(&dir);
    let ran = run(&mut Command::new(dir.binary()));
    assert_eq!(
        ran.stdout, "Result.Ok(2)\nResult.Ok(3)\nResult.Ok(4)\n",
        "{}",
        ran.stderr
    );
    assert_eq!(ran.code, Some(0));
}
