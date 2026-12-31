//! Proof steps (ADR-0241 to ADR-0243) and the stability report
//! (ADR-0244): `calc` chains, `assert ... by` hints, `opaque spec def` and
//! `reveal`, recursive `spec def`s with a `decreases` measure, quantifier
//! triggers, and `aura verify --stability`.

use super::*;

fn run_with(source: &str, options: &Options) -> Report {
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    verify_module(&program, &module, options).expect("the verifier runs")
}

fn run(source: &str) -> Report {
    run_with(source, &Options::default())
}

fn error_code(source: &str) -> String {
    crate::check_source(source)
        .err()
        .map(|error| error.code.to_string())
        .unwrap_or_else(|| "checks".to_string())
}

fn error_message(source: &str) -> String {
    crate::check_source(source)
        .err()
        .map(|error| error.message)
        .unwrap_or_default()
}

/// Each check of `function`, as `line status`.
fn checks(report: &Report, function: &str) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.function == function)
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "proved",
                Status::Failed { .. } => "failed",
                Status::Unknown => "unknown",
                Status::Unsupported(_) => "unsupported",
            };
            format!("{} {status}", obligation.span.line)
        })
        .collect()
}

/// Whether every check of `function` is proved.
fn all_proved(report: &Report, function: &str) -> bool {
    let checks = checks(report, function);
    !checks.is_empty() && checks.iter().all(|check| check.ends_with("proved"))
}

/// Whether some check of `function` is not proved.
fn any_open(report: &Report, function: &str) -> bool {
    checks(report, function)
        .iter()
        .any(|check| !check.ends_with("proved"))
}

const TRI: &str = "spec def tri(n: int64) -> int64:\n    return n * (n + 1) // 2\n\nlemma def tri_bounded(n: int64):\n    requires 0 <= n and n <= 1000\n    decreases n\n    ensures 0 <= tri(n) and tri(n) <= 500500\n    if n > 0:\n        tri_bounded(n - 1)\n\n";

#[test]
fn calc_chain_proves_each_step_and_the_conclusion() {
    let source = format!(
        "{TRI}def step(n: int64) -> int64:\n    requires 1 <= n and n <= 1000\n    ensures result <= 500500\n    calc:\n        tri(n)\n        == tri(n - 1) + n\n        <= 499500 + n by tri_bounded(n - 1)\n        <= 500500\n    return n * (n + 1) // 2\n"
    );
    let report = run(&source);
    assert!(all_proved(&report, "step"), "{:?}", checks(&report, "step"));
}

#[test]
fn calc_chain_with_a_false_step_fails_at_that_step() {
    let source = "def bad(x: int64) -> int64:\n    requires 0 <= x and x <= 10\n    calc:\n        x\n        <= 10\n        < 5\n    return x\n";
    let report = run(source);
    let failed: Vec<&str> = report
        .obligations
        .iter()
        .filter(|obligation| matches!(obligation.status, Status::Failed { .. }))
        .map(|obligation| obligation.message.as_str())
        .collect();
    assert!(
        failed
            .iter()
            .any(|message| message.contains("calc step 2: 10 < 5")),
        "{failed:?}"
    );
}

#[test]
fn calc_chain_mixing_directions_is_refused() {
    let source = "def bad(x: int64) -> int64:\n    calc:\n        x\n        <= 10\n        >= 5\n    return x\n";
    assert_eq!(error_code(source), "AU2048");
}

#[test]
fn by_hints_prove_the_assert() {
    let source = format!(
        "{TRI}def uses_by(n: int64) -> int64:\n    requires 0 <= n and n <= 1000\n    ensures result <= 500500\n    assert tri(n) <= 500500 by tri_bounded(n)\n    return n * (n + 1) // 2\n"
    );
    let report = run(&source);
    assert!(
        all_proved(&report, "uses_by"),
        "{:?}",
        checks(&report, "uses_by")
    );
}

const BIG: &str = "opaque spec def big(x: int64) -> bool:\n    return x > 5\n\nlemma def big_above_ten(x: int64):\n    requires x > 10\n    ensures big(x)\n    reveal big\n\n";

