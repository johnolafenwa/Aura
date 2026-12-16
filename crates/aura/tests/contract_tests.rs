//! Contract test discovery and execution through the CLI.
use serde_json::Value;
use std::{fs, process::Command};

fn run(name: &str, success: bool) -> Value {
    let dir = std::env::temp_dir().join(format!("aura-contract-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = format!("{name}.au");
    fs::copy(
        std::path::Path::new("tests")
            .join("contract_cases")
            .join(&file),
        dir.join(&file),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aura"))
        .current_dir(&dir)
        .env("AURA_CACHE_DIR", dir.join("cache"))
        .args([
            "test",
            "--contracts",
            "--cases",
            "8",
            "--seed",
            "42",
            "--format",
            "json",
            &file,
        ])
        .output()
        .unwrap();
    assert_eq!(
        fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "au"))
            .count(),
        1
    );
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(output.status.success(), success, "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"))
}

#[test]
fn catches_a_broken_trusted_postcondition() {
    let result = run("broken", false);
    let failure = &result["functions"][0];
    assert_eq!(failure["function"], "broken");
    assert_eq!(failure["code"], "AU4009");
    assert_ne!(failure["inputs"]["x"], "1");
    assert_eq!(result, run("broken", false));
}

#[test]
fn rejects_bad_candidates_and_reports_stubs() {
    let result = run("correct", true);
    let functions = result["functions"].as_array().unwrap();
    assert!(
        functions
            .iter()
            .any(|f| f["function"] == "keep" && f["passed"] == 8 && f["rejected"] != 0),
        "{result}"
    );
    assert!(
        functions
            .iter()
            .any(|f| f["function"] == "later" && f["skip"] == "todo"),
        "{result}"
    );
}

#[test]
fn solver_finds_a_sparse_input() {
    if Command::new("z3").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none());
        return;
    }
    let result = run("rare", false);
    assert_eq!(
        result["functions"][0]["inputs"]["x"], "123456789",
        "{result}"
    );
}

#[test]
fn nested_requires_is_a_failure() {
    let result = run("nested", false);
    assert_eq!(result["functions"][0]["function"], "outer");
    assert_eq!(result["functions"][0]["code"], "AU4009");
}

#[test]
fn errors_on_bad_limits() {
    for flag in ["--cases", "--timeout"] {
        let output = Command::new(env!("CARGO_BIN_EXE_aura"))
            .args(["test", "--contracts", flag, "0"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains(flag));
    }
}

#[test]
fn package_mode_and_human_output() {
    let dir = std::env::temp_dir().join(format!("aura-contract-package-{}", std::process::id()));
    let src = dir.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        dir.join("Aura.toml"),
        "[package]\nname = \"math\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    fs::write(
        src.join("math.au"),
        include_str!("contract_cases/correct.au").replace('\n', "\r\n"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_aura"))
        .current_dir(&dir)
        .env("AURA_CACHE_DIR", dir.join("cache"))
        .args(["test", "--contracts", "--cases", "5"])
        .output()
        .unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("keep")
            && stdout.contains("5 passed")
            && stdout.contains("later")
            && stdout.contains("todo"),
        "{stdout}"
    );
}

#[test]
fn checks_functions_with_only_a_loop_contract() {
    let result = run("invariant", false);
    assert_eq!(result["functions"][0]["code"], "AU4009");
}

#[test]
fn exercises_runtime_checked_arithmetic() {
    let result = run("runtime", false);
    let row = &result["functions"][0];
    assert_eq!(row["status"], "runtime-checked");
    assert_eq!(row["inputs"]["x"], i64::MAX.to_string());
}
