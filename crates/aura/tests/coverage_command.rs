use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let path =
            std::env::temp_dir().join(format!("aura-{name}-{}-{stamp:?}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn aura_at(path: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aura"));
    command.current_dir(path);
    command
}

fn install_example(path: &Path) {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("packages")
        .join("test_coverage");
    fs::copy(package.join("Aura.toml"), path.join("Aura.toml")).unwrap();
    for (directory, file) in [("src", "subject.au"), ("tests", "coverage.au")] {
        fs::create_dir(path.join(directory)).unwrap();
        fs::copy(
            package.join(directory).join(file),
            path.join(directory).join(file),
        )
        .unwrap();
    }
}

#[test]
fn coverage_tracks_package_lines_and_taken_edges_without_consuming_stdout() {
    let temp = TempDir::new("coverage-package");
    install_example(&temp.0);
    let output = aura_at(&temp.0)
        .args([
            "test",
            "--coverage",
            "--coverage-lcov",
            "trace.info",
            "--format",
            "json",
            "-k",
            "test_positive",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["summary"]["selected"], 1);
    assert_eq!(report["tests"][0]["stdout"], "test output\n");
    let files = report["coverage"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{files:?}");
    let subject = files
        .iter()
        .find(|file| file["file"] == "src/subject.au")
        .unwrap();
    assert_eq!(subject["lines"], serde_json::json!({"hit": 2, "total": 3}));
    // The `ensures` check is a branch point too: two outcomes for the `if`
    // and two for the clause, one of each taken.
    assert_eq!(
        subject["branches"],
        serde_json::json!({"hit": 2, "total": 4})
    );
    let lcov = fs::read_to_string(temp.0.join("trace.info")).unwrap();
    let section = lcov
        .split("end_of_record")
        .find(|section| section.contains("subject.au"))
        .unwrap();
    for item in ["DA:3,1", "DA:4,1", "DA:5,0", "BRF:4", "BRH:2"] {
        assert!(section.lines().any(|line| line == item), "{section}");
    }
    let html = fs::read_to_string(
        temp.0
            .join("target")
            .join("aura-coverage")
            .join("index.html"),
    )
    .unwrap();
    assert!(html.contains("positive &lt;value&gt;"));
    assert!(html.contains("non-positive &amp; value"));
}

#[test]
fn coverage_reports_failed_cases_and_validates_options_and_paths() {
    let temp = TempDir::new("coverage-options");
    fs::write(
        temp.0.join("script.au"),
        "assert false, \"reported failure\"\r\n",
    )
    .unwrap();
    let failed = aura_at(&temp.0)
        .args([
            "test",
            "--coverage",
            "--coverage-html",
            "report",
            "script.au",
        ])
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(stderr.contains("reported failure"), "{stderr}");
    assert!(String::from_utf8_lossy(&failed.stdout).contains("script.au: lines 1/1"));
    assert!(temp.0.join("report").join("index.html").is_file());
    fs::write(temp.0.join("script.au"), "assert true\r\n").unwrap();
    let error = aura_at(&temp.0)
        .args([
            "test",
            "--coverage",
            "--coverage-html",
            "script.au",
            "script.au",
        ])
        .output()
        .unwrap();
    assert_eq!(error.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&error.stderr).contains("coverage"));
    for args in [
        &(["--coverage-html", "report"][..]),
        &(["--coverage", "--coverage-lcov"][..]),
        &(["--coverage", "--coverage"][..]),
    ] {
        let error = aura_at(&temp.0).arg("test").args(args).output().unwrap();
        assert_eq!(error.status.code(), Some(2));
    }
    let plain = aura_at(&temp.0)
        .args(["test", "--format", "json", "script.au"])
        .output()
        .unwrap();
    assert!(plain.status.success());
    let report: serde_json::Value = serde_json::from_slice(&plain.stdout).unwrap();
    assert!(report.get("coverage").is_none());
    assert!(!temp.0.join("target").exists());
}

#[test]
fn coverage_counts_task_workers_but_excludes_external_modules() {
    let temp = TempDir::new("coverage-workers");
    let package = temp.0.join("app");
    fs::create_dir(&package).unwrap();
    install_example(&package);
    let dependency = temp.0.join("coverage_dep");
    let dependency_source = dependency.join("src");
    fs::create_dir_all(&dependency_source).unwrap();
    fs::write(
        dependency.join("Aura.toml"),
        "[package]\nname = 'coverage_dep'\nversion = '0.1.0'\nedition = '2026'\n",
    )
    .unwrap();
    fs::write(
        dependency_source.join("answers.au"),
        "public def answer() -> int32:\n    return 5\n",
    )
    .unwrap();
    let manifest = package.join("Aura.toml");
    let template = fs::read_to_string(&manifest).unwrap();
    let path = Path::new("..")
        .join("coverage_dep")
        .to_string_lossy()
        .into_owned();
    fs::write(
        &manifest,
        format!("{template}\n[dependencies]\ncoverage_dep = {{ path = '{path}' }}\n"),
    )
    .unwrap();
    let task_file = package.join("tests").join("task.au");
    fs::write(
        &task_file,
        "\
import coverage_dep.answers

def worker() -> int32:
    return coverage_dep.answers.answer()

def test_worker():
    with TaskGroup() as group:
        task = group.start(worker)
        assert task.result_or(-1, timeout=2s) == 5
",
    )
    .unwrap();
    let run = aura_at(&package)
        .args([
            "test",
            "--coverage",
            "--coverage-lcov",
            "trace.info",
            "--format",
            "json",
        ])
        .arg(&task_file)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    let files = report["coverage"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    assert_eq!(files[0]["file"], "tests/task.au");
    let lcov = fs::read_to_string(package.join("trace.info")).unwrap();
    assert!(lcov.lines().any(|line| line == "DA:4,1"), "{lcov}");
    assert!(!lcov.contains("answers.au"), "{lcov}");
}
