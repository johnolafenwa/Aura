//! Comprehensions, stepped slices, bit operations of two unknowns, list
//! equality, and `Array` values (ADR-0210).
use super::*;

/// Verifies `source` with the solver on this machine. Without one the test
/// is skipped, except under CI, which installs a pinned Z3.
fn verify(source: &str) -> Option<Report> {
    let options = Options::default();
    if smt::SolverCommand::find(options.solver.as_deref()).is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install an SMT solver for the verifier tests"
        );
        eprintln!("skipping: no SMT solver on PATH");
        return None;
    }
    let program = crate::check_source(source).expect("the program checks");
    let module = crate::mir::lower_for_verification(&program);
    Some(verify_module(&program, &module, &options).expect("the verifier runs"))
}

/// Each obligation that was not proved, as `line kind status`, with an
/// undecided one counted as failed: a quantified fact can make a busy
/// solver give up on a counterexample, and either answer refutes.
fn open_checks(report: &Report) -> Vec<String> {
    report
        .obligations
        .iter()
        .filter(|obligation| obligation.status != Status::Proved)
        .map(|obligation| {
            let status = match &obligation.status {
                Status::Proved => "proved",
                Status::Failed { .. } | Status::Unknown => "failed",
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

// ----- Comprehensions and loops that append ----------------------------

#[test]
fn a_comprehension_gives_each_element_from_its_pass() {
    assert_proved(
        r#"
def doubled(xs: list[int64]) -> list[int64]:
    requires forall(x in xs, 0 <= x and x < 1000)
    ensures len(result) == len(xs)
    ensures forall(i in range(len(xs)), result[i] == 2 * xs[i])
    return [2 * x for x in xs]

def squares(n: int64) -> list[int64]:
    requires 0 <= n and n < 1000
    ensures len(result) == n
    ensures forall(i in range(n), result[i] == i * i)
    return [i * i for i in range(n)]

def first_double(xs: list[int64]) -> int64:
    requires len(xs) > 0
    requires forall(x in xs, 0 <= x and x < 1000)
    ensures result == 2 * xs[0]
    ys = [2 * x for x in xs]
    return ys[0]

def helper(x: int64) -> int64:
    requires 0 <= x and x < 1000
    ensures result > x
    return x + 1

def called(xs: list[int64]) -> list[int64]:
    requires forall(x in xs, 0 <= x and x < 1000)
    ensures forall(i in range(len(xs)), result[i] > xs[i])
    return [helper(x) for x in xs]

def lengths(xs: list[str]) -> list[int64]:
    ensures len(result) == len(xs)
    ensures forall(i in range(len(xs)), result[i] == len(xs[i]))
    return [len(s) for s in xs]

def main():
    print(doubled([1, 2, 3])[2])
    print(squares(4)[3])
    print(first_double([5]))
    print(called([1, 2])[1])
    print(lengths(["ab", ""])[0])
"#,
    );
}

#[test]
fn a_filter_keeps_the_elements_that_pass_and_counts_them() {
    assert_proved(
        r#"
def positives(xs: list[int64]) -> list[int64]:
    ensures len(result) <= len(xs)
    ensures forall(y in result, y > 0)
    return [x for x in xs if x > 0]

def two_kept(xs: list[int64]) -> list[int64]:
    requires len(xs) == 3 and xs[0] > 0 and xs[1] <= 0 and xs[2] > 0
    ensures len(result) == 2
    ensures result[0] == xs[0] and result[1] == xs[2]
    return [x for x in xs if x > 0]

def main():
    print(len(positives([1, -2, 3])))
    print(len(two_kept([1, -2, 3])))
"#,
    );
}

#[test]
fn a_loop_that_appends_gives_each_element() {
    assert_proved(
        r#"
def tripled(xs: list[int64]) -> list[int64]:
    requires forall(x in xs, 0 <= x and x < 1000)
    ensures len(result) == len(xs)
    ensures forall(i in range(len(xs)), result[i] == xs[i] * 3)
    mut out: list[int64] = []
    for x in xs:
        out.append(x * 3)
    return out

def main():
    print(tripled([1, 2])[1])
"#,
    );
}

#[test]
fn a_wrong_claim_about_a_comprehension_has_a_counterexample() {
    assert_open(
        r#"
def shifted(xs: list[int64]) -> list[int64]:
    requires forall(x in xs, 0 <= x and x < 1000)
    ensures forall(i in range(len(xs)), result[i] == xs[i])
    return [x + 1 for x in xs]

def above_one(xs: list[int64]) -> list[int64]:
    ensures forall(y in result, y > 1)
    return [x for x in xs if x > 0]

def three_kept(xs: list[int64]) -> list[int64]:
    requires len(xs) == 3 and xs[0] > 0 and xs[1] <= 0 and xs[2] > 0
    ensures len(result) == 3
    return [x for x in xs if x > 0]

def main():
    print(len(shifted([1])))
"#,
        &["4 ensures failed", "8 ensures failed", "13 ensures failed"],
    );
}

#[test]
fn a_comprehension_inside_another_stays_not_modeled() {
    // `sum` is modeled (ADR-0235): the bounded total proves.
    assert_open(
        r#"
def products(n: int64) -> list[int64]:
    requires 0 <= n and n < 10
    ensures forall(y in result, y >= 0)
    return [i * j for i in range(n) for j in range(n)]

def total(xs: list[int64]) -> int64:
    requires forall(x in xs, 0 <= x and x < 1000)
    requires len(xs) < 1000
    ensures result >= 0
    return sum(xs)

def main():
    print(len(products(3)))
"#,
        &["4 ensures unsupported"],
    );
}

// ----- Stepped slices ----------------------------------------------------

#[test]
fn a_stepped_slice_has_its_length_and_elements() {
    assert_proved(
        r#"
def every_third(xs: list[int64]) -> list[int64]:
    requires len(xs) == 10
    ensures len(result) == 4
    ensures result[3] == xs[9]
    return xs[::3]

def down_two(xs: list[int64]) -> list[int64]:
    requires len(xs) == 5
    ensures len(result) == 3
    ensures result[0] == xs[4] and result[2] == xs[0]
    return xs[::-2]

def inner(xs: list[int64]) -> list[int64]:
    requires len(xs) >= 6
    ensures len(result) == 2
    ensures result[1] == xs[3]
    return xs[1:5:2]

def halves(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs) // 2 + len(xs) % 2
    return xs[::2]

def last(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures result == xs[len(xs) - 1]
    return xs[::-1][0]

def by(xs: list[int64], k: int64) -> list[int64]:
    requires len(xs) == 6 and k > 0
    ensures len(result) <= 6
    return xs[::k]

def backwards(s: str) -> str:
    ensures len(result) == len(s)
    return s[::-1]

def odd_places(s: str) -> str:
    requires len(s) == 5
    ensures len(result) == 2
    return s[1::2]

def main():
    print(every_third([0, 1, 2, 3, 4, 5, 6, 7, 8, 9])[3])
    print(down_two([0, 1, 2, 3, 4])[1])
    print(inner([0, 1, 2, 3, 4, 5])[0])
    print(len(halves([1, 2, 3])))
    print(last([4, 5]))
    print(len(by([1, 2, 3, 4, 5, 6], 4)))
    print(backwards("abc"))
    print(odd_places("abcde"))
"#,
    );
}

#[test]
fn a_wrong_claim_about_a_stepped_slice_fails() {
    assert_open(
        r#"
def thirds(xs: list[int64]) -> list[int64]:
    requires len(xs) == 5
    ensures len(result) == 3
    return xs[::3]

def first(xs: list[int64]) -> int64:
    requires len(xs) == 4
    ensures result == xs[0]
    return xs[::-1][0]

def main():
    print(len(thirds([1, 2, 3, 4, 5])))
"#,
        &["4 ensures failed", "9 ensures failed"],
    );
}

// ----- List equality -------------------------------------------------------

#[test]
fn lists_of_scalars_compare_element_by_element() {
    assert_open(
        r#"
def same(xs: list[int64]) -> bool:
    requires xs == [3, 4]
    ensures result
    return len(xs) == 2 and xs[1] == 4

def differ(xs: list[int64]) -> bool:
    requires len(xs) == 2 and xs[0] == 3
    ensures result
    return xs == [3, 4]

def main():
    print(differ([3, 4]))
"#,
        &["9 ensures failed"],
    );
}

// ----- Arrays ------------------------------------------------------------

#[test]
fn array_elements_follow_their_constructors_and_writes() {
    assert_proved(
        r#"
def listed() -> int64:
    a = Array[int64].from_list([1, 2, 3, 4], [2, 2])
    assert a.len() == 4
    assert a[1, 1] == 4
    assert a[-1, 0] == 3
    return a[0, 1]

def written() -> int64:
    mut a = Array[int64].zeros([3, 3])
    a[1, 2] = 7
    a[2, 2] = 1
    assert a[1, 2] == 7
    assert a[0, 0] == 0
    assert a.len() == 9
    return a[2, 2]

def filled() -> float64:
    a = Array[float64].full([4], 0.5)
    assert a[3] == 0.5
    return a[3]

def main():
    print(listed())
    print(written())
    print(filled())
"#,
    );
}

#[test]
fn array_shapes_follow_their_members() {
    assert_proved(
        r#"
def rows(a: Array[int64]) -> int64:
    requires a.shape() == [10, 2]
    b = a[2:5]
    assert b.shape() == [3, 2]
    assert b[0, 1] == a[2, 1]
    return b.len()

def reshaped(a: Array[int64]) -> int64:
    requires a.shape() == [6]
    b = a.reshape([2, 3])
    assert b[1, 0] == a[3]
    c = a.reshape([-1, 2])
    assert c.shape() == [3, 2]
    return b.len()

def flat(a: Array[int64]) -> int64:
    requires a.shape() == [2, 5]
    f = a.flatten()
    assert f[7] == a[1, 2]
    return f.len()

def turned(a: Array[int64]) -> int64:
    requires a.shape() == [2, 5]
    t = a.transpose()
    assert t.shape() == [5, 2]
    return t.len()

def product(a: Array[float64], b: Array[float64]) -> Array[float64]:
    requires a.shape() == [2, 3]
    requires b.shape() == [3, 4]
    ensures result.shape() == [2, 4]
    return a.matmul(b)

def sum_of(a: Array[int64], b: Array[int64]) -> Array[int64]:
    requires a.shape() == [3] and b.shape() == [3]
    requires 0 <= a[0] and a[0] < 100 and 0 <= b[0] and b[0] < 100
    requires 0 <= a[1] and a[1] < 100 and 0 <= b[1] and b[1] < 100
    requires 0 <= a[2] and a[2] < 100 and 0 <= b[2] and b[2] < 100
    ensures result.shape() == [3]
    ensures result[1] == a[1] + b[1]
    return a + b

def scaled(a: Array[float64]) -> int64:
    requires a.shape() == [2]
    b = a * 2.0
    return b.len()

def main():
    print(1)
"#,
    );
}

#[test]
fn array_checks_that_can_fail_are_found() {
    assert_open(
        r#"
def negative() -> int64:
    a = Array[int64].zeros([2, -1])
    return a.len()

def short() -> int64:
    a = Array[int64].from_list([1, 2, 3], [2, 2])
    return a.len()

def wrong_element() -> int64:
    a = Array[int64].from_list([1, 2, 3, 4], [2, 2])
    assert a[1, 0] == 2
    return 0

def past_the_end() -> int64:
    mut a = Array[int64].zeros([3])
    a[3] = 1
    return 0

def long_slice(a: Array[int64]) -> int64:
    requires a.shape() == [10]
    b = a[5:11]
    return b.len()

def wrong_count(a: Array[int64]) -> int64:
    requires a.shape() == [6]
    b = a.reshape([4, 2])
    return b.len()

def overflow(a: Array[int64], b: Array[int64]) -> Array[int64]:
    requires a.shape() == b.shape()
    return a + b

def zero_divisor(a: Array[float64], b: Array[float64]) -> Array[float64]:
    requires a.shape() == [3] and b.shape() == [3]
    return a / b

def mismatch(a: Array[int64], b: Array[int64]) -> int64:
    requires a.shape() == [3] and b.shape() == [4]
    c = a.wrapping_add(b)
    return c.len()

def inner_sizes(a: Array[float64], b: Array[float64]) -> Array[float64]:
    requires a.shape() == [2, 3]
    requires b.shape() == [2, 4]
    return a.matmul(b)

def dotted(a: Array[float64], b: Array[float64]) -> float64:
    requires a.shape() == [2] and b.shape() == [3]
    return a.dot(b)

def huge() -> int64:
    a = Array[int64].zeros([4294967296, 4294967296, 0])
    return a.len()

def main():
    print(1)
"#,
        &[
            "3 requires failed",
            "7 requires failed",
            "12 assert failed",
            "17 index in range failed",
            "22 index in range failed",
            "27 requires failed",
            "32 overflow failed",
            "36 division by zero failed",
            "40 requires failed",
            "46 requires failed",
            "50 requires failed",
            "53 requires failed",
        ],
    );
}

/// A stepped `range` bounds its target below the stop, `range(stop=n)`
/// counts like `range(n)`, and `enumerate(xs, start=1)` proves its count
/// fits: three false failures found making the book strict (ADR-0286).
#[test]
fn stepped_and_named_ranges_and_an_enumerate_start_prove() {
    let Some(report) = verify(
        r#"
def every_fourth(xs: list[int64]) -> int64:
    mut total = 0
    for i in range(0, len(xs), 4):
        total = xs[i]
    return total

def lanes_ahead(xs: list[int64]) -> int64:
    mut total = 0
    for i in range(0, len(xs) - 3, 4):
        total = xs[i + 3]
    return total

def first_three(xs: list[int64]) -> int64:
    requires len(xs) >= 3
    mut total = 0
    for i in range(stop=3):
        total = xs[i]
    for i in range(1, stop=3):
        total = xs[i]
    return total

def numbered(xs: list[int64]) -> int64:
    mut last = 0
    for n, x in enumerate(xs, start=1):
        last = n
    return last
"#,
    ) else {
        return;
    };
    assert!(
        open_checks(&report).is_empty(),
        "{:#?}",
        open_checks(&report)
    );
}

/// The bound a stepped `range` gives is no wider than the truth: reading
/// past the stop, or a stop past the list, still fails.
#[test]
fn a_stepped_range_still_refutes_reads_past_its_stop() {
    let Some(report) = verify(
        r#"
def past_stop(xs: list[int64]) -> int64:
    mut total = 0
    for i in range(0, len(xs) + 4, 4):
        total = xs[i]
    return total

def ahead(xs: list[int64]) -> int64:
    mut total = 0
    for i in range(0, len(xs), 4):
        total = xs[i + 3]
    return total
"#,
    ) else {
        return;
    };
    let open = open_checks(&report);
    assert!(
        open.contains(&"5 index in range failed".to_string()),
        "{open:#?}"
    );
    assert!(
        open.contains(&"11 index in range failed".to_string()),
        "{open:#?}"
    );
}
