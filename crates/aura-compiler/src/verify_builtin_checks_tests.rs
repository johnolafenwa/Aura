//! Checks that builtins, patterns and decorators make (ADR-0310,
//! ADR-0311): waits, `control.retry`, `min` and `max`, owned patterns, and
//! the source line of a call the compiler expands to a loop. Each correct
//! program proves, and each broken one beside it stays open.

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

/// Each check that is not proved, as `line kind: message (status)`.
fn open_checks(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Failed { .. } => "failed",
                Status::Unsupported(_) => "not modeled",
                _ => "undecided",
            };
            format!(
                "{} {}: {} ({status})",
                obligation.span.line,
                obligation.kind.name(),
                obligation.message
            )
        })
        .collect()
}

fn assert_open(source: &str, expected: &[&str]) -> Option<Report> {
    let report = verify(source)?;
    assert_eq!(open_checks(&report), expected, "{report:#?}");
    Some(report)
}

fn assert_proved(source: &str) {
    if assert_open(source, &[]).is_some() {
        crate::run_source(source).expect("a proved program runs without a failed check");
    }
}

fn status_of(report: &Report, name: &str) -> FunctionStatus {
    report
        .function_reports
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("no function `{name}` in {:?}", report.function_reports))
        .status
}

#[test]
fn a_negative_duration_can_be_made_and_compared() {
    assert_proved(
        r#"
def before(minutes: int64) -> Duration:
    return Duration.minutes(minutes)

def pick(slow: bool) -> Duration:
    ensures 0ms < result and result <= 5s
    if slow:
        return 5s
    return Duration.ms(5)

def main():
    early = Duration.ms(-5)
    assert early < 0ms
    assert early != Duration.ms(5)
    assert Duration.seconds(60) == Duration.minutes(1)
    assert (early, 2) < (0ms, 1)
    assert pick(true) > 0ms
    print(before(-9223372036854775807 - 1))
"#,
    );
}

#[test]
fn a_false_claim_about_a_duration_stays_open() {
    assert_open(
        r#"
def wrong(amount: int64):
    assert Duration.ms(amount) >= 0ms

def main():
    assert Duration.seconds(1) == Duration.ms(1)
    wrong(1)
"#,
        &[
            "3 assert: `assert` condition (failed)",
            "6 assert: `assert` condition (failed)",
        ],
    );
}

#[test]
fn a_wait_the_host_timer_holds_proves() {
    assert_proved(
        r#"
def nap(wait: Duration):
    requires 0ms <= wait and wait <= 1s
    sleep(wait)

def nap_ms(amount: int64):
    requires 0 <= amount and amount < 10
    sleep(Duration.ms(amount))

def main():
    nap(1ms)
    nap_ms(2)
    jobs = Queue[int64](capacity=1)
    print(jobs.get_or(3, timeout=1ms))
    print(select(jobs, 0ms))
"#,
    );
}

/// A `Duration` is made without a check, so the wait must have one: these
/// programs stop when they run.
#[test]
fn a_negative_or_endless_wait_stays_open_at_the_wait() {
    let wait = |op: &str| {
        format!("requires: the wait of `{op}` is not negative and at most 292 years (failed)")
    };
    let cases = [
        ("sleep(Duration.ms(-5))", "sleep"),
        ("sleep(Duration.minutes(9223372036854775807))", "sleep"),
        ("print(select(jobs, Duration.ms(-1)))", "select"),
        ("print(jobs.put(1, timeout=Duration.ms(-1)))", "put"),
        ("print(jobs.get(timeout=Duration.ms(-1)))", "get"),
        ("print(jobs.poll(timeout=Duration.ms(-1)))", "poll"),
        ("print(jobs.get_or(3, timeout=Duration.ms(-1)))", "get_or"),
    ];
    for (call, op) in cases {
        let source = format!(
            "def main():\n    jobs = Queue[int64](capacity=1)\n    {call}\n    print(len(\"\"))\n"
        );
        let Some(report) = assert_open(&source, &[&format!("3 {}", wait(op))]) else {
            return;
        };
        assert_eq!(status_of(&report, "main"), FunctionStatus::RuntimeChecked);
        crate::run_source(&source).expect_err(call);
    }
    let tasks = r#"
def one() -> int64:
    return 1

def main():
    with TaskGroup() as group:
        first = group.start(one)
        print(first.result(timeout=Duration.ms(-1)))
        print(first.poll(timeout=Duration.ms(-1)))
        print(first.result_or(2, timeout=Duration.ms(-1)))
        print(wait_any([first], timeout=Duration.ms(-1)))
        print(wait_all([first], timeout=Duration.ms(-1)))
"#;
    let expected: Vec<String> = ["result", "poll", "result_or", "wait_any", "wait_all"]
        .iter()
        .enumerate()
        .map(|(index, op)| format!("{} {}", index + 8, wait(op)))
        .collect();
    assert_open(
        tasks,
        &expected.iter().map(String::as_str).collect::<Vec<_>>(),
    );
}

