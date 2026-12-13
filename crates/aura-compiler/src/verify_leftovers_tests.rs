//! Running totals and `sum`, dict values that are objects or lists,
//! `match` in contracts, local function contracts, closures that meet a
//! callable type's contract, and generator `ensures` (ADR-0235, ADR-0236).

use super::*;

fn verify(source: &str) -> Option<Report> {
    if smt::SolverCommand::find(None).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver for the verifier tests"
        );
        eprintln!("skipping: no SMT solver on PATH");
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, &Options::default()).expect("the verifier runs"))
}

/// Each obligation that was not proved, as `line kind status in function`.
fn open_checks(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "proved",
                Status::Failed { .. } => "failed",
                Status::Unknown => "unknown",
                Status::Unsupported(_) => "unsupported",
            };
            format!(
                "{} {} {status} in {}",
                obligation.span.line,
                obligation.kind.name(),
                obligation.function
            )
        })
        .collect()
}

/// Verifies a program that must prove completely, and runs it to show the
/// interpreter agrees that no check fails.
fn assert_proved(source: &str) {
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(open_checks(&report), Vec::<String>::new(), "{report:#?}");
    assert!(report.is_proved());
    crate::run_source(source).expect("a proved program runs without a failed check");
}

fn assert_open(source: &str, expected: &[&str]) {
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(open_checks(&report), expected, "{report:#?}");
}

#[test]
fn sums_and_running_totals_have_bounds() {
    assert_proved(
        r#"
def total(xs: list[int64]) -> int64:
    requires len(xs) <= 1000
    requires forall(x in xs, 0 <= x and x <= 100)
    ensures result >= 0
    ensures result <= 100 * len(xs)
    return sum(xs)

def loop_total(xs: list[int64]) -> int64:
    requires len(xs) <= 1000
    requires forall(x in xs, 0 <= x and x <= 100)
    ensures result >= 0
    mut t = 0
    for x in xs:
        t += x
    return t

def squares(n: int64) -> int64:
    requires 0 <= n and n <= 100
    ensures result >= 0
    return sum([i * i for i in range(n)])

def positives(xs: list[int64]) -> int64:
    requires len(xs) <= 1000
    requires forall(x in xs, -50 <= x and x <= 50)
    ensures 0 <= result and result <= 50 * len(xs)
    return sum([x for x in xs if x > 0])

def exact(xs: list[int64]) -> int64:
    requires len(xs) == 3
    requires forall(x in xs, 0 <= x and x <= 5)
    ensures result == xs[0] + xs[1] + xs[2]
    return sum(xs)

def main():
    print(total([1, 2, 3]))
    print(loop_total([4, 5]))
    print(squares(4))
    print(positives([-3, 2, 7]))
    print(exact([1, 2, 3]))
"#,
    );
}

#[test]
fn a_total_without_bounds_on_its_items_is_not_proved() {
    // Without a bound on the length, the sum can overflow, and a claim
    // tighter than the items allow is not proved. Items that are never
    // negative still give a total that is never negative. The facts give
    // bounds only, so a check of `sum` they do not prove is not modeled,
    // while a loop the program writes keeps its counterexamples.
    assert_open(
        r#"
def unbounded(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x <= 100)
    ensures result >= 0
    return sum(xs)

def too_tight(xs: list[int64]) -> int64:
    requires len(xs) <= 10
    requires forall(x in xs, 0 <= x and x <= 5)
    ensures result <= 4 * len(xs)
    return sum(xs)

def doubled(xs: list[int64]) -> int64:
    requires len(xs) <= 100
    ensures result >= 0
    mut t = 1
    for x in xs:
        t = t + t
    return t

def written(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x <= 100)
    mut t = 0
    for x in xs:
        t += x
    return t
"#,
        &[
            "5 overflow unsupported in unbounded",
            "10 ensures unsupported in too_tight",
            "15 ensures failed in doubled",
            "18 overflow failed in doubled",
            "25 overflow failed in written",
        ],
    );
}

