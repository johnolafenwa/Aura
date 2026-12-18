use serde_json::{json, Value};
use std::process::Command;

fn aura() -> Command {
    Command::new(env!("CARGO_BIN_EXE_aura"))
}

#[test]
fn reports_all_ten_in_source_order_before_execution() {
    let path = std::env::current_dir()
        .unwrap()
        .join("tests")
        .join("diagnostics")
        .join("ten.au");
    for command in ["check", "run", "build"] {
        let mut invocation = aura();
        invocation.arg(command);
        if command == "build" {
            invocation
                .arg("-o")
                .arg(std::env::temp_dir().join("aura-invalid-ten"));
        }
        let output = invocation
            .args(["--format", "json"])
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&output.stderr).unwrap();
        let diagnostics = report["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics.len(), 10, "{report}");
        for (index, diagnostic) in diagnostics.iter().enumerate() {
            assert_eq!(diagnostic["code"], "AU2001");
            assert_eq!(
                diagnostic["primary_span"]["start"],
                json!({"line":index+2,"column":11})
            );
        }
    }
}

#[test]
fn bounded_human_and_json_reports() {
    let path = std::env::current_dir()
        .unwrap()
        .join("tests")
        .join("diagnostics")
        .join("ten.au");
    let output = aura()
        .args(["check", "--max-errors", "1"])
        .arg(&path)
        .output()
        .unwrap();
    let human = String::from_utf8(output.stderr)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(human,format!("error[AU2001]: unknown name `missing01`\n --> {}:2:11\n  |\n2 |     print(missing01)\n  |           ^\n",path.display()));
    let output = aura()
        .args(["check", "--format", "json", "--max-errors", "1"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stderr).unwrap(),
        json!({
            "schema_version":1,"diagnostics":[{
                "severity":"error","code":"AU2001","message":"unknown name `missing01`",
                "primary_span":{"path":path,"start":{"line":2,"column":11},"end":{"line":2,"column":12}},
                "secondary_spans":[],"help":[],"notes":[],"edits":[],"call_frames":[],"task_ancestry":[]
            }]
        })
    );
    assert_eq!(
        aura()
            .args(["check", "--max-errors", "0"])
            .arg(path)
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn deny_then_apply_warning_edit_and_recheck() {
    let path = std::env::temp_dir().join(format!("aura-warning-{}.au", std::process::id()));
    std::fs::write(
        &path,
        "def main() -> int32:\r\n    unused = 1\r\n    return 0\r\n",
    )
    .unwrap();
    let output = aura()
        .args(["check", "--format", "json"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["diagnostics"][0]["severity"], "warning");
    assert_eq!(report["diagnostics"][0]["code"], "AU5001");
    let output = aura()
        .args(["check", "--deny-warnings"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("error[AU5001]"));
    assert!(aura()
        .args(["check", "--deny-warnings", "--fix"])
        .arg(&path)
        .output()
        .unwrap()
        .status
        .success());
    let fixed = std::fs::read_to_string(&path).unwrap();
    assert!(fixed.contains("\r\n    _"));
    assert!(aura()
        .args(["check", "--deny-warnings"])
        .arg(&path)
        .output()
        .unwrap()
        .status
        .success());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn json_keeps_source_warnings_and_traps_in_one_document() {
    let path = std::env::temp_dir().join(format!("aura-trap-{}.au", std::process::id()));
    std::fs::write(
        &path,
        "def main() -> int32:\n    unused = 1\n    xs = [1]\n    print(xs[3])\n    return 0\n",
    )
    .unwrap();
    let output = aura()
        .args(["run", "--backend", "mir", "--format", "json"])
        .arg(&path)
        .output()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    let report: Value = serde_json::from_slice(&output.stderr).unwrap();
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 2, "{report}");
    assert!(diagnostics.iter().any(|d| d["code"] == "AU5001"));
    assert!(diagnostics.iter().any(|d| d["severity"] == "error"));
}

#[test]
fn rejects_fix_on_standard_input() {
    let output = aura()
        .args(["check", "--fix", "--stdin", "virtual.au"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn fixes_each_checked_file_in_the_package() {
    let dir = std::env::temp_dir().join(format!("aura-fix-package-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        dir.join("Aura.toml"),
        "[package]\nname = \"repairs\"\nversion = \"0.1.0\"\nedition = \"2026\"\n",
    )
    .unwrap();
    let entry = src.join("main.au");
    let other = src.join("other.au");
    std::fs::write(&entry, "def main():\n    pritn(1)\n    pritn(2)\n").unwrap();
    std::fs::write(&other, "def other():\n    pritn(3)\n").unwrap();
    let result = aura()
        .args(["check", "--fix"])
        .arg(&entry)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for path in [&entry, &other] {
        let source = std::fs::read_to_string(path).unwrap();
        assert!(!source.contains("pritn"));
    }
    assert!(aura()
        .arg("check")
        .arg(entry)
        .output()
        .unwrap()
        .status
        .success());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn kernel_package_checks_each_boards_sources_for_its_target() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/freestanding/kernel/src");
    let dir = std::env::temp_dir().join(format!("aura-kernel-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::copy(root.join("../Aura.toml"), dir.join("Aura.toml")).unwrap();
    for file in ["main.au", "x86_64.au"] {
        std::fs::copy(root.join(file), src.join(file)).unwrap();
    }
    for (target, file) in [
        ("aarch64-unknown-none", "main.au"),
        ("riscv64gc-unknown-none-elf", "main.au"),
        ("x86_64-unknown-none", "x86_64.au"),
    ] {
        let output = aura()
            .args(["check", "--freestanding", "--target", target])
            .arg(src.join(file))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{target}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