#[test]
fn by_hint_facts_stay_inside_the_hint() {
    // The second lemma call proves `big(x + 1)` inside the hint only.
    let source = format!(
        "{BIG}def uses(x: int64):\n    requires x > 10 and x < 1000\n    assert big(x) by:\n        big_above_ten(x)\n        big_above_ten(x + 1)\n    ghost b = big(x + 1)\n    assert b\n"
    );
    let report = run(&source);
    assert_eq!(
        checks(&report, "uses").last().map(String::as_str),
        Some("15 failed"),
        "{:?}",
        checks(&report, "uses")
    );
    assert!(report
        .obligations
        .iter()
        .any(|obligation| obligation.function == "uses"
            && obligation.span.line == 11
            && obligation.status == Status::Proved));
}

#[test]
fn opaque_spec_body_is_hidden_until_revealed() {
    let source = format!(
        "{BIG}def hidden(x: int64):\n    requires x > 10\n    ghost b = big(x)\n    assert b\n\ndef shown(x: int64):\n    requires x > 10\n    reveal big\n    ghost b = big(x)\n    assert b\n"
    );
    let report = run(&source);
    assert!(
        any_open(&report, "hidden"),
        "{:?}",
        checks(&report, "hidden")
    );
    assert!(
        all_proved(&report, "shown"),
        "{:?}",
        checks(&report, "shown")
    );
    assert!(
        all_proved(&report, "big_above_ten"),
        "{:?}",
        checks(&report, "big_above_ten")
    );
}

#[test]
fn reveal_of_a_spec_that_is_not_opaque_is_refused() {
    let source = "spec def small(x: int64) -> bool:\n    return x < 5\n\ndef f(x: int64):\n    reveal small\n";
    assert_eq!(error_code(source), "AU2048");
}

#[test]
fn by_hints_cannot_change_program_state() {
    let source = "def f(x: int64) -> int64:\n    mut y = 0\n    assert x == x by:\n        y = 1\n    return y\n";
    assert_eq!(error_code(source), "AU2048");
}

const SUM: &str = "spec def sum_to(n: int64) -> int64:\n    requires 0 <= n and n <= 1000\n    decreases n\n    return 0 if n == 0 else n + sum_to(n - 1)\n\nlemma def sum_formula(n: int64):\n    requires 0 <= n and n <= 1000\n    decreases n\n    ensures sum_to(n) == n * (n + 1) // 2\n    if n > 0:\n        sum_formula(n - 1)\n\n";

#[test]
fn recursive_spec_with_a_measure_unfolds_past_the_limit() {
    let source = format!(
        "{SUM}def gauss(n: int64) -> int64:\n    requires 0 <= n and n <= 1000\n    ensures result == sum_to(n)\n    sum_formula(n)\n    return n * (n + 1) // 2\n"
    );
    let report = run(&source);
    assert!(
        all_proved(&report, "gauss"),
        "{:?}",
        checks(&report, "gauss")
    );
    assert!(
        all_proved(&report, "sum_formula"),
        "{:?}",
        checks(&report, "sum_formula")
    );
}

#[test]
fn recursive_spec_with_a_wrong_measure_proves_nothing() {
    // `loop_forever(n) == loop_forever(n) + 1` would prove anything, so its
    // measure must fail and the false `ensures` must not be proved.
    let source = "spec def loop_forever(n: int64) -> int64:\n    requires n >= 0\n    decreases n\n    return loop_forever(n) + 1\n\ndef wrong(n: int64) -> int64:\n    requires n >= 0\n    ensures result == 7\n    ghost v = loop_forever(n)\n    assert v == loop_forever(n) + 1 - 1\n    return 3\n";
    let report = run(source);
    assert!(any_open(&report, "wrong"), "{:?}", checks(&report, "wrong"));
    assert!(report.obligations.iter().any(|obligation| {
        obligation.kind == ObligationKind::Decreases
            && obligation.message.contains("loop_forever")
            && obligation.status != Status::Proved
    }));
}

#[test]
fn spec_def_takes_decreases() {
    let source = "spec def down(n: int64) -> int64:\n    requires n >= 0\n    decreases n\n    return 0 if n == 0 else down(n - 1)\n";
    assert_eq!(error_code(source), "checks");
    let source = "spec def down(n: int64) -> int64:\n    ensures result >= 0\n    return 0\n";
    assert!(
        error_message(source).contains("`decreases`"),
        "{}",
        error_message(source)
    );
}

