use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

fn command(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aura"))
        .current_dir(directory)
        .arg("bench")
        .args(args)
        .output()
        .expect("launch aura bench")
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "invalid benchmark report: {error}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        Self::with_timestamp(nonce.as_nanos())
    }

    fn with_timestamp(timestamp: u128) -> Self {
        static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!(
            "aura-bench-test-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn bench_tests_create_distinct_sandboxes_on_the_same_clock_tick() {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let first = Sandbox::with_timestamp(timestamp);
    let second = Sandbox::with_timestamp(timestamp);
    assert_ne!(first.0, second.0);
}

#[test]
fn bench_runs_the_example_natively_and_compares_a_saved_baseline() {
    let sandbox = Sandbox::new();
    let tests = sandbox.0.join("tests");
    fs::create_dir(&tests).unwrap();
    fs::create_dir(sandbox.0.join("src")).unwrap();
    fs::write(
        sandbox.0.join("Aura.toml"),
        "[package]\nname = \"bench_example\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    let example = include_str!("../../../examples/tooling/benchmarks.au");
    // This inactive arm must never be type-checked in a release build.
    let source = format!(
        "import build\nif build.debug:\n    def bench_checksum(seed: int64) -> int64:\n        return bad_name\nelse:\n{}\n\ndef bench_checksum_print():\n    print(\"benchmark output\")\n\ndef bench_unused():\n    assert false\n",
        example.lines().map(|line| format!("    {line}\n")).collect::<String>()
    );
    fs::write(tests.join("measure.au"), source.replace('\n', "\r\n")).unwrap();

    let baseline = sandbox.0.join(".aura").join("bench").join("base.json");
    fs::create_dir_all(baseline.parent().unwrap()).unwrap();
    fs::write(&baseline, "old baseline contents").unwrap();

    let saved = command(&sandbox.0, &["-k", "checksum", "--save", "base"]);
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let text = String::from_utf8(saved.stdout).unwrap();
    assert!(text.contains("tests/measure.au::bench_checksum"));
    assert!(text.contains("tests/measure.au::bench_checksum_print"));
    assert!(text.contains("median") && text.contains("spread") && text.contains("iterations"));
    assert!(!text.contains("benchmark output"));

    let output: Value = serde_json::from_slice(&fs::read(&baseline).unwrap()).unwrap();
    assert_eq!(output["schema_version"], 1);
    let benchmarks = output["benchmarks"].as_array().unwrap();
    assert_eq!(benchmarks.len(), 2);
    let first = &benchmarks[0];
    assert_eq!(first["name"], "tests/measure.au::bench_checksum");
    let second = &benchmarks[1];
    assert_eq!(second["name"], "tests/measure.au::bench_checksum_print");
    for result in benchmarks {
        assert!(result["median_ns"].as_f64().unwrap() > 0.0);
        assert!(result["spread_ns"].as_f64().unwrap() >= 0.0);
        assert!(result["iterations"].as_u64().unwrap() >= 15);
    }

    // Pin a much faster baseline so the regression status does not depend
    // on two real measurements happening to differ by a set percentage.
    write_baseline(&baseline, 0.000_001);
    let compared = command(
        &sandbox.0,
        &[
            "--json",
            "-k",
            "checksum",
            "--compare",
            "base",
            "--fail-threshold",
            "0",
        ],
    );
    assert_eq!(compared.status.code(), Some(1));
    let compared_report = report(&compared);
    let compared = compared_report["benchmarks"].as_array().unwrap();
    assert!(compared[0]["change_percent"].as_f64().unwrap() > 0.0);
    assert_eq!(compared[0]["regressed"], true);
    assert_eq!(
        compared[1]["name"],
        "tests/measure.au::bench_checksum_print"
    );
    assert!(compared[1]["change_percent"].is_null());
    assert_eq!(compared[1]["regressed"], false);
}

fn write_baseline(path: &Path, median: f64) {
    fs::write(
        path,
        serde_json::to_vec(&json!({
            "schema_version": 1,
            "benchmarks": [{"name": "tests/measure.au::bench_checksum", "median_ns": median}],
        }))
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn bench_reports_usage_and_source_errors() {
    let sandbox = Sandbox::new();
    for args in [
        &["--save", "../outside"][..],
        &["--fail-threshold", "5"],
        &["--compare", "base", "--fail-threshold", "NaN"],
    ] {
        let output = command(&sandbox.0, args);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("aura bench"));
    }
    let source = sandbox.0.join("bad.au");
    fs::write(&source, "def bench_bad(value: str):\n    pass\n").unwrap();
    let output = command(&sandbox.0, &["bad.au"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("AU2110") && stderr.contains("bench_bad"));

    fs::write(
        &source,
        "def bench_good():\n    pass\n\ndef main():\n    pass\n",
    )
    .unwrap();
    let output = command(&sandbox.0, &["bad.au"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("AU2111"));
}

#[test]
fn bench_rejects_missing_and_malformed_baselines() {
    let sandbox = Sandbox::new();
    let output = command(&sandbox.0, &["--compare", "missing"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("failed to read baseline"));
    let directory = sandbox.0.join(".aura").join("bench");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("bad.json"),
        r#"{"schema_version":11,"benchmarks":[]}"#,
    )
    .unwrap();
    let output = command(&sandbox.0, &["--compare", "bad"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid benchmark baseline"));
}
