//! Verification inside `aura build`, `aura run` and `aura test`
//! (ADR-0224) and the solver lookup it relies on (ADR-0225).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "aura-gate-{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn write(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().expect("parent")).expect("create dirs");
        fs::write(&path, text).expect("write file");
        path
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

/// Runs `aura` in `dir` with its own proof cache.
fn aura(dir: &Path, args: &[&str]) -> Ran {
    aura_with(dir, args, &[])
}

fn aura_with(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Ran {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aura"));
    command
        .current_dir(dir)
        .env("AURA_CACHE_DIR", dir.join(".aura-cache"))
        .args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("run aura");
    Ran {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code(),
    }
}

/// CI installs a solver; a machine without one skips the tests that need
/// its answers.
fn have_solver() -> bool {
    let found = std::env::var_os("AURA_SMT_SOLVER").is_some()
        || std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                ["z3", "z3.exe", "cvc5", "cvc5.exe"]
                    .iter()
                    .any(|name| dir.join(name).is_file())
            })
        });
    assert!(
        found || std::env::var_os("CI").is_none(),
        "CI must install an SMT solver"
    );
    found
}

const MANIFEST: &str = "[package]\nname = \"gate\"\nversion = \"0.1.0\"\nedition = \"2026\"\n";

/// An `ensures` that breaks for `x = 1`.
const BROKEN: &str = "def wrong(x: int64) -> int64:\n    requires x > 0\n    ensures result > 5\n    return x\n\ndef main():\n    print(wrong(6))\n";

/// A proved contract, and an addition that may overflow but that nobody
/// wrote a check for.
const PROVED: &str = "def keep(x: int64) -> int64:\n    requires 0 <= x and x < 10\n    ensures result == x\n    return x\n\ndef grow(x: int64) -> int64:\n    return x + 1\n\ndef main():\n    print(keep(3) + grow(1))\n";

