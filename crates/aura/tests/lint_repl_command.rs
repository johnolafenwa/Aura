//! `aura lint` and `aura repl` as commands: output, exit status, package
//! settings and fixes.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let unique = format!(
            "{prefix}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock follows the unix epoch")
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn aura(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aura"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("aura should start")
}

fn aura_with_input(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aura"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("aura should start");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write input");
    child.wait_with_output().expect("aura should finish")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const UNTIDY: &str =
    "import json\n\ndef main():\n    flag = true\n    if flag == true:\n        print(f\"yes\")\n";

#[test]
fn lint_reports_warnings_and_succeeds() {
    let dir = TempDir::new("aura-lint-warn");
    fs::write(dir.path.join("main.au"), UNTIDY).expect("source");
    let output = aura(&dir.path, &["lint", "main.au"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{text}{}", stderr(&output));
    assert!(
        text.contains("warning[AU2200]: `import json` is never used"),
        "{text}"
    );
    assert!(text.contains("warning[AU2274]"), "{text}");
    assert!(text.contains("warning[AU2277]"), "{text}");
    assert!(text.ends_with("3 warnings, 0 errors in 1 file\n"), "{text}");
}

#[test]
fn lint_of_a_clean_directory_prints_ok() {
    let dir = TempDir::new("aura-lint-clean");
    fs::write(dir.path.join("main.au"), "def main():\n    print(1)\n").expect("source");
    let output = aura(&dir.path, &["lint"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), "ok\n");
}

#[test]
fn deny_makes_a_rule_fail_the_command() {
    let dir = TempDir::new("aura-lint-deny");
    fs::write(dir.path.join("main.au"), UNTIDY).expect("source");
    let output = aura(&dir.path, &["lint", "--deny", "unused-import", "main.au"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.contains("error[AU2200]"), "{text}");
    let output = aura(
        &dir.path,
        &["lint", "-A", "all", "-W", "plain-fstring", "main.au"],
    );
    assert!(stdout(&output).ends_with("1 warning, 0 errors in 1 file\n"));
}

#[test]
fn json_output_is_one_document_with_rule_names() {
    let dir = TempDir::new("aura-lint-json");
    fs::write(dir.path.join("main.au"), UNTIDY).expect("source");
    let output = aura(&dir.path, &["lint", "--format", "json", "main.au"]);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["summary"]["warnings"], 3);
    assert_eq!(report["summary"]["files"], 1);
    let first = &report["diagnostics"][0];
    assert_eq!(first["code"], "AU2200");
    assert_eq!(first["rule"], "unused-import");
    assert_eq!(first["severity"], "warning");
    assert_eq!(first["edits"][0]["applicability"], "machine-applicable");
}

#[test]
fn fix_applies_safe_edits_in_place() {
    let dir = TempDir::new("aura-lint-fix");
    let path = dir.path.join("main.au");
    fs::write(&path, UNTIDY).expect("source");
    let output = aura(&dir.path, &["lint", "--fix", "main.au"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(0), "{text}");
    assert!(text.contains("fixed 3 problems"), "{text}");
    assert_eq!(
        fs::read_to_string(&path).expect("fixed source"),
        "\ndef main():\n    flag = true\n    if flag:\n        print(\"yes\")\n"
    );
    assert!(text.ends_with("ok\n"), "{text}");
}

#[test]
fn the_package_lint_section_applies() {
    let dir = TempDir::new("aura-lint-package");
    fs::write(
        dir.path.join("Aura.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2026\"\n\n[lint]\nallow = [\"unused-import\", \"plain-fstring\"]\ndeny = [\"bool-comparison\"]\n",
    )
    .expect("manifest");
    fs::create_dir_all(dir.path.join("src")).expect("src");
    fs::write(dir.path.join("src/main.au"), UNTIDY).expect("source");
    let output = aura(&dir.path, &["lint", "src"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(text.ends_with("0 warnings, 1 error in 1 file\n"), "{text}");
    assert!(text.contains("error[AU2274]"), "{text}");
    fs::write(dir.path.join("Aura.toml"), "[lint]\nallow = [\"nope\"]\n").expect("manifest");
    let output = aura(&dir.path, &["lint", "src"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("AU1230"), "{}", stdout(&output));
}

#[test]
fn a_file_that_does_not_check_is_an_error() {
    let dir = TempDir::new("aura-lint-broken");
    fs::write(
        dir.path.join("main.au"),
        "def main():\n    print(missing)\n",
    )
    .expect("source");
    let output = aura(&dir.path, &["lint", "main.au"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("error[AU2001]"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn lint_usage_errors_exit_with_two() {
    let dir = TempDir::new("aura-lint-usage");
    for args in [
        &["lint", "--deny", "nope"][..],
        &["lint", "--deny"],
        &["lint", "--format", "xml"],
        &["lint", "--wat"],
    ] {
        let output = aura(&dir.path, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
    let missing = aura(&dir.path, &["lint", "missing.au"]);
    assert_eq!(missing.status.code(), Some(1));
}

#[test]
fn lint_rules_lists_every_rule() {
    let dir = TempDir::new("aura-lint-rules");
    let output = aura(&dir.path, &["lint", "--rules"]);
    let text = stdout(&output);
    assert!(text.contains("AU2200  unused-import"), "{text}");
    assert!(
        text.contains("AU2272  unused-parameter         allow"),
        "{text}"
    );
    let output = aura(&dir.path, &["lint", "--rules", "--format", "json"]);
    let rules: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(rules["rules"][0]["name"], "unused-variable");
}

#[test]
fn repl_runs_piped_input_without_prompts() {
    let dir = TempDir::new("aura-repl-pipe");
    let input = "x = 20\nx * 2 + 2\ndef greet(name: str) -> str:\n    return f\"hi {name}\"\n\ngreet(\"aura\")\n:quit\nprint(\"not reached\")\n";
    let output = aura_with_input(&dir.path, &["repl"], input);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "42\nhi aura\n");
}

#[test]
fn repl_reports_errors_and_fails_when_piped() {
    let dir = TempDir::new("aura-repl-error");
    let output = aura_with_input(&dir.path, &["repl"], "1 + \"a\"\n2 + 2\n");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "4\n");
    assert!(stderr(&output).contains("error["), "{}", stderr(&output));
}

#[test]
fn repl_load_starts_from_a_file_and_imports_resolve_beside_it() {
    let dir = TempDir::new("aura-repl-load");
    fs::write(
        dir.path.join("shapes.au"),
        "public def area(width: int64, height: int64) -> int64:\n    return width * height\n",
    )
    .expect("module");
    fs::write(
        dir.path.join("start.au"),
        "from shapes import area\nside = 3\n",
    )
    .expect("start");
    let output = aura_with_input(
        &dir.path,
        &["repl", "--load", "start.au"],
        "area(side, 4)\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), "12\n");
    let usage = aura(&dir.path, &["repl", "--wat"]);
    assert_eq!(usage.status.code(), Some(2));
    let usage = aura(&dir.path, &["repl", "--load"]);
    assert_eq!(usage.status.code(), Some(2));
}
