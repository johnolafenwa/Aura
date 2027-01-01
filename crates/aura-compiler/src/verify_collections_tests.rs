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

/// Each obligation that was not proved, as `line kind status`.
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
    assert!(!report.obligations.is_empty());
    crate::run_source(source).expect("a proved program runs without a failed check");
}

fn assert_open(source: &str, expected: &[&str]) {
    let Some(report) = verify(source) else {
        return;
    };
    assert_eq!(open_checks(&report), expected, "{report:#?}");
}

/// Runs a program whose own `assert`s compare an operation with the facts
/// its model states, over a spread of inputs.
/// The checks named must stay open. Their facts are quantified, so a busy
/// solver may give up on the counterexample instead of finding it: either
/// answer is accepted, a proof is not.
fn assert_refuted_or_undecided(source: &str, expected: &[&str]) {
    let Some(report) = verify(source) else {
        return;
    };
    let open: Vec<String> = open_checks(&report)
        .iter()
        .map(|check| check.replace(" unknown", " failed"))
        .collect();
    assert_eq!(open, expected, "{report:#?}");
}

fn assert_runs(source: &str) {
    crate::run_source(source).expect("the model's facts hold when the program runs");
}

#[test]
fn membership_in_a_list_is_the_contract_s_exists() {
    assert_proved(
        r#"
def has(xs: list[int64], k: int64) -> bool:
    ensures result == exists(x in xs, x == k)
    return k in xs

def has_method(xs: list[int64], k: int64) -> bool:
    ensures result == (k in xs)
    return xs.contains(k)

def lacks(xs: list[str], k: str) -> bool:
    ensures result == forall(x in xs, x != k)
    return k not in xs

def found_at(xs: list[int64], i: int64) -> bool:
    requires 0 <= i and i < len(xs)
    ensures result
    return xs[i] in xs

def pick(xs: list[int64], k: int64) -> int64:
    ensures result == 1 or result == 0
    ensures (result == 1) == xs.contains(k)
    if k in xs:
        return 1
    return 0

def caller(xs: list[int64]) -> bool:
    requires len(xs) > 2
    ensures result
    return has(xs, xs[2])

def literal() -> bool:
    ensures result
    return 2 in [1, 2, 3]

def main():
    print(has([1, 2, 3], 2))
    print(has_method([1, 2, 3], 5))
    print(lacks(["a"], "b"))
    print(found_at([4, 5], 1))
    print(pick([4, 5], 4))
    print(caller([1, 2, 3]))
    print(literal())
"#,
    );
}

#[test]
fn a_wrong_claim_about_membership_still_fails() {
    assert_open(
        r#"
def always(xs: list[int64], k: int64) -> bool:
    ensures result
    return k in xs

def never(xs: list[int64], k: int64) -> bool:
    requires len(xs) > 0
    ensures not result
    return k in xs

def first_only(xs: list[int64], k: int64) -> bool:
    requires len(xs) > 0
    ensures result == (xs[0] == k)
    return k in xs

def absent() -> bool:
    ensures result
    return 4 in [1, 2, 3]

def main():
    print(always([1], 1))
    print(never([1], 2))
    print(first_only([1], 1))
    print(absent())
"#,
        &[
            "3 ensures failed",
            "8 ensures failed",
            "13 ensures failed",
            "17 ensures failed",
        ],
    );
}

#[test]
fn membership_of_a_float_stays_unmodeled() {
    assert_open(
        r#"
def has(xs: list[float64], k: float64) -> bool:
    ensures result
    return k in xs

def main():
    print(has([1.0], 1.0))
"#,
        &["3 ensures unsupported"],
    );
}

#[test]
fn membership_agrees_with_a_search_at_run_time() {
    assert_runs(
        r#"
def search(xs: list[int64], k: int64) -> bool:
    mut found = false
    for x in xs:
        if x == k:
            found = true
    return found

def check(xs: list[int64]):
    for k in range(-2, 6):
        assert (k in xs) == search(xs, k)
        assert xs.contains(k) == search(xs, k)

def main():
    check([])
    check([0])
    check([3, 1, 3])
    check([-2, 5, 4, 4, 0])
    names = ["a", "", "b"]
    assert "a" in names
    assert "" in names
    assert "c" not in names
"#,
    );
}

#[test]
fn a_slice_has_its_length_and_the_elements_it_copies() {
    assert_proved(
        r#"
def mid(xs: list[int64]) -> int64:
    requires len(xs) > 3
    ensures result == xs[1]
    ys = xs[1:3]
    assert len(ys) == 2
    assert len(xs[1:3]) == 2
    return ys[0]

def tail(xs: list[int64]) -> list[int64]:
    requires len(xs) > 0
    ensures len(result) == len(xs) - 1
    ensures forall(i in range(len(result)), result[i] == xs[i + 1])
    return xs[1:]

def head(xs: list[int64]) -> list[int64]:
    requires len(xs) >= 2
    ensures len(result) == len(xs) - 2
    return xs[:-2]

def last_two(xs: list[int64]) -> list[int64]:
    requires len(xs) >= 2
    ensures len(result) == 2
    ensures result[1] == xs[len(xs) - 1]
    ensures result[0] == xs[-2]
    return xs[-2:]

def copy(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs)
    ensures forall(i in range(len(xs)), result[i] == xs[i])
    return xs[:]

def window(xs: list[int64], a: int64, b: int64) -> list[int64]:
    requires 0 <= a and a <= b and b <= len(xs)
    ensures len(result) == b - a
    ensures forall(i in range(b - a), result[i] == xs[a + i])
    return xs[a:b]

def changed(xs: list[int64]) -> int64:
    requires len(xs) > 2
    ensures result == xs[1]
    mut ys = xs[1:]
    kept = ys[0]
    ys[0] = kept + 0
    ys[1] = 7
    assert ys[1] == 7
    return ys[0]

def names(xs: list[(str, int64)]) -> int64:
    requires len(xs) > 1
    ensures result == xs[1][1]
    ys = xs[1:]
    return ys[0][1]

def main():
    xs = [1, 2, 3, 4, 5]
    print(mid(xs))
    print(len(tail(xs)))
    print(len(head(xs)))
    print(len(last_two(xs)))
    print(len(copy(xs)))
    print(len(window(xs, 1, 1)))
    print(changed(xs))
    print(names([("a", 1), ("b", 2)]))
"#,
    );
}