#[test]
fn a_broken_contract_stops_run_and_build_before_anything_runs() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new("broken");
    temp.write("main.au", BROKEN);
    let run = aura(&temp.0, &["run", "main.au"]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(run.stdout, "");
    assert!(
        run.stderr
            .contains("error[AU5101]: cannot prove `ensures` clause `result > 5`"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("counterexample: x = 1"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("error[AU5151]: verification stopped the build: 1 function has a written contract or `assert` that is not proved at level `contracts`"), "{}", run.stderr);
    assert!(
        run.stderr.contains("function: `wrong` (failed)"),
        "{}",
        run.stderr
    );

    let build = aura(&temp.0, &["build", "-o", "out", "main.au"]);
    assert_eq!(build.code, Some(1), "{}", build.stderr);
    assert!(build.stderr.contains("AU5151"), "{}", build.stderr);
    assert!(!temp.0.join("out").exists());

    let json = aura(&temp.0, &["run", "--format", "json", "main.au"]);
    assert_eq!(json.code, Some(1));
    assert_eq!(json.stderr.lines().count(), 1, "{}", json.stderr);
    let report: serde_json::Value = serde_json::from_str(&json.stderr).expect("one JSON document");
    let codes: Vec<&str> = report["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(codes, ["AU5101", "AU5151"]);
}

#[test]
fn no_verify_runs_the_program_and_says_so() {
    let temp = TempDir::new("no-verify");
    temp.write("main.au", BROKEN);
    let run = aura(&temp.0, &["run", "--no-verify", "main.au"]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(run.stdout, "6\n");
    assert!(
        run.stderr
            .starts_with("warning[AU5153]: verification skipped: `--no-verify` was given"),
        "{}",
        run.stderr
    );
    // Arguments after `--` belong to the program.
    let args = aura(&temp.0, &["run", "main.au", "--", "--no-verify"]);
    assert!(!args.stderr.contains("AU5153"), "{}", args.stderr);
}

#[test]
fn contracts_build_passes_with_an_unproved_implicit_check_and_strict_stops() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new("levels");
    temp.write("Aura.toml", MANIFEST);
    temp.write("src/main.au", PROVED);
    let build = aura(&temp.0, &["build", "-o", "out", "src/main.au"]);
    assert_eq!(build.code, Some(0), "{}", build.stderr);
    assert!(
        build
            .stderr
            .contains("aura: proved 2 of 2 checks at level `contracts`"),
        "{}",
        build.stderr
    );
    let again = aura(&temp.0, &["build", "-o", "out", "src/main.au"]);
    assert!(
        again.stderr.contains("2 functions from the proof cache"),
        "{}",
        again.stderr
    );

    temp.write(
        "Aura.toml",
        &format!("{MANIFEST}\n[verify]\nlevel = \"strict\"\n"),
    );
    let strict = aura(&temp.0, &["run", "src/main.au"]);
    assert_eq!(strict.code, Some(1), "{}", strict.stderr);
    assert!(
        strict.stderr.contains("at level `strict`"),
        "{}",
        strict.stderr
    );
    assert!(
        strict.stderr.contains("`grow` (runtime-checked)"),
        "{}",
        strict.stderr
    );

    temp.write(
        "Aura.toml",
        &format!("{MANIFEST}\n[verify]\nlevel = \"off\"\n"),
    );
    temp.write("src/main.au", BROKEN);
    let off = aura(&temp.0, &["run", "src/main.au"]);
    assert_eq!(off.code, Some(0), "{}", off.stderr);
    assert!(
        off.stderr
            .contains("warning[AU5153]: verification skipped: `[verify] level = \"off\"`"),
        "{}",
        off.stderr
    );
}

/// `keep` proves its contract and `pick` its index; `grow` may overflow.
const REMOVABLE: &str = "def pick(xs: list[int64], i: int64) -> int64:\n    requires 0 <= i and i < len(xs)\n    return xs[i]\n\ndef keep(x: int64) -> int64:\n    requires 0 <= x and x < 10\n    ensures result == x + 1\n    return x + 1\n\ndef grow(x: int64) -> int64:\n    return x + 1\n\ndef main():\n    print(pick([4, 5], 1) + keep(3))\n    print(grow(9223372036854775807))\n";

const REMOVED: &str = "checks proved and removed (";

fn run_binary(path: &Path) -> Ran {
    let output = Command::new(path).output().expect("run the built program");
    Ran {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code(),
    }
}

#[test]
fn a_release_build_removes_proved_checks_unless_told_to_keep_them() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new("removal");
    temp.write("main.au", REMOVABLE);
    let out = format!("out{}", std::env::consts::EXE_SUFFIX);
    let binary = temp.0.join(&out);
    for (flags, removes) in [
        (&[][..], true),
        (&["--remove-proved-checks"], true),
        (&["--no-verify", "--remove-proved-checks"], true),
        (&["--keep-proved-checks"], false),
        (&["--no-verify"], false),
        (&["--debug"], false),
        (&["--debug", "--remove-proved-checks"], false),
    ] {
        let mut args = vec!["build", "-o", &out];
        args.extend(flags);
        args.push("main.au");
        let build = aura(&temp.0, &args);
        assert_eq!(build.code, Some(0), "{flags:?}: {}", build.stderr);
        assert_eq!(
            build.stderr.contains(REMOVED),
            removes,
            "{flags:?}: {}",
            build.stderr
        );
        // The addition nobody proved still traps in every build.
        let run = run_binary(&binary);
        assert_eq!(run.stdout, "9\n", "{flags:?}: {}", run.stderr);
        assert_eq!(run.code, Some(1), "{flags:?}: {}", run.stderr);
        assert!(run.stderr.contains("error[AU4002]"), "{}", run.stderr);
    }

    let both = aura(
        &temp.0,
        &[
            "build",
            "-o",
            &out,
            "--keep-proved-checks",
            "--remove-proved-checks",
            "main.au",
        ],
    );
    assert_eq!(both.code, Some(2), "{}", both.stderr);
    assert!(
        both.stderr.contains("cannot be used together"),
        "{}",
        both.stderr
    );

    // Level `off` verifies nothing, so nothing goes.
    temp.write(
        "Aura.toml",
        &format!("{MANIFEST}\n[verify]\nlevel = \"off\"\n"),
    );
    temp.write("src/main.au", REMOVABLE);
    let off = aura(&temp.0, &["build", "-o", &out, "src/main.au"]);
    assert_eq!(off.code, Some(0), "{}", off.stderr);
    assert!(!off.stderr.contains(REMOVED), "{}", off.stderr);
}

#[test]
fn a_requires_one_caller_does_not_prove_still_stops_a_release_build() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new("removal-requires");
    // The first call is proved. Nothing proves the one in the trusted body.
    temp.write(
        "main.au",
        r#"def largest(xs: list[int64], at: int64) -> int64:
    requires 0 <= at and at < len(xs)
    requires forall(x in xs, x <= xs[at])
    return xs[at]

@trusted("the caller picks the place")
def guess(xs: list[int64], at: int64) -> int64:
    return largest(xs, at)

def main():
    xs = [1, 2, 3]
    print(largest(xs, 2))
    print(guess(xs, 1))
"#,
    );
    let out = format!("out{}", std::env::consts::EXE_SUFFIX);
    let build = aura(&temp.0, &["build", "-o", &out, "main.au"]);
    assert_eq!(build.code, Some(0), "{}", build.stderr);
    assert!(build.stderr.contains(REMOVED), "{}", build.stderr);
    let run = run_binary(&temp.0.join(&out));
    assert_eq!(run.stdout, "3\n", "{}", run.stderr);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains("error[AU4009]"), "{}", run.stderr);
}

