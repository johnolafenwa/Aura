//! The runtime must never depend on compiler-only crates, so nothing from the
//! parser, checker, or code generator can reach a user executable.

use std::process::Command;

const FORBIDDEN: &[&str] = &["aura-compiler", "inkwell", "llvm-sys"];

#[test]
fn runtime_normal_dependencies_exclude_compiler_crates() {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("CARGO_TERM_COLOR", "never")
        .args([
            "tree",
            "--offline",
            "-p",
            "aura-runtime",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output()
        .expect("failed to run `cargo tree`");
    assert!(
        output.status.success(),
        "`cargo tree` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).expect("cargo tree output is UTF-8");
    assert!(
        tree.lines().any(|line| line.starts_with("aura-core ")),
        "{tree}"
    );
    let forbidden = tree
        .lines()
        .filter(|line| FORBIDDEN.iter().any(|name| line.starts_with(name)))
        .collect::<Vec<_>>();
    assert!(
        forbidden.is_empty(),
        "aura-runtime must not depend on compiler crates: {forbidden:?}"
    );
}

#[test]
fn wasm_runtime_uses_only_the_target_standard_library() {
    // Cross-target cargo tree needs target-specific packages in the host cache.
    // Read the manifest without resolving dependencies on offline runners.
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["metadata", "--offline", "--no-deps", "--format-version=1"])
        .output()
        .expect("failed to run cargo metadata");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let runtime = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "aura-runtime")
        .unwrap();
    for dep in runtime["dependencies"].as_array().unwrap() {
        if dep["kind"].is_null() {
            assert!(
                matches!(
                    dep["target"].as_str(),
                    Some("cfg(windows)" | r#"cfg(not(target_arch = "wasm32"))"#)
                ),
                "unexpected runtime dependency on WebAssembly: {dep}"
            );
        }
    }
}