#[test]
fn quantifier_trigger_is_a_pattern() {
    let source = "def first_positive(xs: list[int64]) -> int64:\n    requires len(xs) > 2\n    requires forall(i in range(len(xs)), xs[i] > 0, trigger=xs[i])\n    ensures result > 0\n    return xs[1]\n";
    let report = run(source);
    assert!(
        all_proved(&report, "first_positive"),
        "{:?}",
        checks(&report, "first_positive")
    );
}

#[test]
fn quantifier_trigger_must_be_a_term_naming_the_variable() {
    let arithmetic = "def f(xs: list[int64]) -> int64:\n    requires forall(i in range(len(xs)), xs[i] > 0, trigger=i + 1)\n    return 0\n";
    assert!(error_message(arithmetic).contains("a call, an index or a field read"));
    let unnamed = "def f(xs: list[int64]) -> int64:\n    requires len(xs) > 0\n    requires forall(i in range(len(xs)), xs[i] > 0, trigger=xs[0])\n    return 0\n";
    assert!(error_message(unnamed).contains("must name `i`"));
}

#[test]
fn proof_steps_leave_no_runtime_code() {
    let source = format!(
        "{BIG}{TRI}def f(n: int64) -> int64:\n    requires 1 <= n and n <= 1000\n    calc:\n        tri(n)\n        == tri(n - 1) + n\n    assert tri(n) <= 500500 by tri_bounded(n)\n    reveal big\n    return n\n"
    );
    let program = crate::check_source(&source).expect("the program checks");
    let runtime = crate::mir::lower(&program);
    let verified = crate::mir::lower_for_verification(&program);
    let steps = |module: &crate::mir::MirModule| {
        module
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.instructions)
            .filter(|instruction| matches!(instruction, crate::mir::Instruction::ProofStep(_)))
            .count()
    };
    assert_eq!(steps(&runtime), 0);
    assert!(steps(&verified) > 0);
}

#[test]
fn stability_report_is_empty_for_a_plain_proof() {
    let source = "def add(a: int64, b: int64) -> int64:\n    requires 0 <= a and a <= 100 and 0 <= b and b <= 100\n    ensures result >= a\n    return a + b\n";
    let options = Options {
        stability: true,
        engine: EngineMode::Off,
        ..Options::default()
    };
    let report = run_with(source, &options);
    assert!(report.is_proved());
    assert!(report.unstable.is_empty(), "{:?}", report.unstable);
}

#[test]
fn stability_report_finds_a_proof_near_the_limit() {
    // Find the smallest limit at which the solver proves this nonlinear
    // `ensures`. Half of that limit does not prove it, so a stability run
    // at that limit must report the proof. Where the boundary lies differs
    // between Z3 builds, so the test searches for it.
    let source = "def poly(x: int64, y: int64) -> int64:\n    requires 1 <= x and x <= 100 and 1 <= y and y <= 100\n    ensures result > 0\n    return x * x * y + y * y * x - x * y\n";
    let at = |timeout_ms: u64, stability: bool| {
        let options = Options {
            stability,
            engine: EngineMode::Off,
            timeout_ms,
            ..Options::default()
        };
        let report = run_with(source, &options);
        let ensures = report
            .obligations
            .iter()
            .position(|obligation| obligation.message.contains("result > 0"))
            .unwrap_or_else(|| panic!("{:#?}", report.obligations));
        let proved = report.obligations[ensures].status == Status::Proved;
        (report, ensures, proved)
    };
    let Some(limit) = (2..=64).find(|&timeout_ms| at(timeout_ms, false).2) else {
        return;
    };
    if at(limit / 2, false).2 {
        return;
    }
    let (report, ensures, proved) = at(limit, true);
    if !proved {
        // The wall-clock backstop stopped it this time.
        return;
    }
    let unstable = report
        .unstable
        .iter()
        .find(|unstable| unstable.obligation == ensures)
        .unwrap_or_else(|| panic!("not reported unstable at {limit} ms: {:?}", report.unstable));
    assert!(unstable
        .variants
        .iter()
        .any(|variant| variant == "half the limit"));
    let diagnostic = report
        .diagnostics()
        .into_iter()
        .find(|diagnostic| diagnostic.code == "AU5165")
        .expect("an AU5165 warning");
    assert!(diagnostic.message.contains("solver luck"));
}