#[test]
fn without_a_solver_a_build_removes_only_what_the_engine_proves() {
    let temp = TempDir::new("removal-no-solver");
    temp.write("main.au", REMOVABLE);
    let missing = temp.0.join("missing").join("z3");
    let env = [("AURA_SMT_SOLVER", missing.to_str().expect("utf-8 path"))];
    let out = format!("out{}", std::env::consts::EXE_SUFFIX);
    let build = aura_with(&temp.0, &["build", "-o", &out, "main.au"], &env);
    assert_eq!(build.code, Some(0), "{}", build.stderr);
    assert_eq!(build.stderr.matches("warning[AU5152]").count(), 1);
    assert!(build.stderr.contains(REMOVED), "{}", build.stderr);
    let run = run_binary(&temp.0.join(&out));
    assert_eq!(run.stdout, "9\n", "{}", run.stderr);
    assert!(run.stderr.contains("error[AU4002]"), "{}", run.stderr);
    // Asking for the removal needs the solver.
    let asked = aura_with(
        &temp.0,
        &["build", "--remove-proved-checks", "-o", &out, "main.au"],
        &env,
    );
    assert_eq!(asked.code, Some(1), "{}", asked.stderr);
    assert!(asked.stderr.contains("AU5103"), "{}", asked.stderr);
}

#[cfg(unix)]
#[test]
fn a_solver_that_fails_on_the_proofs_does_not_stop_a_build() {
    use std::os::unix::fs::PermissionsExt;
    let temp = TempDir::new("removal-solver-error");
    // The program states nothing, so only the removal asks the solver.
    // The engine leaves the product to it.
    temp.write(
        "main.au",
        "def at(xs: list[int64], i: int64) -> int64:\n    if i > 2 and i * i < len(xs):\n        return xs[i]\n    return 0\n\ndef main():\n    print(at([1, 2, 3], 1))\n",
    );
    let z3 = temp.0.join("z3");
    fs::write(
        &z3,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'Z3 version 0.0.1-broken'; exit 0; fi\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *check-sat*) echo '(error \"broken\")' ;;\n    *echo*) echo \"$line\" | sed 's/.*echo \"\\(.*\\)\".*/\\1/' ;;\n  esac\ndone\n",
    )
    .expect("write stand-in solver");
    fs::set_permissions(&z3, fs::Permissions::from_mode(0o755)).expect("chmod");
    let env = [("AURA_SMT_SOLVER", z3.to_str().expect("utf-8 path"))];
    let build = aura_with(&temp.0, &["build", "-o", "out", "main.au"], &env);
    assert_eq!(build.code, Some(0), "{}", build.stderr);
    assert!(
        build
            .stderr
            .contains("every run-time check is kept, because the SMT solver refused"),
        "{}",
        build.stderr
    );
    assert_eq!(run_binary(&temp.0.join("out")).stdout, "0\n");
    // Asking for the removal needs the proofs.
    let asked = aura_with(
        &temp.0,
        &["build", "--remove-proved-checks", "-o", "out", "main.au"],
        &env,
    );
    assert_eq!(asked.code, Some(1), "{}", asked.stderr);
    assert!(asked.stderr.contains("AU5103"), "{}", asked.stderr);
}

#[test]
fn a_function_imported_as_len_reads_the_whole_old_value() {
    let temp = TempDir::new("old-len");
    temp.write(
        "sizes.au",
        "public spec def first(xs: list[int64]) -> int64:\n    return xs[0]\n",
    );
    temp.write(
        "main.au",
        r#"from sizes import first as len

def push(xs: mut list[int64], x: int64):
    ensures len(old(xs)) == 5
    ensures old(xs).len() == 3
    xs.append(x)

def main():
    mut xs = [5, 6, 7]
    push(xs, 1)
    print(xs)
"#,
    );
    let ran = aura(&temp.0, &["run", "--no-verify", "main.au"]);
    assert_eq!(ran.stdout, "[5, 6, 7, 1]\n", "{}", ran.stderr);
}

#[test]
fn a_bad_verify_section_is_au2151() {
    let temp = TempDir::new("bad-level");
    temp.write(
        "Aura.toml",
        &format!("{MANIFEST}\n[verify]\nlevel = \"loose\"\n"),
    );
    temp.write("src/main.au", "def main():\n    print(1)\n");
    let run = aura(&temp.0, &["run", "src/main.au"]);
    assert_eq!(run.code, Some(1));
    assert!(
        run.stderr
            .contains("error[AU2151]: invalid `[verify]` section"),
        "{}",
        run.stderr
    );
}

