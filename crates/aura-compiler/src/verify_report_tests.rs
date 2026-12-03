//! The second version of the verification report: stable ids, the path a
//! failing run takes, fix categories, and the deterministic Z3 limit
//! (ADR-0222).

use super::*;

fn solver_available() -> bool {
    let found = smt::SolverCommand::find(None).is_ok();
    assert!(
        found || std::env::var_os("CI").is_none(),
        "CI must install an SMT solver for the verifier tests"
    );
    if !found {
        eprintln!("skipping: no SMT solver on PATH");
    }
    found
}

fn verify(source: &str) -> Option<Report> {
    if !solver_available() {
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, &Options::default()).expect("the verifier runs"))
}

/// The open checks of the report as `function kind fix`.
fn fixes(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| {
            format!(
                "{} {} {}",
                obligation.function,
                obligation.kind.name(),
                obligation.fix.category()
            )
        })
        .collect()
}

const FAILING: &str = r#"
def step(x: int64) -> int64:
    ensures result >= 0
    if x > 10:
        return x - 20
    return x

def bump(x: int64) -> int64:
    requires x < 1000
    return x + 1

def total(n: int64) -> int64:
    requires n >= 0
    mut sum: int64 = 0
    mut i: int64 = 0
    while i < n:
        sum = sum + 1
        i = i + 1
    return sum

def use_bump(x: int64) -> int64:
    requires x >= 0 and x < 100
    y = bump(x)
    assert y > 0
    return y

def call_bump(x: int64) -> int64:
    return bump(x)

def main():
    print(step(3))
    print(total(2))
    print(use_bump(1))
    print(call_bump(1))
"#;

#[test]
fn each_open_check_names_a_fix() {
    let Some(report) = verify(FAILING) else {
        return;
    };
    assert_eq!(
        fixes(&report),
        [
            "step ensures strengthen-requires",
            "total overflow add-loop-invariant",
            "use_bump assert strengthen-callee-ensures",
            "call_bump requires establish-callee-requires",
        ]
    );
    let callee = report
        .obligations
        .iter()
        .find(|obligation| {
            obligation.function == "use_bump" && obligation.kind == ObligationKind::Assert
        })
        .map(|obligation| obligation.fix.clone());
    assert_eq!(
        callee,
        Some(Fix::StrengthenCalleeEnsures("bump".to_string()))
    );
    assert!(report
        .obligations
        .iter()
        .filter(|obligation| obligation.status == Status::Proved)
        .all(|obligation| obligation.fix == Fix::None));
}

#[test]
fn a_failing_check_lists_the_branches_its_run_takes() {
    let Some(report) = verify(FAILING) else {
        return;
    };
    let path = |function: &str| match &report
        .obligations
        .iter()
        .find(|obligation| obligation.function == function && obligation.status != Status::Proved)
        .expect("the function has an open check")
        .status
    {
        Status::Failed { path, .. } => path.clone(),
        other => panic!("`{function}` must fail, not {other:?}"),
    };
    // x = -1 skips the `if` on line 4 and returns x.
    assert_eq!(
        path("step"),
        [PathStep {
            line: 4,
            taken: false
        }]
    );
    // The loop condition holds on the way to the overflow.
    assert_eq!(
        path("total"),
        [PathStep {
            line: 16,
            taken: true
        }]
    );
    // Compiler-made branches on the header line are not listed.
    assert!(path("use_bump").iter().all(|step| step.line != 21));
}

#[test]
fn ids_are_stable_when_lines_move_and_distinct_otherwise() {
    let Some(first) = verify(FAILING) else {
        return;
    };
    let moved = format!("# a comment\n\n{FAILING}");
    let Some(second) = verify(&moved) else {
        return;
    };
    let ids = |report: &Report| {
        report
            .obligations
            .iter()
            .map(|obligation| obligation.id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&first), ids(&second));
    let mut unique = ids(&first);
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), first.obligations.len());
    assert!(ids(&first)
        .iter()
        .all(|id| id.len() == 14 && id.starts_with("AV")));
}

#[test]
fn two_checks_with_the_same_message_get_different_ids() {
    let a = obligation_id("f", ObligationKind::Overflow, "integer result in range", 0);
    let b = obligation_id("f", ObligationKind::Overflow, "integer result in range", 1);
    let c = obligation_id("g", ObligationKind::Overflow, "integer result in range", 0);
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_eq!(
        a,
        obligation_id("f", ObligationKind::Overflow, "integer result in range", 0)
    );
}