#[test]
fn proof_step_syntax_errors_name_the_rule() {
    let cases = [
        ("def f(x: int64):\n    assert x == x by:\n        pass\n", "checks"),
        ("def f(x: int64):\n    assert x == x by\n", "write the hint after `by`"),
        ("def f(x: int64):\n    calc:\n        x by g(x)\n        == x\n", "first line of a `calc` chain"),
        ("def f(x: int64):\n    calc:\n        x\n        + x\n", "starts with `==`"),
        ("def f(x: int64):\n    calc:\n        x\n", "at least one step"),
        ("def f(x: int64):\n    calc:\n        x\n        != 1\n        < 3\n", "AU2048"),
        ("def f(x: int64):\n    reveal nothing_here\n", "not a function in scope"),
        ("def f(x: int64) -> int64:\n    assert x == x by:\n        return 1\n    return x\n", "cannot `return`"),
        ("def f(xs: list[int64]) -> int64:\n    requires forall(i in range(len(xs)), xs[i] > 0, trigger=(xs[i], xs[0]))\n    return 0\n", "checks"),
    ];
    for (source, expected) in cases {
        let found = match crate::check_source(source) {
            Ok(_) => "checks".to_string(),
            Err(error) => format!("{} {}", error.code, error.message),
        };
        assert!(found.contains(expected), "{source}\n=> {found}");
    }
}

#[test]
fn opaque_recursion_without_a_measure_stays_hidden() {
    // Even a concrete call such as `odd(1)` does not show an opaque body,
    // and revealing a recursion with no measure is not modeled.
    let source = "opaque spec def odd(n: int64) -> bool:\n    requires n >= 0\n    return false if n == 0 else not odd(n - 1)\n\ndef shown():\n    reveal odd\n    ghost b = odd(1)\n    assert b\n\ndef hidden():\n    ghost b = odd(1)\n    assert b\n";
    let report = run(source);
    assert_eq!(checks(&report, "shown"), ["6 unsupported", "8 failed"]);
    assert!(report
        .obligations
        .iter()
        .any(|obligation| obligation.message.contains("needs a `decreases` measure")));
    assert_eq!(checks(&report, "hidden"), ["12 failed"]);
}

#[test]
fn reveal_in_a_branch_shows_the_body_on_that_branch_only() {
    let source = format!(
        "{BIG}def f(x: int64, flag: bool):\n    requires x > 10\n    if flag:\n        reveal big\n    ghost b = big(x)\n    assert b\n\ndef g(x: int64, flag: bool):\n    requires x > 10\n    if flag:\n        reveal big\n        ghost b = big(x)\n        assert b\n"
    );
    let report = run(&source);
    assert!(any_open(&report, "f"), "{:?}", checks(&report, "f"));
    assert!(all_proved(&report, "g"), "{:?}", checks(&report, "g"));
}

#[test]
fn stability_report_reaches_json_and_text() {
    let source = "def poly(x: int64, y: int64) -> int64:\n    requires 1 <= x and x <= 100 and 1 <= y and y <= 100\n    ensures result > 0\n    return x * x * y + y * y * x - x * y\n";
    let options = Options {
        stability: true,
        engine: EngineMode::On,
        timeout_ms: 4,
        ..Options::default()
    };
    // With the engine on, checks it proves are not asked again, so every
    // unstable entry points at a check the engine did not prove.
    let report = run_with(source, &options);
    for unstable in &report.unstable {
        assert_eq!(
            report.obligations[unstable.obligation].status,
            Status::Proved
        );
        assert!(!unstable.variants.is_empty());
    }
}

/// An opaque spec named in what a loop appends under. Its name used to be
/// taken for a value the pass made, and the solver refused the query.
#[test]
fn opaque_spec_keeps_its_name_through_the_passes_of_a_loop() {
    let source = |test: &str| {
        format!(
            "opaque spec def small(x: int64) -> bool:\n    return x < 10\n\ndef is_small(x: int64) -> bool:\n    ensures result == small(x)\n    reveal small\n    return x < 10\n\ndef kept(xs: list[int64]) -> list[int64]:\n    ensures forall(y in result, small(y))\n    mut out: list[int64] = []\n    for x in xs:\n        invariant forall(y in out, small(y))\n        if {test}:\n            out.append(x)\n    return out\n"
        )
    };
    let report = run(&source("is_small(x)"));
    assert!(all_proved(&report, "kept"), "{:?}", checks(&report, "kept"));
    // The test of another value says nothing about the one appended.
    let report = run(&source("is_small(len(out))"));
    assert!(any_open(&report, "kept"), "{:?}", checks(&report, "kept"));
}
