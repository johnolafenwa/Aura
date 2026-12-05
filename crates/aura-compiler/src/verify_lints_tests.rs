//! Spec-quality lints (ADR-0231), `example` clauses (ADR-0232), and the
//! contract-only run of `aura spec` (ADR-0233).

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

fn verify_with(source: &str, options: &Options) -> Option<Report> {
    if !solver_available() {
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, options).expect("the verifier runs"))
}

fn verify(source: &str) -> Option<Report> {
    verify_with(source, &Options::default())
}

/// Each lint as `code function line`.
fn lints(report: &Report) -> Vec<String> {
    report
        .lints
        .iter()
        .map(|lint| format!("{} {} {}", lint.kind.code(), lint.function, lint.span.line))
        .collect()
}

/// Each example check as `function line status`.
fn examples(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.kind == ObligationKind::Example)
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "agrees",
                Status::Failed { .. } => "contradicts",
                Status::Unknown => "unknown",
                Status::Unsupported(_) => "unsupported",
            };
            format!("{} {} {status}", obligation.function, obligation.span.line)
        })
        .collect()
}

fn check_error(source: &str) -> crate::diag::Diagnostic {
    match crate::check_source(source) {
        Ok(_) => panic!("the program must not check:\n{source}"),
        Err(error) => error,
    }
}

const LINTED: &str = r#"
public def no_contract(x: int64) -> int64:
    return x

public def inputs_only(x: int64) -> int64:
    requires x > 0
    ensures x > 0
    return x

public def says_nothing(x: int64) -> int64:
    requires x > 0
    ensures result >= 0 or result < 0
    return x

public def clamp(x: int64) -> int64:
    requires x < 100
    ensures result <= 100
    if x > 100:
        return 100
    return x

public def double(x: int64) -> int64:
    requires 0 <= x and x < 1000
    ensures result == 2 * x
    return x + x

def private_helper(x: int64) -> int64:
    return x

def main() -> None:
    print(double(2))
"#;

#[test]
fn each_lint_flags_the_contract_that_says_too_little() {
    let Some(report) = verify(LINTED) else {
        return;
    };
    assert_eq!(
        lints(&report),
        [
            "AU5170 no_contract 2",
            "AU5171 inputs_only 7",
            "AU5172 inputs_only 7",
            // A tautology needs no `requires`, so this one is unused too.
            "AU5173 says_nothing 11",
            "AU5172 says_nothing 12",
            "AU5173 clamp 16",
        ]
    );
    // Lints warn by default: they do not fail the run.
    assert!(report.passes(Deny::default()));
    let warnings: Vec<_> = report
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.starts_with("AU517"))
        .collect();
    assert_eq!(warnings.len(), 6);
    assert!(warnings
        .iter()
        .all(|d| d.severity == crate::diag::DiagnosticSeverity::Warning));
}

#[test]
fn strict_makes_each_lint_an_error_and_off_runs_none() {
    let strict = Options {
        spec_lints: SpecLints::Error,
        ..Options::default()
    };
    let Some(report) = verify_with(LINTED, &strict) else {
        return;
    };
    assert_eq!(report.lint_errors(), 6);
    assert!(!report.passes(Deny::default()));
    assert!(report
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.code.starts_with("AU517"))
        .all(|d| d.severity == crate::diag::DiagnosticSeverity::Error));
    let off = Options {
        spec_lints: SpecLints::Off,
        ..Options::default()
    };
    let report = verify_with(LINTED, &off).expect("the solver was found above");
    assert!(report.lints.is_empty());
    let declaration_only = Options {
        solver_lints: false,
        ..Options::default()
    };
    let report = verify_with(LINTED, &declaration_only).expect("the solver was found above");
    assert_eq!(
        lints(&report),
        ["AU5170 no_contract 2", "AU5171 inputs_only 7"]
    );
}

#[test]
fn allow_turns_a_lint_off_for_one_function() {
    let source = r#"
@allow("missing-contract")
public def no_contract(x: int64) -> int64:
    return x

@allow("ensures-ignores-result", "vacuous-ensures")
public def inputs_only(x: int64) -> int64:
    requires x > 0
    ensures x > 0
    return x

@allow("unused-requires")
public def deposit(balance: int64, amount: int64) -> int64:
    requires amount > 0
    requires 0 <= balance and balance < 1000
    requires amount < 1000
    ensures result == balance + amount
    return balance + amount
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(lints(&report), Vec::<String>::new());
}

