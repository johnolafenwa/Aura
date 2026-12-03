//! The built-in proof engine inside `aura verify`: it proves checks
//! before the solver is asked, never changes an answer, and a check it
//! proves that the solver refutes is reported.

use super::*;

/// `x * 2` cannot overflow when `x` is small: the engine proves it.
const SMALL_DOUBLE: &str = "def double(x: int64) -> int64:\n    requires 0 <= x and x < 10\n    return x * 2\n\ndef main():\n    print(1)\n";

/// `x * 2` overflows for a large `x`: only the solver can say so.
const ANY_DOUBLE: &str =
    "def double(x: int64) -> int64:\n    return x * 2\n\ndef main():\n    print(double(2))\n";

/// A loop over a list, with index and overflow checks, a contract and a
/// branch.
const SUM_LOOP: &str = "def total(xs: list[int64]) -> int64:\n    requires len(xs) <= 100\n    requires all([0 <= x and x <= 1000 for x in xs])\n    ensures result >= 0\n    mut sum: int64 = 0\n    mut i = 0\n    while i < len(xs):\n        invariant 0 <= i and i <= len(xs)\n        invariant 0 <= sum and sum <= i * 1000\n        decreases len(xs) - i\n        sum = sum + xs[i]\n        i = i + 1\n    return sum\n\ndef pick(xs: list[int64], k: int64) -> int64:\n    if k >= 0 and k < len(xs):\n        return xs[k]\n    return 0\n\ndef main():\n    print(total([1, 2, 3]))\n    print(pick([4, 5], 1))\n";

fn run(source: &str, options: &Options) -> Report {
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    verify_module(&program, &module, options).expect("the verifier runs")
}

fn statuses(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "proved",
                Status::Failed { .. } => "failed",
                Status::Unknown => "unknown",
                Status::Unsupported(_) => "unsupported",
            };
            format!(
                "{} {} {status}",
                obligation.span.line,
                obligation.kind.name()
            )
        })
        .collect()
}

#[test]
fn engine_modes_are_named() {
    assert_eq!(EngineMode::parse("on"), Some(EngineMode::On));
    assert_eq!(EngineMode::parse("off"), Some(EngineMode::Off));
    assert_eq!(EngineMode::parse("check"), Some(EngineMode::Check));
    assert_eq!(EngineMode::parse("maybe"), None);
}

#[test]
fn the_engine_proves_checks_and_changes_no_answer() {
    if smt::SolverCommand::find(None).is_err() {
        return;
    }
    for source in [SMALL_DOUBLE, ANY_DOUBLE, SUM_LOOP] {
        let off = run(
            source,
            &Options {
                engine: EngineMode::Off,
                ..Options::default()
            },
        );
        let on = run(
            source,
            &Options {
                engine: EngineMode::On,
                ..Options::default()
            },
        );
        let check = run(
            source,
            &Options {
                engine: EngineMode::Check,
                ..Options::default()
            },
        );
        assert_eq!(statuses(&off), statuses(&on), "{source}");
        assert_eq!(statuses(&off), statuses(&check), "{source}");
        assert_eq!(off.engine_proved, 0);
        assert!(check.disputes.is_empty(), "{:#?}", check.disputes);
        assert_eq!(on.engine_proved, check.engine_proved);
    }
    let on = run(
        SMALL_DOUBLE,
        &Options {
            engine: EngineMode::On,
            ..Options::default()
        },
    );
    assert!(on.is_proved());
    assert_eq!(on.engine_proved, 1);
    let on = run(
        SUM_LOOP,
        &Options {
            engine: EngineMode::On,
            ..Options::default()
        },
    );
    assert!(on.engine_proved >= 5, "{}", on.engine_proved);
}

#[cfg(unix)]
#[test]
fn a_proved_check_the_solver_refutes_is_a_dispute() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("aura-verify-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    // A stand-in Z3 that finds every check broken.
    let path = dir.join("z3");
    let body = r#"#!/bin/sh
[ "$1" = --version ] && exit 0
while IFS= read -r line; do
  case "$line" in
    *check-sat*) echo sat ;;
    *get-value*) echo '(error "no model")' ;;
    *echo*) echo "$line" | sed 's/.*echo "\(.*\)".*/\1/' ;;
  esac
done
"#;
    let mut writer = Command::new("sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("sh");
    writer
        .stdin
        .take()
        .expect("stdin")
        .write_all(body.as_bytes())
        .expect("write");
    assert!(writer.wait().expect("sh").success());
    let solver = path.to_string_lossy().into_owned();
    // With the engine on, the solver is not asked about the check.
    let on = run(
        SMALL_DOUBLE,
        &Options {
            solver: Some(solver.clone()),
            engine: EngineMode::On,
            ..Options::default()
        },
    );
    assert!(on.is_proved(), "{:#?}", on.obligations);
    // Checking the engine, the solver's answer wins and is reported.
    let check = run(
        SMALL_DOUBLE,
        &Options {
            solver: Some(solver.clone()),
            engine: EngineMode::Check,
            ..Options::default()
        },
    );
    assert_eq!(statuses(&check), ["3 overflow unknown"]);
    assert_eq!(check.disputes.len(), 1);
    assert!(check.disputes[0].engine);
    assert_eq!(check.disputed_by(0), Some(solver.as_str()));
    let diagnostics = check.diagnostics();
    assert_eq!(diagnostics[0].code, "AU5123");
    let note = format!("{:?}", diagnostics[0]);
    assert!(
        note.contains("the built-in proof engine proved it"),
        "{note}"
    );
    assert!(!check.passes(Deny::default()));
    let _ = std::fs::remove_dir_all(&dir);
}