#[test]
fn dict_values_that_are_objects_or_lists_keep_their_facts() {
    assert_proved(
        r#"
class Account:
    balance: int64
    invariant self.balance >= 0

def read_balance(accounts: dict[str, Account], name: str) -> int64:
    requires name in accounts
    ensures result >= 0
    return accounts[name].balance

def two_names(a: str, b: str) -> int64:
    requires a != b
    ensures result == 5
    mut accounts: dict[str, Account] = {}
    accounts[a.clone()] = Account(balance=5)
    accounts[b.clone()] = Account(balance=7)
    return accounts[a].balance

def first(d: dict[int64, list[int64]], k: int64) -> int64:
    requires k in d
    requires len(d[k]) > 0
    ensures result == d[k][0]
    return d[k][0]

def literal() -> int64:
    ensures result == 3
    d = {"a": [1, 2, 3], "b": [4]}
    return len(d["a"])

def main():
    print(two_names("x", "y"))
    print(first({1: [7]}, 1))
    print(literal())
"#,
    );
}

#[test]
fn a_dict_value_claim_the_invariant_does_not_give_fails() {
    assert_open(
        r#"
class Account:
    balance: int64
    invariant self.balance >= 0

def wrong(accounts: dict[str, Account], name: str) -> int64:
    requires name in accounts
    ensures result > 0
    return accounts[name].balance

def overwritten(name: str) -> int64:
    ensures result == 5
    mut accounts: dict[str, Account] = {}
    accounts[name.clone()] = Account(balance=5)
    accounts[name.clone()] = Account(balance=6)
    return accounts[name].balance
"#,
        &[
            "8 ensures failed in wrong",
            "12 ensures failed in overwritten",
        ],
    );
}

#[test]
fn match_and_is_ok_state_what_a_result_holds() {
    assert_proved(
        r#"
def parse_pos(x: int64) -> Result[int64, str]:
    ensures result.is_ok() == (x > 0)
    ensures match result:
        case Result.Ok(v): v == x
        case Result.Err(_): x <= 0
    if x > 0:
        return Result.Ok(x)
    return Result.Err("not positive")

def use_it(x: int64) -> int64:
    requires x > 5
    ensures result > 5
    match parse_pos(x):
        case Result.Ok(v):
            return v
        case Result.Err(_):
            return 6

def main():
    print(parse_pos(3).is_ok())
    print(use_it(7))
"#,
    );
    assert_open(
        r#"
def wrong(x: int64) -> Result[int64, str]:
    ensures match result:
        case Result.Ok(v): v > 0
        case Result.Err(_): true
    return Result.Ok(x)
"#,
        &["3 ensures failed in wrong"],
    );
}

#[test]
fn local_functions_keep_their_contracts() {
    assert_proved(
        r#"
def outer(n: int64) -> int64:
    requires 0 <= n and n <= 100
    ensures result >= 0
    def step(x: int64) -> int64:
        requires x >= 0
        ensures result > x
        return x + 1
    return step(n)

def captured(limit: int64) -> int64:
    requires 0 < limit and limit < 100
    def clamp(x: int64) -> int64:
        ensures 0 <= result and result <= limit
        if x < 0:
            return 0
        if x > limit:
            return limit
        return x
    return clamp(500)

def countdown(n: int64) -> int64:
    requires 0 <= n and n <= 50
    ensures result == 0
    def down(k: int64) -> int64:
        requires k >= 0
        ensures result == 0
        if k == 0:
            return 0
        return down(k - 1)
    return down(n)

def main():
    print(outer(3))
    print(captured(7))
    print(countdown(4))
"#,
    );
}

#[test]
fn a_local_function_that_breaks_its_contract_fails() {
    assert_open(
        r#"
def broken(n: int64) -> int64:
    def step(x: int64) -> int64:
        requires x >= 0
        ensures result > x
        return x
    return step(n)

def bad_call() -> int64:
    def step(x: int64) -> int64:
        requires x >= 0
        return x
    return step(-5)

def bad_recursion(n: int64) -> int64:
    requires n >= 0
    def down(k: int64) -> int64:
        requires k >= 0
        ensures result == 0
        return down(k - 1)
    return down(n)
"#,
        &[
            // `step(n)` with any `n`, and a body that breaks its `ensures`.
            "4 requires failed in broken",
            "5 ensures failed in broken",
            "11 requires failed in bad_call",
            // The recursive call proves the local function's own `requires`.
            "20 requires failed in bad_recursion",
        ],
    );
}

