use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("io")
        .join("http_streamed_upload.au")
}

fn successful(output: Output) -> String {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8(output.stdout).expect("UTF-8 stdout")
}

#[test]
fn streamed_upload_example_runs_on_both_backends() {
    let aura = env!("CARGO_BIN_EXE_aura");
    let expected = "Aura\n1\nvisit=first\n";

    let binary = std::env::temp_dir().join(format!(
        "aura-http-upload-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let built = Command::new(aura)
        .arg("build")
        .arg(example())
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    successful(built);
    let body = binary.with_extension("body");
    std::fs::write(&body, b"Aura").expect("write example upload file");
    for use_file in [false, true] {
        let mut interpreted = Command::new(aura);
        interpreted.arg("run").arg(example());
        let mut native = Command::new(&binary);
        if use_file {
            interpreted.arg("--").arg(&body);
            native.arg(&body);
        }
        for mut command in [interpreted, native] {
            let output = successful(command.output().expect("run upload example"));
            assert_eq!(output.replace("\r\n", "\n"), expected);
        }
    }
    std::fs::remove_file(binary).expect("remove the built example");
    std::fs::remove_file(body).expect("remove the upload file");
}
