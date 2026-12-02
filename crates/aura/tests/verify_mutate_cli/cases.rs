use super::{aura_bin, repo_root, smt_solver_available, TempDir};
use std::fs;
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
    let fixture = repo_root().join("crates/aura-mutate/tests/fixtures/with-tests");
    let temp = TempDir::new("aura-verify-mutate");
    for name in ["src", "tests"] {
        fs::create_dir(temp.path().join(name)).unwrap();
    }
    for name in ["Aura.toml", "src/calc.au", "tests/calc_test.au"] {
        fs::copy(fixture.join(name), temp.path().join(name)).unwrap();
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
    for mutant in report["mutants"].as_array().unwrap() {
        assert_eq!(mutant["outcome"], "survived");
        assert_eq!(mutant["tests"], "killed");
    }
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