#[test]
fn an_imported_module_of_the_package_is_verified() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new("imports");
    temp.write("Aura.toml", MANIFEST);
    temp.write(
        "src/util.au",
        "public def wrong(x: int64) -> int64:\n    ensures result > x\n    return x\n",
    );
    temp.write(
        "src/main.au",
        "import util\n\ndef main():\n    print(util.wrong(1))\n",
    );
    let run = aura(&temp.0, &["run", "src/main.au"]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains("util.au"), "{}", run.stderr);
    assert!(run.stderr.contains("AU5151"), "{}", run.stderr);
}

#[test]
fn aura_test_verifies_imported_modules_but_not_the_tests_own_asserts() {
    if !have_solver() {
        return;
    }
    let temp = TempDir::new("tests");
    temp.write("Aura.toml", MANIFEST);
    temp.write("src/util.au", "public def double(x: int64) -> int64:\n    requires 0 <= x and x < 100\n    ensures result == x * 2\n    return x * 2\n");
    // `two` has no `ensures`, so neither the call's `requires` nor the
    // assert is proved; the assert is the test's own oracle.
    temp.write("tests/util_test.au", "import util\n\ndef two() -> int64:\n    return 2\n\ndef test_double():\n    assert util.double(two()) == 4\n");
    let passing = aura(&temp.0, &["test"]);
    assert_eq!(
        passing.code,
        Some(0),
        "{}{}",
        passing.stdout,
        passing.stderr
    );
    assert!(!passing.stderr.contains("AU5151"), "{}", passing.stderr);

    temp.write("src/util.au", "public def double(x: int64) -> int64:\n    requires 0 <= x and x < 100\n    ensures result == x + x + 1\n    return x * 2\n");
    let stopped = aura(&temp.0, &["test"]);
    assert_eq!(
        stopped.code,
        Some(1),
        "{}{}",
        stopped.stdout,
        stopped.stderr
    );
    assert!(stopped.stderr.contains("AU5151"), "{}", stopped.stderr);
    // Without verification the broken `ensures` is caught by the run.
    let skipped = aura(&temp.0, &["test", "--no-verify"]);
    assert_eq!(
        skipped.code,
        Some(1),
        "{}{}",
        skipped.stdout,
        skipped.stderr
    );
    assert!(skipped.stderr.contains("AU5153"), "{}", skipped.stderr);
    assert!(skipped.stderr.contains("AU4009"), "{}", skipped.stderr);
}

#[test]
fn without_a_solver_the_build_warns_once_and_goes_on() {
    let temp = TempDir::new("no-solver");
    temp.write("main.au", BROKEN);
    let missing = temp.0.join("missing").join("z3");
    let run = aura_with(
        &temp.0,
        &["run", "main.au"],
        &[("AURA_SMT_SOLVER", missing.to_str().expect("utf-8 path"))],
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(run.stdout, "6\n");
    assert_eq!(
        run.stderr.matches("warning[AU5152]").count(),
        1,
        "{}",
        run.stderr
    );
    // `aura verify` still needs a solver.
    let verify = aura_with(
        &temp.0,
        &["verify", "main.au"],
        &[("AURA_SMT_SOLVER", missing.to_str().expect("utf-8 path"))],
    );
    assert_eq!(verify.code, Some(1));
    assert!(verify.stderr.contains("AU5103"), "{}", verify.stderr);
}

#[cfg(unix)]
#[test]
fn the_solver_folder_next_to_aura_comes_before_path() {
    use std::os::unix::fs::PermissionsExt;
    let temp = TempDir::new("bundled");
    let bin = temp.0.join("bin");
    let solver = bin.join("solver");
    fs::create_dir_all(&solver).expect("solver folder");
    let aura_copy = bin.join("aura");
    if fs::hard_link(env!("CARGO_BIN_EXE_aura"), &aura_copy).is_err() {
        fs::copy(env!("CARGO_BIN_EXE_aura"), &aura_copy).expect("copy aura");
    }
    // A stand-in Z3 that names itself and answers every query `unsat`.
    let z3 = solver.join("z3");
    fs::write(
        &z3,
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'Z3 version 0.0.1-bundled'; exit 0; fi\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *check-sat*) echo unsat ;;\n    *echo*) echo \"$line\" | sed 's/.*echo \"\\(.*\\)\".*/\\1/' ;;\n  esac\ndone\n",
    )
    .expect("write stand-in solver");
    fs::set_permissions(&z3, fs::Permissions::from_mode(0o755)).expect("chmod");
    temp.write("main.au", PROVED);
    let output = Command::new(&aura_copy)
        .current_dir(&temp.0)
        .env("AURA_CACHE_DIR", temp.0.join(".aura-cache"))
        .env_remove("AURA_SMT_SOLVER")
        .env("PATH", "/usr/bin:/bin")
        .args(["verify", "main.au"])
        .output()
        .expect("run aura");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Z3 version 0.0.1-bundled"),
        "{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