#[test]
fn allow_names_only_known_lints() {
    for (source, message) in [
        (
            "@allow(\"no-such-lint\")\ndef f() -> None:\n    pass\n",
            "does not know the lint `no-such-lint`",
        ),
        ("@allow\ndef f() -> None:\n    pass\n", "names the lints"),
        (
            "@allow()\ndef f() -> None:\n    pass\n",
            "at least one lint",
        ),
        ("@allow(1)\ndef f() -> None:\n    pass\n", "string literal"),
    ] {
        let error = check_error(source);
        assert_eq!(error.code, "AU2156", "{source}");
        assert!(error.message.contains(message), "{}", error.message);
    }
}

#[test]
fn lints_spare_entry_points_tests_refinements_and_inherited_contracts() {
    let source = r#"
type Positive = int64 where self > 0

trait Shape:
    def area(self) -> int64:
        ensures result >= 0

class Square:
    side: int64

impl Shape for Square:
    def area(self) -> int64:
        return 0

public def main() -> None:
    pass

public def test_something() -> None:
    pass

public def one(x: Positive) -> int64:
    ensures result == x
    return x

public spec def twice(x: int64) -> int64:
    return 2 * x
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(lints(&report), Vec::<String>::new());
}

#[test]
fn ensures_on_a_mut_parameter_or_mut_self_reads_an_output() {
    let source = r#"
public def push_one(items: mut list[int64]) -> None:
    ensures len(items) >= 1
    items.append(1)

class Counter:
    count: int64

    public def bump(mut self) -> None:
        requires self.count < 100
        ensures self.count == old(self.count) + 1
        self.count += 1
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert!(
        !lints(&report).iter().any(|lint| lint.starts_with("AU5171")),
        "{:?}",
        lints(&report)
    );
}

#[test]
fn a_contract_that_can_never_hold_raises_no_vacuity_lint() {
    let source = r#"
public def impossible(x: int64) -> int64:
    requires x > 0 and x < 0
    ensures result == x
    return x
"#;
    let Some(report) = verify(source) else {
        return;
    };
    assert!(
        !lints(&report).iter().any(|lint| lint.starts_with("AU5172")),
        "{:?}",
        lints(&report)
    );
}

const EXAMPLES: &str = r#"
public def clamp(x: int64, low: int64, high: int64) -> int64:
    requires low <= high
    ensures low <= result and result <= high
    ensures (low <= x and x <= high) == (result == x)
    example clamp(5, 0, 10) == 5
    example clamp(-3, 0, 10) == 0
    example clamp(12, 0, 10) == 11
    if x < low:
        return low
    if x > high:
        return high
    return x

public def no_ensures(x: int64) -> int64:
    requires x < 100
    example no_ensures(1) == 7
    return x + 1
"#;

#[test]
fn an_example_is_checked_against_the_contract() {
    let Some(report) = verify(EXAMPLES) else {
        return;
    };
    assert_eq!(
        examples(&report),
        [
            "clamp (example) 6 agrees",
            "clamp (example) 7 agrees",
            "clamp (example) 8 contradicts",
            // With no `ensures` the contract allows any result.
            "no_ensures (example) 17 agrees",
        ]
    );
    let contradiction = report
        .diagnostics()
        .into_iter()
        .find(|diagnostic| diagnostic.code == "AU5174")
        .expect("the contradicted example is reported");
    assert!(contradiction.message.contains("clamp(12, 0, 10) == 11"));
    let failed = report
        .obligations
        .iter()
        .find(|obligation| matches!(obligation.status, Status::Failed { .. }))
        .expect("one check failed");
    assert_eq!(failed.fix, Fix::FixExample);
    assert_eq!(failed.fix.category(), "fix-example");
    assert!(failed.fix.hint().contains("example"));
    // Examples are not functions of their own.
    assert_eq!(report.functions, 2);
    let counted: usize = FunctionStatus::ALL
        .into_iter()
        .map(|status| report.count_status(status))
        .sum();
    assert_eq!(counted, 2);
    assert!(report
        .function_reports
        .iter()
        .any(|function| function.is_example() && function.name == "clamp (example)"));
    assert!(!report.passes(Deny::default()));
}