const STEP: &str = r#"
type Step = def(n: int64) -> int64:
    requires 0 <= n and n < 100
    ensures result > n

def apply_twice(f: Step, x: int64) -> int64:
    requires 0 <= x and x < 50
    ensures result > x
    y = f(x)
    if y < 100:
        return f(y)
    return y
"#;

#[test]
fn closures_and_local_functions_meet_a_callable_types_contract() {
    let source = format!(
        r#"{STEP}
def by_lambda(k: int64) -> int64:
    requires 1 <= k and k <= 10
    ensures result > 3
    return apply_twice(lambda n: n + k, 3)

def by_local(k: int64) -> int64:
    requires 1 <= k and k <= 10
    def bump(n: int64) -> int64:
        requires 0 <= n and n < 100
        return n + k
    return apply_twice(bump, 3)
"#
    );
    let Some(report) = verify(&source) else {
        return;
    };
    let open: Vec<String> = open_checks(&report)
        .into_iter()
        .filter(|line| line.ends_with(" in by_lambda") || line.ends_with(" in by_local"))
        .collect();
    assert_eq!(open, Vec::<String>::new(), "{report:#?}");
}

#[test]
fn a_closure_that_breaks_the_callable_types_contract_fails() {
    let source = format!(
        r#"{STEP}
def bad(k: int64) -> int64:
    requires 0 <= k and k <= 10
    return apply_twice(lambda n: n + k, 3)
"#
    );
    let Some(report) = verify(&source) else {
        return;
    };
    let failed = report.obligations.iter().find(|obligation| {
        obligation.function == "bad" && obligation.message.contains("meets the contract of `Step`")
    });
    assert!(
        matches!(failed.map(|o| &o.status), Some(Status::Failed { .. })),
        "{report:#?}"
    );
}

const GENERATORS: &str = r#"
from iter import Generator

def countdown(n: int64) -> Generator[int64]:
    requires 0 <= n and n <= 100
    ensures 0 < result and result <= n
    mut i = n
    while i > 0:
        invariant 0 <= i and i <= n
        yield i
        i -= 1

def any_ints(n: int64) -> Generator[int64]:
    mut i = 0
    while i < n:
        yield i
        i += 1
"#;

#[test]
fn a_generator_ensures_holds_for_each_item_a_loop_receives() {
    assert_proved(&format!(
        r#"{GENERATORS}
def last(n: int64) -> int64:
    requires 0 <= n and n <= 100
    mut t = 0
    for x in countdown(n):
        assert 0 < x and x <= n
        t = x
    return t

def main():
    print(last(3))
"#
    ));
}

#[test]
fn a_generator_ensures_reaches_only_the_generator_the_call_made() {
    // `g` may hold a generator without the clause by the time the loop
    // reads it, so the loop knows nothing of its items.
    assert_open(
        &format!(
            r#"{GENERATORS}
def swapped(n: int64) -> int64:
    requires 0 <= n and n <= 100
    mut g = countdown(n)
    if n > 3:
        g = any_ints(n)
    mut t = 0
    for x in g:
        assert x > 0
        t = x
    return t
"#
        ),
        &["26 assert failed in swapped"],
    );
}

#[test]
fn a_generator_that_yields_outside_its_ensures_fails_and_traps() {
    let source = r#"
from iter import Generator

def odd(n: int64) -> Generator[int64]:
    requires 0 <= n and n <= 100
    ensures result % 2 == 0
    mut i = 0
    while i < n:
        invariant 0 <= i and i <= n
        yield i + 1
        i += 1

def main():
    for x in odd(3):
        print(x)
"#;
    assert_open(source, &["6 ensures failed in odd"]);
    let error = crate::run_source(source).expect_err("the first item breaks the clause");
    assert!(
        error.message.contains("`ensures` clause failed"),
        "{error:?}"
    );
}

#[test]
fn a_generators_requires_is_not_called_unused() {
    // The body's checks need the clause, though the call that starts the
    // generator has none of its own.
    let Some(report) = verify(&format!(
        "{GENERATORS}\ndef main():\n    for x in countdown(3):\n        print(x)\n"
    )) else {
        return;
    };
    assert!(
        report
            .lints
            .iter()
            .all(|lint| lint.kind != lints::LintKind::UnusedRequires),
        "{:#?}",
        report.lints
    );
}
