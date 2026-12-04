use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked_output(output: Output) -> String {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n")
}

#[test]
fn public_data_format_examples_run_on_both_backends() {
    let aura = env!("CARGO_BIN_EXE_aura");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("formats");
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let directory = std::env::temp_dir().join(format!(
        "aura-format-imports-{}-{}",
        std::process::id(),
        timestamp.as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    let sandbox = Sandbox(directory);

    for (example, expected) in [
        ("yaml_documents", "build: 3\n2\ntrue\nfalse\nfalse\n"),
        ("typed_toml", "4\n2026-12-03\n2\ntrue\ntrue\ntrue\n"),
        (
            "xml_reader",
            "order\n0\n1\nn:item\n1\n0\nA \n&\n B\nitem\ntrue\nfalse\n",
        ),
    ] {
        let source = examples.join(format!("{example}.au"));
        let executable = sandbox
            .0
            .join(format!("{example}{}", std::env::consts::EXE_SUFFIX));
        let mut interpreter = Command::new(aura);
        interpreter.arg("run").arg(&source);
        let mut native = Command::new(&executable);
        if example == "xml_reader" {
            let xml = examples.join("order.xml");
            interpreter.arg("--").arg(&xml);
            native.arg(xml);
        }
        assert_eq!(checked_output(interpreter.output().unwrap()), expected);
        checked_output(
            Command::new(aura)
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap(),
        );
        assert_eq!(checked_output(native.output().unwrap()), expected);
    }
}