#[test]
fn every_fix_has_a_category_and_a_hint() {
    let all = [
        Fix::None,
        Fix::StrengthenRequires,
        Fix::AddLoopInvariant,
        Fix::StrengthenCalleeEnsures("g".to_string()),
        Fix::EstablishCalleeRequires,
        Fix::FixContract,
        Fix::NotModeled,
        Fix::SplitOrNarrow,
        Fix::WriteBody,
    ];
    let mut categories: Vec<&str> = all.iter().map(Fix::category).collect();
    categories.sort();
    categories.dedup();
    assert_eq!(categories.len(), all.len());
    assert!(all.iter().all(|fix| !fix.hint().is_empty()));
    assert!(Fix::StrengthenCalleeEnsures("g".to_string())
        .hint()
        .contains("`g`"));
}

#[test]
fn a_todo_a_contradiction_and_a_gap_get_their_fixes() {
    let Some(report) = verify(
        r#"
def later(x: int64) -> int64:
    todo

def never(x: int64) -> int64:
    requires x > 0
    requires x < 0
    return x

def main():
    print(1)
"#,
    ) else {
        return;
    };
    let mut found = fixes(&report);
    found.sort();
    assert_eq!(
        found,
        [
            "later todo write-body",
            "never satisfiable contract fix-contract",
        ]
    );
}

#[test]
fn z3_limits_are_counted_in_resource_units() {
    let options = smt::limit_options(smt::SolverKind::Z3, 250);
    assert!(options.contains(&format!(
        "(set-option :rlimit {})",
        250 * smt::RLIMIT_PER_MS
    )));
    assert!(options.contains(&format!(
        "(set-option :timeout {})",
        250 * smt::WALL_CLOCK_FACTOR
    )));
    assert_eq!(smt::limit_options(smt::SolverKind::Cvc5, 250), "");
    assert_eq!(
        smt::wall_clock_ms(smt::SolverKind::Z3, 1000),
        1000 * smt::WALL_CLOCK_FACTOR
    );
}

/// The lines of the checks a run of `block` may stop at: arithmetic that
/// traps and a failed `assert` or contract clause.
fn trap_lines(block: &crate::mir::BasicBlock) -> Vec<usize> {
    use crate::mir::{Instruction, Rvalue, Terminator};
    let mut lines = Vec::new();
    for instruction in &block.instructions {
        let value = match instruction {
            Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. } => value,
            _ => continue,
        };
        if let Rvalue::Binary { trap, span, .. } | Rvalue::Unary { trap, span, .. } = value {
            if trap.provable() {
                lines.push(span.line);
            }
        }
    }
    // A `requires` the function checks on entry is assumed there: each
    // call site has the obligation to establish it.
    if let Terminator::AssertFail { span, kind, .. } = &block.terminator {
        if *kind != crate::mir::AssertKind::Requires {
            lines.push(span.line);
        }
    }
    lines
}

/// Each trap in a block the verifier walks that no obligation covers, as
/// `function:line`. A trap with no obligation would be a gap the report
/// does not show (ADR-0222).
fn uncovered_traps(source: &str) -> Vec<String> {
    let Ok(program) = crate::check_source(source) else {
        return Vec::new();
    };
    let module = crate::mir::lower_for_verification(&program);
    let cx = VerifyContext::new(&program, &module);
    let raw_effects = raw_memory::affected_functions(&module);
    let mut gaps = Vec::new();
    for function in &module.functions {
        if !verified_function(&program, &cx, function)
            || raw_effects.contains(function.name.as_str())
        {
            continue;
        }
        let mut exec = exec::Exec::new(&cx, function);
        let entry = exec.entry_state();
        exec.assume_entry_requires(&entry);
        exec.assume_entry_invariant(&entry);
        exec.assume_entry_parameters(&entry);
        exec.run(entry);
        if exec.unsupported.is_some() {
            // The whole body is reported as one check that is not modeled.
            continue;
        }
        let covered: BTreeSet<usize> = exec
            .obligations
            .iter()
            .map(|obligation| obligation.span.line)
            .collect();
        for &index in &exec.visited {
            for line in trap_lines(&function.blocks[index]) {
                if !covered.contains(&line) {
                    gaps.push(format!("{}:{line}", function.name));
                }
            }
        }
    }
    gaps.sort();
    gaps.dedup();
    gaps
}

#[test]
fn every_trap_the_verifier_reaches_has_an_obligation() {
    let mut gaps = uncovered_traps(FAILING);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files = Vec::new();
    for dir in ["check-pass", "run-pass"] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        files.extend(
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "au")),
        );
    }
    files.sort();
    assert!(files.len() > 100, "the fixture corpus is missing");
    for path in files {
        let source = std::fs::read_to_string(&path).expect("the fixture reads");
        // A program that imports a sibling module needs its package.
        if source
            .lines()
            .any(|line| line.starts_with("import ") || line.starts_with("from "))
        {
            continue;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        gaps.extend(
            uncovered_traps(&source)
                .into_iter()
                .map(|gap| format!("{name} {gap}")),
        );
    }
    assert!(
        gaps.is_empty(),
        "traps with no obligation:\n{}",
        gaps.join("\n")
    );
}