#[test]
fn a_slice_outside_the_list_and_a_wrong_claim_about_one_still_fail() {
    assert_open(
        r#"
def short(xs: list[int64]) -> int64:
    requires len(xs) > 1
    ys = xs[1:3]
    return len(ys)

def backwards(xs: list[int64]) -> int64:
    requires len(xs) > 3
    return len(xs[2:1])

def past_the_end(xs: list[int64]) -> int64:
    requires len(xs) > 3
    ys = xs[1:3]
    return ys[2]

def negative(xs: list[int64]) -> int64:
    requires len(xs) > 0
    return len(xs[-2:])

def wrong_element(xs: list[int64]) -> int64:
    requires len(xs) > 3
    ensures result == xs[0]
    ys = xs[1:3]
    return ys[0]

def wrong_length(xs: list[int64]) -> int64:
    requires len(xs) > 3
    ensures result == 3
    return len(xs[1:3])

def main():
    xs = [1, 2, 3, 4, 5]
    print(short(xs))
    print(wrong_element(xs))
    print(wrong_length(xs))
"#,
        &[
            "4 index in range failed",
            "9 index in range failed",
            "14 index in range failed",
            "18 index in range failed",
            "22 ensures failed",
            "28 ensures failed",
        ],
    );
}

#[test]
fn a_stepped_slice_has_its_length() {
    assert_open(
        r#"
def evens(xs: list[int64]) -> int64:
    ensures result >= 0
    ensures result == 3
    return len(xs[::2])

def main():
    print(evens([1, 2, 3, 4, 5]))
"#,
        &["4 ensures failed"],
    );
}

#[test]
fn a_slice_agrees_with_its_model_at_run_time() {
    assert_runs(
        r#"
def check(xs: list[int64], a: int64, b: int64):
    n = len(xs)
    mut low = a
    if a < 0:
        low = a + n
    mut high = b
    if b < 0:
        high = b + n
    if 0 <= low and low <= high and high <= n:
        ys = xs[a:b]
        assert len(ys) == high - low
        for i in range(len(ys)):
            assert ys[i] == xs[low + i]
    if 0 <= low and low <= n:
        rest = xs[a:]
        assert len(rest) == n - low
        for i in range(len(rest)):
            assert rest[i] == xs[low + i]
    if 0 <= high and high <= n:
        first = xs[:b]
        assert len(first) == high
        for i in range(len(first)):
            assert first[i] == xs[i]

def sweep(xs: list[int64]):
    for a in range(-7, 8):
        for b in range(-7, 8):
            check(xs, a, b)

def main():
    sweep([])
    sweep([4])
    sweep([4, 5, 6])
    sweep([9, 8, 7, 6, 5, 4])
"#,
    );
    // Bounds out of order or outside the list stop the program: they are
    // not clamped.
    for slice in ["xs[2:1]", "xs[1:4]", "xs[-4:]", "xs[:-4]", "xs[4:]"] {
        let source = format!("def main():\n    xs = [1, 2, 3]\n    print(len({slice}))\n");
        assert!(crate::run_source(&source).is_err(), "{slice}");
    }
}