#[test]
fn a_wait_of_unknown_length_is_not_proved() {
    assert_open(
        r#"
def nap(wait: Duration):
    sleep(wait)

def longer(wait: Duration):
    requires 0ms <= wait
    sleep(wait * 2)

def main():
    nap(1ms)
    longer(1ms)
"#,
        &[
            "3 requires: the wait of `sleep` is not negative and at most 292 years (failed)",
            "7 requires: the wait of `sleep` is not negative and at most 292 years (failed)",
            "7 overflow: duration result in range (failed)",
        ],
    );
}

#[test]
fn duration_arithmetic_is_exact() {
    assert_proved(
        r#"
def twice(wait: Duration) -> Duration:
    requires 0ms <= wait and wait <= 1s
    ensures result == wait + wait and result <= 2s
    return wait * 2

def share(total: Duration, parts: int64) -> Duration:
    requires 0ms <= total and parts > 0
    ensures 0ms <= result and result * parts <= total
    return total // parts

def main():
    assert 2s + 500ms == 2500ms
    assert 3 * 1s - 4s == Duration.seconds(-1)
    assert Duration.ms(-3) // 2 == Duration.ms(-1) - 1ms // 2
    sleep(twice(1ms))
    print(share(1s, 4))
"#,
    );
}

#[test]
fn a_broken_duration_calculation_stays_open() {
    assert_open(
        r#"
def add(a: Duration, b: Duration) -> Duration:
    return a + b

def split(total: Duration, parts: int64) -> Duration:
    requires 0ms <= total and total <= 1s
    return total // parts

def twice(wait: Duration) -> Duration:
    requires 0ms <= wait and wait <= 1s
    ensures result == wait
    return wait * 2

def main():
    print(add(1s, 1s))
    print(split(1s, 2))
    print(twice(1s))
"#,
        &[
            "3 overflow: duration result in range (failed)",
            "7 division by zero: divisor is not zero (failed)",
            "11 ensures: `ensures` clause `result == wait` (failed)",
        ],
    );
}

/// A `Duration` a queue carries is not a wait.
#[test]
fn a_duration_payload_is_not_a_wait() {
    assert_proved(
        r#"
def main():
    waits = Queue[Duration](capacity=1)
    print(waits.put(Duration.ms(-1), timeout=1ms))
    print(waits.get_or(Duration.ms(-2), timeout=1ms))
"#,
    );
}

const RETRY: &str = r#"
import control

def once() -> Result[int64, str]:
    return Result.Ok(1)

def go(attempts: int32, backoff: Duration) -> Result[int64, str]:
    REQUIRES
    return control.retry(once, max_attempts=attempts, initial_backoff=backoff)

def main():
    print(go(3, 1ms))
    print(control.retry(once, max_attempts=1))
"#;

#[test]
fn a_retry_with_checked_arguments_proves() {
    assert_proved(&RETRY.replace(
        "REQUIRES",
        "requires attempts >= 1 and 0ms <= backoff and backoff <= 1s",
    ));
}

#[test]
fn a_retry_proves_its_arguments_where_it_is_called() {
    assert_open(
        &RETRY.replace("REQUIRES", "requires attempts >= 0 and backoff <= 1s"),
        &[
            "9 requires: `initial_backoff` of `control.retry` is not negative and at most 292 years (failed)",
            "9 requires: `max_attempts` of `control.retry` is at least 1 (failed)",
        ],
    );
    let none = RETRY
        .replace("    REQUIRES\n", "")
        .replace("max_attempts=1)", "max_attempts=0)");
    let Some(report) = verify(&none) else {
        return;
    };
    assert_eq!(status_of(&report, "main"), FunctionStatus::RuntimeChecked);
    crate::run_source(&none).expect_err("no attempt is allowed");
}

const OWNED: &str = r#"
def find(n: int64) -> Result[str | None, int64]:
    if n > 0:
        return Result.Ok("a")
    return Result.Err(n)

def pair(n: int64) -> (str | int64, int64 | None):
    if n > 0:
        return ("a", n)
    return (n, None)

def main():
    match own find(1):
        case Result.Ok(str as name):
            BODY
            print(name)
        case _:
            print("none")
    match own pair(1):
        case (str as text, int64 as count) if count > 0:
            print(text)
        case (int64 as count, _):
            print(count)
        case _:
            print("other")
"#;

#[test]
fn an_owned_pattern_takes_the_payload_it_selected() {
    assert_proved(&OWNED.replace("BODY", "pass"));
}

