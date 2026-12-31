use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("io")
        .join(name)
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
    let source = example("http_streamed_upload.au");
    let expected = "Aura\n1\nvisit=first\n";

    let binary = std::env::temp_dir().join(format!(
        "aura-http-upload-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let built = Command::new(aura)
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    successful(built);
    let body = binary.with_extension("body");
    std::fs::write(&body, b"Aura").expect("write example upload file");
    for use_file in [false, true] {
        let mut interpreted = Command::new(aura);
        interpreted.arg("run").arg(&source);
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

#[test]
fn http2_events_arrive_before_the_server_finishes() {
    let aura = env!("CARGO_BIN_EXE_aura");
    let source = example("http2_events.au");
    let expected = "first\nsecond\n";
    let run = Command::new(aura)
        .arg("run")
        .arg(&source)
        .output()
        .expect("run HTTP/2 example");
    assert_eq!(successful(run).replace("\r\n", "\n"), expected);

    let binary = std::env::temp_dir().join(format!(
        "aura-http2-events-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let built = Command::new(aura)
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("build HTTP/2 example");
    successful(built);
    let native = Command::new(&binary)
        .output()
        .expect("run native HTTP/2 example");
    std::fs::remove_file(binary).expect("remove HTTP/2 example binary");
    assert_eq!(successful(native).replace("\r\n", "\n"), expected);
}

#[test]
fn a_server_answers_each_request_on_its_own_task() {
    let aura = env!("CARGO_BIN_EXE_aura");
    let source = example("http_tasks.au");
    let expected = "answer to /quick\nanswer to /slow\n";
    let run = Command::new(aura)
        .arg("run")
        .arg(&source)
        .output()
        .expect("run the concurrent server example");
    assert_eq!(successful(run).replace("\r\n", "\n"), expected);

    let binary = std::env::temp_dir().join(format!(
        "aura-http-tasks-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let built = Command::new(aura)
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("build the concurrent server example");
    successful(built);
    let native = Command::new(&binary)
        .output()
        .expect("run the native concurrent server example");
    std::fs::remove_file(binary).expect("remove the example binary");
    assert_eq!(successful(native).replace("\r\n", "\n"), expected);
}