#[test]
fn a_sorted_list_is_ordered_and_holds_the_same_elements() {
    assert_proved(
        r#"
def smallest(xs: mut list[int64]) -> int64:
    requires len(xs) > 0
    ensures forall(x in xs, result <= x)
    ensures len(xs) == len(old(xs))
    ensures forall(x in old(xs), result <= x)
    ensures result in old(xs)
    xs.sort()
    return xs[0]

def largest(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures forall(x in xs, result >= x)
    ensures exists(x in xs, x == result)
    ys = sorted(xs, reverse=true)
    return ys[0]

def ordered(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs)
    ensures forall(i in range(len(result)), forall(j in range(i, len(result)), result[i] <= result[j]))
    ensures forall(x in xs, x in result)
    ensures forall(x in result, x in xs)
    return sorted(xs)

def either(xs: mut list[int64], down: bool):
    requires len(xs) > 1
    ensures down or xs[0] <= xs[1]
    ensures not down or xs[0] >= xs[1]
    xs.sort(reverse=down)

def middle(xs: list[int64]) -> int64:
    requires len(xs) == 3
    ensures exists(x in xs, x == result)
    ys = sorted(xs)
    assert ys[0] <= ys[1] and ys[1] <= ys[2]
    return ys[1]

def caller() -> int64:
    ensures result <= 4
    mut xs = [4, 9, 6]
    low = smallest(xs)
    return low

def main():
    mut xs = [3, 1, 2]
    print(smallest(xs))
    print(largest([3, 1, 2]))
    print(len(ordered([3, 1, 2])))
    either(xs, true)
    print(middle([3, 1, 2]))
    print(caller())
"#,
    );
}

#[test]
fn a_wrong_claim_about_a_sorted_list_still_fails() {
    assert_refuted_or_undecided(
        r#"
def descending(xs: mut list[int64]) -> bool:
    requires len(xs) > 1
    ensures result
    xs.sort()
    return xs[0] > xs[1]

def same_place(xs: mut list[int64]) -> bool:
    requires len(xs) > 1
    ensures result
    first = xs[0]
    xs.sort()
    return xs[0] == first

def new_element(xs: list[int64]) -> bool:
    requires len(xs) > 0
    ensures result
    ys = sorted(xs)
    return ys[0] == 7

def past_the_end(xs: list[int64]) -> int64:
    ys = sorted(xs)
    return ys[len(xs)]

def main():
    mut xs = [3, 1, 2]
    print(descending(xs))
    mut ys = [3, 1, 2]
    print(same_place(ys))
    print(new_element([3, 1]))
"#,
        &[
            "4 ensures failed",
            "10 ensures failed",
            "17 ensures failed",
            "23 index in range failed",
        ],
    );
}

#[test]
fn a_sort_the_encoding_cannot_order_keeps_the_elements_and_no_order() {
    // The elements are still those of the list, in an order the encoding
    // does not state.
    assert_proved(
        r#"
def by_key(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs)
    ensures forall(x in result, x in xs)
    return sorted(xs, key=lambda x: x // 2)

def names(xs: mut list[str]):
    requires len(xs) > 0
    ensures len(xs) == len(old(xs))
    ensures xs[0] in old(xs)
    xs.sort()

def main():
    print(len(by_key([3, 1, 2])))
    mut xs = ["b", "a"]
    names(xs)
"#,
    );
    assert_refuted_or_undecided(
        r#"
def by_key(xs: list[int64]) -> bool:
    requires len(xs) > 1
    ensures result
    ys = sorted(xs, key=lambda x: x // 2)
    return ys[0] >= ys[1]

def main():
    print(by_key([3, 1, 2]))
"#,
        &["4 ensures failed"],
    );
}

#[test]
fn scalar_generator_reductions_prove_bounded_prefixes() {
    assert_proved(
        r#"
def squares(n: int64) -> int64:
    requires 0 <= n and n <= 1_000_000
    ensures 0 <= result and result <= n * 1_000_000_000_000
    return sum(i * i for i in range(n) if i % 3 != 0)

def linear(n: int64) -> int64:
    requires n <= 500
    ensures result >= 0
    return sum(2 * i + 5 for i in range(n))

def main():
    print(squares(9))
    print(linear(-1))
"#,
    );
}

#[test]
fn scalar_generator_reductions_check_helper_contracts_in_the_loop() {
    let source = include_str!("../tests/fixtures/run-pass/generator_scalar_helpers.au");
    assert_proved(source);
    for wrong in [
        source.replace("x < 1_000_000", "x < 5"),
        source.replace("result <= n * 1_000_000_000_000", "result == 0"),
        source.replace("return x * x", "return x * x + 1"),
    ] {
        let Some(report) = verify(&wrong) else { return };
        assert!(!report.is_proved(), "{wrong}");
    }
}

#[test]
fn scalar_generator_reductions_refuse_false_or_overflowing_bounds() {
    for source in [
        "def f(n: int64) -> int64:\n    requires 0 <= n and n <= 50\n    ensures result == 0\n    return sum(i * i for i in range(n))\n",
        "def f(n: int64) -> int64:\n    requires 0 <= n and n <= 4_000_000\n    return sum(i * i for i in range(n))\n",
        "def f(n: int64) -> int64:\n    requires n <= 50 or n == 4_000_000\n    return sum(i * i for i in range(n))\n",
        "def f(n: int64) -> int64:\n    requires n <= 50\n    return sum(i * 1_000_000_000_000_000_000 for i in range(n))\n",
    ] {
        let Some(report) = verify(source) else { return };
        assert!(!report.is_proved(), "{source}");
    }
}

#[test]
fn a_reversed_list_holds_the_elements_from_the_end() {
    assert_proved(
        r#"
def backwards(xs: mut list[int64]):
    ensures len(xs) == len(old(xs))
    ensures forall(i in range(len(xs)), xs[i] == old(xs)[len(xs) - 1 - i])
    xs.reverse()

def last(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures result == xs[len(xs) - 1]
    mut ys = xs[:]
    ys.reverse()
    return ys[0]

def twice(xs: list[int64]) -> int64:
    requires len(xs) > 2
    ensures result == xs[2]
    mut ys = xs[:]
    ys.reverse()
    ys.reverse()
    return ys[2]

def main():
    mut xs = [3, 1, 2]
    backwards(xs)
    print(last(xs))
    print(twice(xs))
"#,
    );
    assert_open(
        r#"
def first(xs: list[int64]) -> int64:
    requires len(xs) > 1
    ensures result == xs[0]
    mut ys = xs[:]
    ys.reverse()
    return ys[0]

def past_the_end(xs: list[int64]) -> int64:
    mut ys = xs[:]
    ys.reverse()
    return ys[len(xs)]

def main():
    print(first([3, 1, 2]))
"#,
        &["4 ensures failed", "12 index in range failed"],
    );
}

#[test]
fn sort_and_reverse_agree_with_their_models_at_run_time() {
    assert_runs(
        r#"
def check(xs: list[int64]):
    n = len(xs)
    up = sorted(xs)
    down = sorted(xs, reverse=true)
    assert len(up) == n and len(down) == n
    for i in range(n):
        assert xs[i] in up and up[i] in xs
        assert xs[i] in down and down[i] in xs
        for j in range(i, n):
            assert up[i] <= up[j]
            assert down[i] >= down[j]
    mut back = xs[:]
    back.reverse()
    assert len(back) == n
    for i in range(n):
        assert back[i] == xs[n - 1 - i]
    keyed = sorted(xs, key=lambda x: x // 2)
    assert len(keyed) == n
    for i in range(n):
        assert xs[i] in keyed and keyed[i] in xs

def main():
    check([])
    check([5])
    check([2, 1])
    check([3, 3, 1, 2, 3])
    check([-4, 9, 0, -4, 7, 7, 1])
    mut names = ["b", "c", "a"]
    names.sort()
    assert len(names) == 3 and "a" in names and "b" in names and "c" in names
"#,
    );
}

#[test]
fn a_comprehension_has_one_element_for_each_it_reads() {
    assert_proved(
        r#"
def bumped(xs: list[int64]) -> list[int64]:
    requires forall(x in xs, x < 100)
    ensures len(result) == len(xs)
    return [x + 1 for x in xs]

def lengths(names: list[str]) -> list[int64]:
    ensures len(result) == len(names)
    return [len(name) for name in names]

def squares(n: int64) -> list[int64]:
    requires 0 <= n and n < 1000
    ensures len(result) == n
    return [i * i for i in range(n)]

def positive(xs: list[int64]) -> list[int64]:
    ensures len(result) <= len(xs)
    ensures len(result) >= 0
    return [x for x in xs if x > 0]

def first(xs: list[int64]) -> bool:
    requires len(xs) > 2
    ys = [x > 0 for x in xs]
    return ys[2]

def copied(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs)
    mut ys: list[int64] = []
    for x in xs:
        ys.append(x)
    return ys

def main():
    print(len(bumped([1, 2, 3])))
    print(len(lengths(["a", "bc"])))
    print(len(squares(4)))
    print(len(positive([1, -2, 3])))
    print(first([1, -2, 3]))
    print(len(copied([1, -2, 3])))
"#,
    );
}

#[test]
fn a_wrong_claim_about_a_comprehension_fails() {
    // The comprehension that runs a loop inside a loop is still not
    // modeled.
    assert_refuted_or_undecided(
        r#"
def longer(xs: list[int64]) -> list[bool]:
    ensures len(result) == len(xs) + 1
    return [x > 0 for x in xs]

def all_kept(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs)
    return [x for x in xs if x > 0]

def past_the_end(xs: list[int64]) -> bool:
    ys = [x > 0 for x in xs]
    return ys[len(xs)]

def unknown_length(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ys = [x for x in xs if x > 0]
    return ys[0]

def element(xs: list[int64]) -> bool:
    requires len(xs) > 0
    ensures result
    ys = [x > 0 for x in xs]
    return ys[0]

def pairs(xs: list[int64]) -> list[int64]:
    ensures len(result) == len(xs)
    return [x for x in xs for y in xs]

def main():
    print(len(longer([1])))
    print(len(all_kept([1])))
    print(element([1]))
    print(len(pairs([1])))
"#,
        &[
            "3 ensures failed",
            "3 overflow failed",
            "7 ensures failed",
            "12 index in range failed",
            "17 index in range failed",
            "21 ensures failed",
            "26 ensures unsupported",
        ],
    );
}

#[test]
fn the_least_and_greatest_of_a_list_bound_it_and_are_in_it() {
    assert_proved(
        r#"
def least(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures forall(x in xs, result <= x)
    ensures result in xs
    return min(xs)

def greatest(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures forall(x in xs, result >= x)
    ensures exists(i in range(len(xs)), xs[i] == result)
    return max(xs)

def spread(xs: list[int64]) -> bool:
    requires len(xs) > 0
    ensures result
    return min(xs) <= xs[0] and xs[0] <= max(xs)

def main():
    print(least([3, 1, 2]))
    print(greatest([3, 1, 2]))
    print(spread([3, 1, 2]))
"#,
    );
}

#[test]
fn a_wrong_claim_about_the_least_of_a_list_still_fails() {
    assert_open(
        r#"
def empty(xs: list[int64]) -> int64:
    return min(xs)

def above(xs: list[int64]) -> int64:
    requires len(xs) > 1
    ensures result >= xs[1]
    return min(xs)

def first(xs: list[int64]) -> int64:
    requires len(xs) > 1
    ensures result == xs[0]
    return max(xs)

def strict(xs: list[int64]) -> int64:
    requires len(xs) > 0
    ensures forall(x in xs, result < x)
    return min(xs)

def of_floats(xs: list[float64]) -> float64:
    requires len(xs) > 0
    ensures result <= xs[0]
    return min(xs)

def main():
    print(above([3, 1, 2]))
    print(first([3, 1, 2]))
    print(strict([3, 1, 2]))
"#,
        &[
            "3 built-in failed",
            "7 ensures failed",
            "12 ensures failed",
            "17 ensures failed",
            "22 ensures unsupported",
            "23 built-in unsupported",
        ],
    );
}

#[test]
fn comprehensions_and_reductions_agree_with_their_models_at_run_time() {
    assert_runs(
        r#"
def check(xs: list[int64]):
    n = len(xs)
    assert len([x + 1 for x in xs]) == n
    assert len([x > 0 for x in xs]) == n
    kept = [x for x in xs if x > 0]
    assert 0 <= len(kept) and len(kept) <= n
    if n > 0:
        low = min(xs)
        high = max(xs)
        assert low in xs and high in xs
        for x in xs:
            assert low <= x and x <= high

def main():
    check([])
    check([5])
    check([2, 1])
    check([3, 3, 1, 2, 3])
    check([-4, 9, 0, -4, 7, 7, 1])
"#,
    );
    assert!(
        crate::run_source("def main():\n    xs: list[int64] = []\n    print(min(xs))\n").is_err()
    );
}

#[test]
fn a_short_literal_list_sorts_to_known_elements() {
    assert_proved(
        r#"
def main():
    mut xs = [3, 1, 2]
    xs.sort()
    assert xs[0] == 1 and xs[1] == 2 and xs[2] == 3
    xs.sort(reverse=true)
    assert xs[0] == 3 and xs[2] == 1
    mut one = [7]
    one.sort()
    assert one[0] == 7
    mut none: list[int64] = []
    none.sort()
    assert len(none) == 0
"#,
    );
    assert_open(
        r#"
def main():
    mut xs = [3, 1, 2]
    xs.sort()
    assert xs[0] == 2
"#,
        &["5 assert failed"],
    );
}

#[test]
fn slices_sorts_and_reversals_compose() {
    assert_proved(
        r#"
def least_of_tail(xs: list[int64]) -> int64:
    requires len(xs) > 1
    ensures forall(i in range(1, len(xs)), result <= xs[i])
    return min(xs[1:])

def sorted_tail(xs: list[int64]) -> int64:
    requires len(xs) > 2
    ensures result <= xs[1] and result <= xs[2]
    ys = sorted(xs[1:])
    return ys[0]

def reversed_tail(xs: list[int64]) -> int64:
    requires len(xs) > 2
    ensures result == xs[len(xs) - 1]
    mut ys = xs[1:]
    ys.reverse()
    return ys[0]

def written(xs: list[int64]) -> int64:
    requires len(xs) > 2
    ensures result == xs[len(xs) - 2] + 0
    mut ys = xs[:]
    ys.reverse()
    ys[0] = 5
    assert ys[0] == 5
    return ys[1]

def slice_of_slice(xs: list[int64]) -> int64:
    requires len(xs) > 4
    ensures result == xs[3]
    return xs[1:][1:][1]

def main():
    xs = [5, 3, 4, 1, 2]
    print(least_of_tail(xs))
    print(sorted_tail(xs))
    print(reversed_tail(xs))
    print(written(xs))
    print(slice_of_slice(xs))
"#,
    );
}

#[test]
fn a_list_of_lists_knows_each_row_s_length_and_elements() {
    assert_proved(
        r#"
def cell(grid: list[list[int64]], r: int64, c: int64) -> int64:
    requires 0 <= r and r < len(grid)
    requires forall(row in grid, len(row) > c) and c >= 0
    ensures result == grid[r][c]
    return grid[r][c]

def by_index(grid: list[list[int64]], r: int64, c: int64) -> int64:
    requires 0 <= r and r < len(grid)
    requires forall(i in range(len(grid)), len(grid[i]) > c) and c >= 0
    return grid[r][c]

def width(grid: list[list[int64]]) -> int64:
    requires len(grid) > 0
    ensures result == len(grid[0])
    ensures result >= 0
    row = grid[0]
    return len(row)

def total(grid: list[list[int64]]) -> int64:
    requires forall(row in grid, len(row) == 2)
    requires forall(row in grid, forall(x in row, 0 <= x and x < 10))
    mut count = 0
    for row in grid:
        invariant 0 <= count
        if row[0] + row[1] > 5:
            count = 1
    return count

def build() -> int64:
    ensures result == 4
    grid = [[1, 2], [3, 4]]
    assert len(grid) == 2 and len(grid[1]) == 2
    return grid[1][1]

def grow(grid: mut list[list[int64]]):
    ensures len(grid) == len(old(grid)) + 1
    ensures len(grid[len(grid) - 1]) == 3
    ensures grid[len(grid) - 1][2] == 9
    grid.append([7, 8, 9])

def pick(grid: list[list[int64]], flag: bool) -> int64:
    requires len(grid) > 1
    requires len(grid[0]) > 0 and len(grid[1]) > 0
    mut rows = grid[:]
    if flag:
        rows[0] = [5]
    assert len(rows[0]) > 0
    return rows[0][0]

def tail(grid: list[list[int64]]) -> int64:
    requires len(grid) > 2 and len(grid[2]) > 0
    ensures result == grid[2][0]
    rest = grid[1:]
    mut back = grid[:]
    back.reverse()
    assert len(back[len(grid) - 3]) > 0
    return rest[1][0]

def names(table: list[list[str]]) -> int64:
    requires len(table) > 0 and len(table[0]) > 0
    ensures result == len(table[0][0])
    return len(table[0][0])

def main():
    grid = [[1, 2], [3, 4], [5, 6]]
    print(cell(grid, 1, 1))
    print(by_index(grid, 1, 1))
    print(width(grid))
    print(total(grid))
    print(build())
    mut more = [[1, 2], [3, 4]]
    grow(more)
    print(pick(grid, true))
    print(tail(grid))
    print(names([["a"]]))
"#,
    );
}

#[test]
fn a_wrong_claim_about_a_list_of_lists_still_fails() {
    assert_open(
        r#"
def cell(grid: list[list[int64]], r: int64, c: int64) -> int64:
    requires 0 <= r and r < len(grid)
    requires c >= 0
    return grid[r][c]

def other_row(grid: list[list[int64]], c: int64) -> int64:
    requires len(grid) > 1
    requires 0 <= c and c < len(grid[0])
    return grid[1][c]

def same(grid: list[list[int64]]) -> bool:
    requires len(grid) > 1 and len(grid[0]) > 0 and len(grid[1]) > 0
    ensures result
    return grid[0][0] == grid[1][0]

def build() -> int64:
    ensures result == 3
    grid = [[1, 2], [3, 4]]
    return grid[1][1]

def past_the_row() -> int64:
    grid = [[1, 2], [3]]
    return grid[1][1]

def main():
    print(build())
"#,
        &[
            "5 index in range failed",
            "10 index in range failed",
            "14 ensures failed",
            "18 ensures failed",
            "24 index in range failed",
        ],
    );
}

#[test]
fn lists_of_lists_agree_with_their_model_at_run_time() {
    assert_runs(
        r#"
def main():
    mut grid = [[1, 2], [3], [4, 5, 6]]
    assert len(grid) == 3 and len(grid[0]) == 2 and len(grid[1]) == 1
    grid[2][1] = 9
    assert grid[2][1] == 9 and grid[2][0] == 4 and grid[0][1] == 2
    grid.append([7])
    assert len(grid) == 4 and grid[3][0] == 7
    rest = grid[1:]
    assert len(rest) == 3 and len(rest[1]) == 3 and rest[1][1] == 9
    mut back = grid[:]
    back.reverse()
    assert back[0][0] == 7 and len(back[3]) == 2
    back[0] = [0, 0]
    assert len(grid[3]) == 1 and len(back[0]) == 2
"#,
    );
}

#[test]
fn a_write_inside_a_row_reaches_the_row() {
    // A write through a borrow of a row puts the changed row back.
    assert_proved(
        r#"
def set_cell(grid: mut list[list[int64]], r: int64, c: int64):
    requires 0 <= r and r < len(grid)
    requires 0 <= c and c < len(grid[r])
    ensures len(grid) == len(old(grid))
    ensures grid[r][c] == 7
    grid[r][c] = 7

def main():
    mut cells = [[1, 2], [3, 4]]
    set_cell(cells, 1, 1)
"#,
    );
    assert_open(
        r#"
def set_cell(grid: mut list[list[int64]], r: int64, c: int64):
    requires 0 <= r and r < len(grid)
    requires 0 <= c and c < len(grid[r])
    ensures grid[r][c] == 8
    grid[r][c] = 7

def main():
    mut cells = [[1, 2], [3, 4]]
    set_cell(cells, 1, 1)
"#,
        &["5 ensures failed"],
    );
}

#[test]
fn membership_in_a_short_literal_list_is_decided() {
    assert_proved(
        r#"
def main():
    xs = [4, 5, 6]
    assert 5 in xs
    assert 7 not in xs
    empty: list[int64] = []
    assert 1 not in empty
"#,
    );
}

#[test]
fn enumerate_zip_and_reversed_give_the_loop_its_elements() {
    assert_proved(
        r#"
def numbered(xs: list[int64]) -> int64:
    mut last = 0
    for i, x in enumerate(xs):
        assert 0 <= i and i < len(xs)
        assert x == xs[i]
        last = i
    return last

def paired(xs: list[int64], ys: list[int64]) -> int64:
    requires forall(x in xs, x > 0) and forall(y in ys, y < 0)
    mut seen = 0
    for x, y in zip(xs, ys):
        assert x > 0 and y < 0
        seen = 1
    return seen

def backwards(xs: list[int64]) -> int64:
    requires forall(x in xs, x > 0)
    mut seen = 0
    for x in reversed(xs):
        assert x > 0
        seen = 1
    return seen

def main():
    print(numbered([1, 2]))
    print(paired([1, 2], [-3]))
    print(backwards([1, 2]))
"#,
    );
    assert_open(
        r#"
def numbered(xs: list[int64]) -> int64:
    mut last = 0
    for i, x in enumerate(xs):
        assert i + 1 < len(xs)
        last = i
    return last

def paired(xs: list[int64], ys: list[int64]) -> int64:
    requires forall(x in xs, x > 0)
    mut seen = 0
    for x, y in zip(xs, ys):
        assert y > 0
        seen = 1
    return seen

def backwards(xs: list[int64]) -> int64:
    requires len(xs) > 0
    mut seen = 0
    for x in reversed(xs):
        assert x == xs[0]
        seen = 1
    return seen

def main():
    print(numbered([1]))
"#,
        &["5 assert failed", "13 assert failed", "21 assert failed"],
    );
}

#[test]
fn a_check_that_does_not_read_a_sorted_list_is_decided_without_its_facts() {
    // The facts of a sort and of a search are quantified. A wrong claim
    // about something else is refuted, not left undecided, and a claim
    // about the sorted list still sees them.
    assert_open(
        "def after(xs: list[int], k: int, n: int) -> int:\n    requires n < 100\n    ensures result == n\n    ys = sorted(xs)\n    found = k in xs\n    return n + 1\n\ndef main():\n    print(after([3, 1], 1, 2))\n",
        &["3 ensures failed"],
    );
    assert_proved(
        "def second(xs: list[int]) -> int:\n    requires len(xs) > 1\n    ensures exists(x in xs, x == result)\n    ys = sorted(xs)\n    assert ys[0] <= ys[1]\n    return ys[1]\n\ndef main():\n    print(second([3, 1]))\n",
    );
}

#[test]
fn extended_and_repeated_lists_keep_their_elements() {
    assert_proved(
        r#"
def joined(first: list[int64], added: list[int64]) -> list[int64]:
    requires len(first) == 2 and len(added) == 3
    ensures len(result) == 7
    ensures result[1] == first[1] and result[4] == added[2] and result[6] == 9
    mut all = first + added
    all.extend([8, 9])
    return all

def zeros(count: int64) -> list[int64]:
    requires 0 <= count and count <= 1000
    ensures len(result) == count
    ensures all([value == 7 for value in result])
    return [7] * count

def tally(values: list[int64]) -> int64:
    ensures result >= 0
    mut counts = [0] * 16
    for i in range(len(values)):
        invariant len(counts) == 16
        invariant all([0 <= n and n <= i for n in counts])
        counts[values[i] & 15] += 1
    return counts[3]

def main():
    print(joined([1, 2], [3, 4, 5]))
    print(zeros(3))
    print(tally([3, 19, 4]))
"#,
    );
}

#[test]
fn extended_and_repeated_lists_prove_no_more_than_they_hold() {
    assert_open(
        r#"
def joined(first: list[int64], added: list[int64]) -> int64:
    requires len(first) == 2 and len(added) == 3
    ensures result == added[2]
    mut all = first + added
    return all[2]

def repeated(count: int64) -> int64:
    requires count <= 10
    return ([7] * count)[0]

def past(first: list[int64]) -> int64:
    mut all = first + [2]
    all.extend([1])
    return all[2]

def main():
    pass
"#,
        &[
            "4 ensures failed",
            "10 index in range failed",
            "15 index in range failed",
        ],
    );
}

#[test]
fn contracts_and_bodies_read_module_constants() {
    assert_proved(
        r#"
LIMIT = 16
STRICT = true
SIZES: list[int64] = [3, 4, 5]

def size(kind: int64) -> int64:
    requires 0 <= kind and kind < 3 and STRICT
    ensures 3 <= result and result < LIMIT
    return SIZES[kind]

def main():
    print(size(2))
"#,
    );
    assert_open(
        r#"
LIMIT = 4
SIZES: list[int64] = [3, 4, 5]

def size(kind: int64) -> int64:
    requires 0 <= kind and kind < 3
    ensures result <= LIMIT
    return SIZES[kind]

def past() -> int64:
    kind = 3
    return SIZES[kind]

def main():
    pass
"#,
        &["7 ensures failed", "12 index in range failed"],
    );
}

#[test]
fn a_name_that_hides_a_constant_is_not_read_as_it() {
    // `LIMIT` in the second contract is the parameter, not 4.
    assert_open(
        r#"
LIMIT = 4

def below(value: int64, LIMIT: int64) -> int64:
    requires value < LIMIT
    ensures result < 4
    return value

def main():
    print(below(9, 10) if false else 0)
"#,
        &["6 ensures failed"],
    );
}

#[test]
fn a_sort_through_a_comparator_keeps_the_length_and_the_elements() {
    // What is left are the index and overflow checks of the sort's own
    // loops, which the program keeps and the report shows.
    let source = r#"
class Entry:
    score: int64
    name: str

class Rank:
    n: int64

impl Ord[Rank] for Rank:
    def lt(self, other: Rank) -> bool:
        return self.n < other.n

    def le(self, other: Rank) -> bool:
        return self.n <= other.n

    def gt(self, other: Rank) -> bool:
        return self.n > other.n

    def ge(self, other: Rank) -> bool:
        return self.n >= other.n

def ordered(count: int64) -> list[int64]:
    ensures len(result) == 2
    mut found: list[int64] = [count, 3]
    found.sort(compare=lambda left, right: 1 if left < right else -1)
    return found

def entries(xs: mut list[Entry]):
    ensures len(xs) == len(old(xs))
    xs.sort(compare=lambda a, b: a.score - b.score if a.score > -100 and a.score < 100 and b.score > -100 and b.score < 100 else 0, reverse=true)

def ranks(xs: mut list[Rank]) -> int64:
    requires len(xs) > 0
    ensures len(xs) == len(old(xs))
    xs.sort()
    return xs[0].n

def positive(xs: mut list[int64]) -> int64:
    requires len(xs) > 0 and forall(x in xs, x > 0)
    ensures result > 0
    xs.sort(compare=lambda left, right: 1 if left < right else -1)
    return xs[len(xs) - 1]

def main() -> int32:
    print(ordered(2)[0])
    mut es = [Entry(score=1, name="a"), Entry(score=5, name="b")]
    entries(es)
    print(es[0].name)
    mut rs = [Rank(n=4), Rank(n=2), Rank(n=3)]
    print(ranks(rs))
    mut xs = [3, 1, 2]
    print(positive(xs))
    return 0
"#;
    let Some(report) = verify(source) else {
        return;
    };
    let sorts: Vec<String> = (1..)
        .zip(source.lines())
        .filter(|(_, line)| line.contains("sort("))
        .flat_map(|(line, _)| {
            ["overflow", "index in range"].map(|kind| format!("{line} {kind} failed"))
        })
        .collect();
    assert_eq!(open_checks(&report), sorts, "{report:#?}");
    crate::run_source(source).expect("a proved program runs without a failed check");
}

#[test]
fn a_sort_through_a_comparator_proves_no_more_than_that() {
    assert_open(
        r#"
def order(xs: mut list[int64]):
    requires len(xs) > 1
    xs.sort(compare=lambda left, right: 1 if left < right else -1)
    assert xs[0] >= xs[1]

def longer(xs: mut list[int64]):
    ensures len(xs) > len(old(xs))
    xs.sort(compare=lambda left, right: 1 if left < right else -1)

def after(xs: mut list[int64], i: int64) -> int64:
    xs.sort(compare=lambda left, right: 1 if left < right else -1)
    return xs[i] + 1

def narrow(a: int64, b: int64) -> int64:
    requires a > 0
    return a - b if b > 0 else 0

def picky(xs: mut list[int64]):
    xs.sort(compare=narrow)

def main() -> int32:
    return 0
"#,
        &[
            "4 overflow failed",
            "4 index in range failed",
            "5 assert unsupported",
            "8 ensures failed",
            "9 overflow failed",
            "9 index in range failed",
            "12 overflow failed",
            "12 index in range failed",
            "13 overflow unsupported",
            "13 index in range failed",
            "20 requires unsupported",
            "20 overflow failed",
            "20 index in range failed",
        ],
    );
}

// ----- `pop` at a position -----------------------------------------------

#[test]
fn a_pop_at_a_position_moves_the_later_elements_down() {
    let source = r#"
class Point:
    x: int64

def take(xs: mut list[int64], i: int64) -> int64:
    requires len(xs) > 3 and 0 <= i and i < len(xs)
    ensures result == old(xs)[i]
    ensures len(xs) == len(old(xs)) - 1
    ensures all([xs[k] == old(xs)[k] for k in range(0, i)])
    ensures all([xs[k] == old(xs)[k + 1] for k in range(i, len(xs))])
    return xs.pop(i)

def main():
    mut a = [1, 2, 3, 4]
    x = a.pop(0)
    assert x == 1 and a[0] == 2 and a[2] == 4 and len(a) == 3
    y = a.pop(-1)
    assert y == 4 and a[1] == 3 and len(a) == 2
    z = a.pop(-2)
    assert z == 2 and a[0] == 3 and len(a) == 1
    mut b = [1, 2, 3, 4]
    b.pop(1)
    b.append(9)
    b[0] = 7
    assert b[0] == 7 and b[1] == 3 and b[2] == 4 and b[3] == 9
    mut rows = [[1, 2], [3], [4, 5, 6]]
    rows.pop(0)
    assert len(rows[1]) == 3 and rows[1][2] == 6
    mut points = [Point(x=1), Point(x=2), Point(x=3)]
    points.pop(1)
    assert points[1].x == 3
    mut c = [5, 6, 7, 8]
    print(take(c, 2))
"#;
    assert_proved(source);
    assert_runs(source);
}

#[test]
fn a_pop_at_a_position_does_not_take_the_last_element() {
    for (pop, claim) in [
        ("xs.pop(0)", "xs[0] == 1"),
        ("xs.pop(0)", "xs[2] == 3"),
        ("xs.pop(1)", "xs[1] == 2"),
        ("xs.pop(-2)", "xs[2] == 3"),
        ("x = xs.pop(0)", "x == 4"),
    ] {
        assert_refuted_or_undecided(
            &format!("def main():\n    mut xs = [1, 2, 3, 4]\n    {pop}\n    assert {claim}\n"),
            &["4 assert failed"],
        );
    }
}

#[test]
fn a_pop_outside_the_list_is_open() {
    let Some(report) = verify(
        "def take(xs: mut list[int64], i: int64) -> int64:\n    requires len(xs) > 0\n    return xs.pop(i)\n",
    ) else {
        return;
    };
    assert_eq!(open_checks(&report).len(), 1, "{report:#?}");
}

/// The run stops unless an index the verifier knows nothing of is in the
/// list, so the check stays open and the list is one shorter after it.
#[test]
fn a_pop_at_an_unknown_index_is_open_and_takes_one_element() {
    for index in ["pick()", "max([n, 1])"] {
        let Some(report) = verify(&format!(
            "def take(xs: mut list[int64], n: int64, pick: def() -> int64) -> int64:
    requires len(xs) == 3
    x = xs.pop({index})
    assert len(xs) == 2
    return x
"
        )) else {
            return;
        };
        let open = open_checks(&report);
        assert!(
            !open.is_empty() && open.iter().all(|check| check.starts_with("3 ")),
            "{report:#?}"
        );
    }
}