#[test]
fn an_example_must_meet_the_requires_it_calls() {
    let source = r#"
public def halve(x: int64) -> int64:
    requires x >= 0
    ensures result * 2 <= x
    example halve(-4) == -2
    return x // 2
"#;
    let Some(report) = verify(source) else {
        return;
    };
    let requires = report
        .obligations
        .iter()
        .find(|obligation| {
            obligation.kind == ObligationKind::Requires && obligation.function == "halve (example)"
        })
        .expect("the example's call proves the `requires`");
    assert!(matches!(requires.status, Status::Failed { .. }));
}

#[test]
fn an_example_that_is_not_a_modeled_bool_is_not_modeled() {
    let source = r#"
def name() -> str:
    ensures len(result) > 0
    example name().starts_with("a")
    return "aura"
"#;
    let Some(report) = verify(source) else {
        return;
    };
    // Whatever the model reads of it, an example is never counted as
    // contradicted without a proof, nor as agreeing by default.
    for line in examples(&report) {
        assert!(!line.ends_with("contradicts"), "{line}");
    }
}

#[test]
fn an_example_clause_stands_only_on_a_function_with_a_body() {
    for (source, message) in [
        (
            "def f() -> None:\n    for i in range(3):\n        example f()\n        pass\n",
            "top of a function body",
        ),
        (
            "def outer() -> int64:\n    def inner(x: int64) -> int64:\n        example inner(1) == 1\n        return x\n    return inner(1)\n",
            "",
        ),
        (
            "trait T:\n    def f(self) -> int64:\n        example 1 == 1\n",
            "trait method",
        ),
        (
            "class C:\n    x: int64\n    invariant x >= 0\n    example C(1).x == 1\n",
            "",
        ),
    ] {
        let error = check_error(source);
        if !message.is_empty() {
            assert_eq!(error.code, "AU2157", "{source}");
            assert!(error.message.contains(message), "{}", error.message);
        }
    }
}

#[test]
fn spec_only_checks_contracts_and_examples_without_bodies() {
    let source = r#"
public def clamp(x: int64, low: int64, high: int64) -> int64:
    requires low <= high
    ensures low <= result and result <= high
    example clamp(5, 0, 10) == 5
    example clamp(12, 0, 10) == 11
    todo

public def impossible(x: int64) -> int64:
    requires x > 0 and x < 0
    ensures result == x
    todo

public def overflowing(x: int64) -> int64:
    ensures result == x
    return x + 1
"#;
    let options = Options {
        spec_only: true,
        ..Options::default()
    };
    let Some(report) = verify_with(source, &options) else {
        return;
    };
    let kinds: Vec<_> = report
        .obligations
        .iter()
        .map(|obligation| (obligation.kind, obligation.status.clone()))
        .collect();
    // No body runs: no `todo`, overflow or `ensures` check of a body.
    assert!(kinds.iter().all(|(kind, _)| matches!(
        kind,
        ObligationKind::Requires | ObligationKind::Example | ObligationKind::Satisfiable
    )));
    assert_eq!(report.todos(), 0);
    assert_eq!(
        examples(&report),
        ["clamp (example) 5 agrees", "clamp (example) 6 contradicts"]
    );
    assert!(kinds
        .iter()
        .any(|(kind, status)| *kind == ObligationKind::Satisfiable
            && matches!(status, Status::Failed { .. })));
    // The unused-requires lint needs a body, so a spec run leaves it out.
    assert!(!lints(&report).iter().any(|lint| lint.starts_with("AU5173")));
}

#[test]
fn lint_names_and_codes_line_up() {
    for (index, kind) in LintKind::ALL.into_iter().enumerate() {
        assert_eq!(kind.name(), crate::ast::SPEC_LINT_NAMES[index]);
        assert_eq!(kind.code(), format!("AU517{index}"));
        crate::diag::Diagnostic::coded(kind.code(), "registered");
    }
    assert_eq!(
        crate::ast::example_owner("__aura_example_3_area"),
        Some(("area", 3))
    );
    assert_eq!(crate::ast::example_owner("area"), None);
    assert_eq!(crate::ast::example_owner("__aura_example_x_area"), None);
}

#[test]
fn the_proof_cache_answers_a_lint_run_again() {
    let dir = std::env::temp_dir().join(format!("aura-lint-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let options = Options {
        cache_dir: Some(dir.clone()),
        ..Options::default()
    };
    let Some(first) = verify_with(LINTED, &options) else {
        return;
    };
    let second = verify_with(LINTED, &options).expect("the solver was found above");
    assert_eq!(lints(&first), lints(&second));
    let _ = std::fs::remove_dir_all(&dir);
}
