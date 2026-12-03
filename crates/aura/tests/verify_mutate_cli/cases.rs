use super::{aura_bin, repo_root, smt_solver_available, TempDir};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn report(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "expected a mutation report: {error}\n{}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn mutation_scores_and_runs_tests_in_package_copies() {
    if !smt_solver_available() {
        return;
    }
    let fixture = repo_root().join(PathBuf::from_iter([
        "crates",
        "aura-mutate",
        "tests",
        "fixtures",
        "with-tests",
    ]));
    let temp = TempDir::new("aura-verify-mutate");
    for name in ["src", "tests"] {
        fs::create_dir(temp.path().join(name)).unwrap();
    }
    for name in [
        PathBuf::from("Aura.toml"),
        Path::new("src").join("calc.au"),
        Path::new("tests").join("calc_test.au"),
    ] {
        fs::copy(fixture.join(&name), temp.path().join(&name)).unwrap();
    }
    let source = temp.path().join("src").join("calc.au");
    let original = fs::read(&source).unwrap();

    let output = Command::new(aura_bin())
        .current_dir(temp.path())
        .args([
            "verify",
            "--mutate",
            "--mutate-tests",
            "--operators",
            "off-by-one",
            "--format",
            "json",
            "--min-score",
            "10",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = report(&output);
    assert_eq!(report["summary"]["survived"], 2);
    assert_eq!(report["summary"]["score"], 0.0);
    assert_eq!(report["summary"]["equivalent_suspect"], 1);
    let mutants = report["mutants"].as_array().unwrap();
    assert_eq!(mutants[0]["outcome"], "equivalent-suspect");
    assert_eq!(mutants[0]["tests"], "passed");
    assert_eq!(mutants[1]["outcome"], "survived");
    assert_eq!(mutants[1]["tests"], "killed");
    assert_eq!(fs::read(source).unwrap(), original);
    assert!(!temp.path().join("Aura.lock").exists());
}

#[test]
fn mutation_rejects_unknown_operators() {
    let output = Command::new(aura_bin())
        .args(["verify", "--mutate", "--operators", "missing-op"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing-op"));
}

#[test]
fn ordinary_verify_keeps_mutation_spelling_in_option_values() {
    if !smt_solver_available() {
        return;
    }
    let temp = TempDir::new("aura-verify-ordinary");
    let file = temp.path().join("ordinary.au");
    fs::write(&file, "def plain() -> int64:\n    return 2\n").unwrap();
    let output = Command::new(aura_bin())
        .args(["verify", "--function", "--mutate", "--format", "json"])
        .arg(file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(report(&output)["obligations"].is_array());
}

#[test]
fn mutation_preserves_the_workspace_lockfile_context() {
    if !smt_solver_available() {
        return;
    }
    let temp = TempDir::new("aura-verify-mutate-workspace");
    let app = temp.path().join("app");
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(
        temp.path().join("Aura.toml"),
        "[workspace]\nmembers = [\"app\"]\n",
    )
    .unwrap();
    let lock = temp.path().join("Aura.lock");
    fs::write(&lock, "version = 1\n").unwrap();
    let member_lock = app.join("Aura.lock");
    fs::write(&member_lock, "version = 999\n").unwrap();
    fs::write(
        app.join("Aura.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(
        app.join("src").join("main.au"),
        "def f() -> int64:\n    ensures result >= 0\n    return 2 + 3 + 4 + 5\n",
    )
    .unwrap();
    let output = Command::new(aura_bin())
        .current_dir(&app)
        .args([
            "verify",
            "--mutate",
            "--operators",
            "off-by-one",
            "--jobs",
            "4",
            "--timeout",
            "30000",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report = report(&output);
    assert_eq!(report["summary"]["survived"], 8, "{report}");
    assert_eq!(fs::read_to_string(lock).unwrap(), "version = 1\n");
    assert_eq!(fs::read_to_string(member_lock).unwrap(), "version = 999\n");
}

#[test]
fn trusted_bodies_are_undecided() {
    if !smt_solver_available() {
        return;
    }
    let temp = TempDir::new("aura-verify-mutate-trusted");
    let file = temp.path().join("trusted.au");
    fs::write(
        &file,
        concat!(
            "@trusted(\"the body has not been proved\")\n",
            "def choose() -> int64:\n",
            "    ensures result >= 0\n",
            "    return 2\n",
        ),
    )
    .unwrap();
    let output = Command::new(aura_bin())
        .args([
            "verify",
            "--mutate",
            "--operators",
            "off-by-one",
            "--format",
            "json",
        ])
        .arg(file)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report = report(&output);
    assert_eq!(report["summary"]["survived"], 0, "{report}");
    assert_eq!(report["summary"]["undecided"], 2, "{report}");
}
