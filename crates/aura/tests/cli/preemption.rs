use super::{aura_bin, command_output_with_timeout, generated_binary, repo_root, TempDir};
use std::path::Path;
use std::process::Command;

#[test]
fn spinning_tasks_let_every_peer_advance_on_both_backends() {
    let example = repo_root()
        .join("examples")
        .join("concurrency")
        .join("preemption.au");
    // Every round requires all four tasks. A spinner that starves even
    // one sibling prevents the next round on an oversubscribed worker.
    check_preemption("aura-spinners", &example, "16");
}

#[test]
fn preempted_lock_holder_keeps_ownership_until_unlock() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("preemption_lock.au");
    check_preemption("aura-preempted-holder", &fixture, "42");
}

fn check_preemption(prefix: &str, source: &Path, expected: &str) {
    let temp = TempDir::new(prefix);
    let binary = temp.path().join("preemption");
    let build = Command::new(aura_bin())
        .args(["build", "--backend", "direct", "-o"])
        .arg(&binary)
        .arg(source)
        .output()
        .expect("build preemption example");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );

    for workers in ["1", "2"] {
        let mut mir = Command::new(aura_bin());
        mir.args(["run", "--backend", "mir"]).arg(source);
        for (backend, mut command) in [("mir", mir), ("direct", generated_binary(&binary))] {
            command.env("AURA_WORKERS", workers);
            let output = command_output_with_timeout(
                command,
                std::time::Duration::from_secs(60),
                "preemption",
            );
            assert!(
                output.status.success(),
                "{backend} with {workers} workers: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .collect::<Vec<_>>(),
                [expected],
                "{backend} with {workers} workers"
            );
        }
    }
}