#[test]
fn an_owned_arm_is_still_reached() {
    assert_open(
        &OWNED.replace("BODY", "assert len(name) == 0"),
        &["15 assert: `assert` condition (failed)"],
    );
}

/// The payload a pattern tests is a part of the value: a write to the value
/// changes it.
#[test]
fn a_payload_read_again_after_a_write_is_not_the_old_one() {
    assert_open(
        r#"
def change(found: mut Result[int64 | None, str]):
    found = Result.Ok(None)

def main():
    mut found: Result[int64 | None, str] = Result.Ok(3)
    change(found)
    match found:
        case Result.Ok(int64 as value):
            assert false
        case _:
            assert false
"#,
        &[
            "10 assert: `assert` condition (failed)",
            "12 assert: `assert` condition (failed)",
        ],
    );
}

const TOP: &str = r#"
def top(values: list[int64]) -> int64:
    REQUIRES
    return max(values)

def main():
    print(top([1, 2]))
"#;

#[test]
fn the_largest_of_an_empty_list_is_a_runtime_check() {
    assert_proved(&TOP.replace("REQUIRES", "requires len(values) > 0"));
    let open = TOP.replace("    REQUIRES\n", "");
    let Some(report) = assert_open(
        &open,
        &["3 built-in: `max(...)` has an element to return (failed)"],
    ) else {
        return;
    };
    // Like an index, it is not something the program wrote, so the
    // `contracts` level lets the program run with the check in place.
    assert_eq!(status_of(&report, "top"), FunctionStatus::RuntimeChecked);
    assert!(Level::Contracts.stopping(&report).is_empty());
    assert!(!Level::Strict.stopping(&report).is_empty());
}

/// An `assert` whose message reads like a builtin's is still an `assert`.
#[test]
fn a_written_assert_with_a_builtin_message_stays_written() {
    let source = r#"
def top(values: list[int64]) -> int64:
    assert len(values) > 0, "`max(...)` of an empty collection"
    return max(values)

def main():
    print(top([1, 2]))
"#;
    if let Some(report) = verify(source) {
        assert_eq!(status_of(&report, "top"), FunctionStatus::Failed);
    }
}

const DECORATED: &str = r#"
type Step = Callable[def(n: int64) -> int64]

def same(f: own Step) -> Step:
    return f

@same
def half(n: int64) -> int64:
    requires n >= 0
    ensures result >= 0
    return n // 2

def main():
    print(half(4))
"#;

#[test]
fn a_decorated_function_with_a_requires_runs_at_contracts() {
    let Some(report) = verify(DECORATED) else {
        return;
    };
    assert_eq!(
        status_of(&report, "half (decorators)"),
        FunctionStatus::RuntimeChecked
    );
    assert!(Level::Contracts.stopping(&report).is_empty());
    assert!(!Level::Strict.stopping(&report).is_empty());
    crate::run_source(DECORATED).expect("the program runs");
    // A caller still proves the `requires` of the decorated name.
    let broken = DECORATED.replace("half(4)", "half(-4)");
    let report = verify(&broken).expect("the solver ran above");
    assert_eq!(status_of(&report, "main"), FunctionStatus::Failed);
    crate::run_source(&broken).expect_err("`requires` is checked at run time");
}

/// A function the program itself passes as a value is not excused.
#[test]
fn a_written_function_value_with_a_requires_still_fails() {
    let source = DECORATED
        .replace("@same\n", "")
        .replace("print(half(4))", "print(same(half)(4))");
    if let Some(report) = verify(&source) {
        assert_eq!(status_of(&report, "main"), FunctionStatus::Failed);
    }
}

/// No run checks the invariant of a parameter of a function called through
/// a value, so that part of a decorated function stays failed.
#[test]
fn a_decorated_function_that_assumes_an_invariant_still_fails() {
    let source = r#"
class Level:
    value: int64
    invariant self.value >= 0

type Read = Callable[def(level: Level) -> int64]

def same(f: own Read) -> Read:
    return f

@same
def read(level: Level) -> int64:
    ensures result >= 0
    return level.value

def main():
    print(read(Level(value=1)))
"#;
    if let Some(report) = verify(source) {
        assert_eq!(
            status_of(&report, "read (decorators)"),
            FunctionStatus::Failed
        );
    }
}

#[test]
fn a_broken_requires_through_map_is_reported_at_the_call() {
    assert_open(
        r#"
def half(n: int64) -> int64:
    requires n >= 0
    return n // 2

def halves(values: list[int64]) -> list[int64]:
    made = values.map(half)
    print("made")
    return made

def main():
    print(halves([1, 2]))
"#,
        &["7 requires: `requires` of `half` holds: `n >= 0` (failed)"],
    );
}
