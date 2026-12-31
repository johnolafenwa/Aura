use crate::lower_source_to_mir;
use crate::mir::MirFunction;
use crate::runtime_ops::ScalarElement;
use crate::sema::Type;

use super::super::list_snapshots::list_snapshot_regions;
use super::{range_proof, RangeBound, RangeGuard, RangeProof};

const SOURCE: &str = r#"
from simd import F64x4

def saxpy(a: float64, xs: list[float64], ys: mut list[float64]):
    for i in range(len(xs)):
        y = ys[i]
        ys[i] = a * xs[i] + y

def scale(xs: mut list[float64], factor: float64):
    for i in range(len(xs)):
        xs[i] *= factor

def stencil(xs: list[float64], out: mut list[float64], n: int64):
    for i in range(1, n - 1):
        out[i] = xs[i - 1] + xs[i + 1]

def counted(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i]
        i += 2
    return total

def after_advance(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        i += 1
        total += xs[i]
    return total

def literal_bound(xs: list[int64]) -> int64:
    mut total: int64 = 0
    for i in range(8):
        total += xs[i]
    return total

def nested(xs: list[float64], rounds: int64) -> float64:
    mut total = 0.0
    for round in range(rounds):
        for j in range(len(xs)):
            total += xs[j]
    return total

def backwards(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = n - 1
    while 0 < i:
        total += xs[i]
        i -= 1
    return total

def moving_bound(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut limit: int64 = n
    mut i: int64 = 0
    while i < limit:
        total += xs[i]
        i += 1
        limit -= 1
    return total

def unrelated(xs: list[int64], n: int64, at: int64) -> int64:
    mut total: int64 = 0
    for i in range(n):
        total += xs[at]
    return total

def reset_from_local(xs: list[int64], n: int64, back: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i]
        i += 1
        if total > 100:
            i = back
    return total

def two_tests(xs: list[int64], n: int64, m: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i]
        i += 1000
        if i < m:
            i += 5
    return total

def stepped(xs: list[int64]) -> int64:
    mut total: int64 = 0
    for i in range(0, len(xs) - 1, 2):
        total += xs[i] + xs[i + 1]
    return total

def lanes(xs: list[float64]) -> float64:
    mut acc = F64x4.splat(0.0)
    for i in range(0, len(xs) - 3, 4):
        acc = acc + F64x4.load(xs, i)
    return acc.sum()

def pairs(xs: mut list[float64], ms: list[float64]):
    for i in range(5):
        for j in range(i + 1, 5):
            xs[i] -= ms[j]
            xs[j] += ms[i]

def pairs_before(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    for i in range(n):
        for j in range(i - 1, 4):
            total += xs[j]
    return total

def pairs_from(xs: list[int64], n: int64, start: int64) -> int64:
    mut total: int64 = 0
    for i in range(n):
        for j in range(start, n):
            total += xs[j]
    return total

def chained(xs: list[int64]) -> int64:
    mut total: int64 = 0
    for i in range(6):
        for j in range(i + 1, 7):
            for k in range(j + 1, 8):
                total += xs[k]
    return total

def deep(xs: list[int64]) -> int64:
    mut total: int64 = 0
    for a in range(2):
        for b in range(a + 1, 3):
            for c in range(b + 1, 4):
                for d in range(c + 1, 5):
                    for e in range(d + 1, 6):
                        for f in range(e + 1, 7):
                            total += xs[f] + xs[b]
    return total

def main():
    mut ys = [1.0, 2.0, 3.0]
    xs = [0.5, 0.25, 0.125]
    saxpy(2.0, xs, ys)
    scale(ys, 3.0)
    mut out = [0.0, 0.0, 0.0]
    stencil(xs, out, 3)
    ints: list[int64] = [1, 2, 3, 4, 5, 6, 7, 8, 9]
    print(ys)
    print(out)
    print(counted(ints, 9))
    print(after_advance(ints, 8))
    print(literal_bound(ints))
    print(nested(xs, 2))
    print(backwards(ints, 9))
    print(moving_bound(ints, 9))
    print(unrelated(ints, 3, 2))
    print(reset_from_local(ints, 9, 9))
    print(two_tests(ints, 9, 2000))
    print(stepped(ints))
    mut ps = [1.0, 2.0, 3.0, 4.0, 5.0]
    pairs(ps, [0.5, 0.25, 0.125, 2.0, 4.0])
    print(ps)
    print(pairs_before(ints, 3))
    print(pairs_from(ints, 3, 1))
    print(chained(ints))
    print(deep(ints))
"#;

fn function(name: &str) -> MirFunction {
    lower_source_to_mir(SOURCE)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
}

/// The proof for each list of `name` that has a loop, by list.
fn proofs(name: &str) -> Vec<(String, Option<RangeProof>)> {
    proofs_of(function(name))
}

fn proofs_of(function: MirFunction) -> Vec<(String, Option<RangeProof>)> {
    let is_index = |place: &str| {
        let int64 = Type::named("int64");
        function
            .local_types
            .iter()
            .any(|local| local.name == place && local.ty == int64)
            || function
                .params
                .iter()
                .any(|param| param.name == place && param.ty == int64)
    };
    let mut found = list_snapshot_regions(&function, |_| true, |_| false)
        .into_iter()
        .map(|region| {
            let proof = range_proof(&function, &region, is_index);
            (region.list, proof)
        })
        .collect::<Vec<_>>();
    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

fn proof(name: &str, list: &str) -> RangeProof {
    proofs(name)
        .into_iter()
        .find(|(found, _)| found == list)
        .and_then(|(_, proof)| proof)
        .unwrap_or_else(|| panic!("`{list}` in `{name}` should have a range proof"))
}

fn at_least(guards: &[RangeGuard]) -> Vec<i64> {
    let mut found = guards
        .iter()
        .filter_map(|guard| match guard {
            RangeGuard::AtLeast { least, .. } => Some(*least),
            _ => None,
        })
        .collect::<Vec<_>>();
    found.sort_unstable();
    found
}

fn within(guards: &[RangeGuard]) -> Vec<i64> {
    let mut found = guards
        .iter()
        .filter_map(|guard| match guard {
            RangeGuard::Within { distance, .. } => Some(*distance),
            _ => None,
        })
        .collect::<Vec<_>>();
    found.sort_unstable();
    found
}

#[test]
fn a_range_loop_covers_reads_and_writes_at_its_counter() {
    let xs = proof("saxpy", "xs");
    assert_eq!(xs.element, ScalarElement::Float64);
    assert_eq!(xs.covered.len(), 1, "{xs:?}");
    assert_eq!(
        (at_least(&xs.guards), within(&xs.guards)),
        (vec![0], vec![0])
    );
    // The read and the write of `ys[i]`.
    let ys = proof("saxpy", "ys");
    assert_eq!(ys.covered.len(), 2, "{ys:?}");
    assert_eq!(ys.guards, xs.guards);

    // A compound assignment reads and writes the element.
    let scaled = proof("scale", "xs");
    assert_eq!(scaled.covered.len(), 2, "{scaled:?}");
}

#[test]
fn an_access_beside_the_counter_guards_its_distance() {
    let xs = proof("stencil", "xs");
    assert_eq!(xs.covered.len(), 2, "{xs:?}");
    // `xs[i - 1]` needs the counter to start at 1, which covers what
    // `xs[i + 1]` needs of it, and `xs[i + 1]` needs the bound to stop one
    // short of the length.
    assert_eq!(at_least(&xs.guards), vec![1]);
    assert_eq!(within(&xs.guards), vec![1]);
    let out = proof("stencil", "out");
    assert_eq!(
        (at_least(&out.guards), within(&out.guards)),
        (vec![0], vec![0])
    );
}

#[test]
fn a_while_loop_covers_accesses_before_and_after_its_advance() {
    let xs = proof("counted", "xs");
    assert_eq!(xs.covered.len(), 1);
    assert_eq!(
        (at_least(&xs.guards), within_steps(&xs.guards)),
        (vec![0], vec![(2, 0)])
    );
    assert!(xs.guards.iter().any(|guard| matches!(
        guard,
        RangeGuard::WithinSteps { bound: RangeBound::Place(place), counter, .. }
            if place == "n" && counter == "i"
    )));

    // After `i += 1` the index is one past the counter the branch proved.
    let later = proof("after_advance", "xs");
    assert_eq!(
        (at_least(&later.guards), within(&later.guards)),
        (vec![-1], vec![1])
    );
}

#[test]
fn a_constant_bound_is_guarded_against_the_length() {
    let xs = proof("literal_bound", "xs");
    assert_eq!(xs.covered.len(), 1);
    assert!(xs.guards.iter().any(|guard| matches!(
        guard,
        RangeGuard::Within {
            bound: RangeBound::Int(8) | RangeBound::Place(_),
            distance: 0
        }
    )));
}

#[test]
fn an_inner_loop_over_the_lists_own_length_is_covered_in_the_outer_loop() {
    let xs = proof("nested", "xs");
    assert_eq!(xs.covered.len(), 1, "{xs:?}");
    // The inner counter starts at a constant and its bound is a length
    // of the list, so only what they hold at the entry is guarded.
    assert!(within(&xs.guards).iter().all(|distance| *distance == 0));
    assert_eq!(at_least(&xs.guards), vec![0]);
}

#[test]
fn loops_without_a_steady_counter_and_bound_have_no_proof() {
    for name in ["backwards", "moving_bound", "unrelated", "reset_from_local"] {
        let found = proofs(name);
        assert!(!found.is_empty(), "`{name}` should have a loop over a list");
        assert!(
            found.iter().all(|(_, proof)| proof.is_none()),
            "`{name}` should have no range proof: {found:?}"
        );
    }
}

#[test]
fn loops_with_range_proofs_compile_with_and_without_optimization() {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    crate::native_backend::without_optimization(|| super::super::emit_host_object(&module))
        .expect("the loops should compile unoptimized");
    super::super::emit_host_object(&module).expect("the loops should compile");
}

#[test]
fn sums_of_a_place_in_range_and_a_constant_are_exact() {
    // `i += 2`.
    let counted = proof("counted", "xs");
    assert_eq!(counted.exact.len(), 1, "{counted:?}");
    // `i += 1`, whose result is still within reach of the counter.
    let later = proof("after_advance", "xs");
    assert_eq!(later.exact.len(), 1, "{later:?}");
    // `i - 1` and `i + 1`, beside whatever advances the counter.
    let stencil = proof("stencil", "xs");
    assert!(stencil.exact.len() >= 2, "{stencil:?}");
    for (label, position) in &stencil.exact {
        let function = function("stencil");
        let block = function
            .blocks
            .iter()
            .find(|block| block.label == *label)
            .expect("an exact sum is in a block of the function");
        assert!(matches!(
            &block.instructions[*position],
            crate::mir::Instruction::Assign {
                value: crate::mir::Rvalue::Binary {
                    trap: crate::mir::ArithmeticTrap::Overflow,
                    ..
                },
                ..
            }
        ));
    }
}

#[test]
fn a_sum_is_exact_only_below_a_bound_the_guards_hold() {
    // `i += 1000` follows the test against `n`, which the access at `i`
    // holds below the length. `i += 5` follows a test against `m`, which
    // nothing bounds, so it keeps its overflow check.
    let xs = proof("two_tests", "xs");
    assert_eq!(xs.covered.len(), 1, "{xs:?}");
    assert_eq!(xs.exact.len(), 1, "{xs:?}");
}

#[test]
fn a_stepped_range_loop_covers_its_accesses_and_its_advance() {
    let xs = proof("stepped", "xs");
    assert_eq!(xs.covered.len(), 2, "{xs:?}");
    // The first iteration reads at the counter's first value and one past
    // it. Every later one follows the test against the last value, two
    // below `stop`, and an advance by 2.
    assert_eq!(at_least(&xs.guards), vec![0]);
    assert_eq!(within(&xs.guards), vec![2]);
    assert_eq!(within_steps(&xs.guards), vec![(2, 3)]);
    // The index sum `i + 1` and the advance by 2 where the iteration ends.
    assert_eq!(xs.exact.len(), 2, "{xs:?}");
}

/// The greatest distance a guard asks for at the last value a counter
/// reaches in steps, with the step.
fn within_steps(guards: &[RangeGuard]) -> Vec<(i64, i64)> {
    guards
        .iter()
        .filter_map(|guard| match guard {
            RangeGuard::WithinSteps { step, distance, .. } => Some((*step, *distance)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_counter_that_advances_in_steps_is_guarded_at_the_last_one_it_reaches() {
    let source = "\
def loads(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i] + xs[i + 7]
        i += 8
    return total

def sixes(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i + 1]
        i += 6
    return total

def threes(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i + 2]
        i += 3
    return total

def restarts(xs: list[int64], n: int64) -> int64:
    mut total: int64 = 0
    mut i: int64 = 0
    while i < n:
        total += xs[i + 1]
        i += 2
        if total > 100:
            i = 1
    return total

def main():
    xs: list[int64] = [1, 2, 3, 4, 5, 6, 7, 8]
    print(loads(xs, 8) + sixes(xs, 6) + threes(xs, 6) + restarts(xs, 6))
";
    let guards = |name: &str| {
        let function = lower_source_to_mir(source)
            .expect("the source should lower")
            .functions
            .into_iter()
            .find(|function| function.name == name)
            .expect("the function should exist");
        let proof = proofs_of(function)
            .into_iter()
            .find(|(list, _)| list == "xs")
            .and_then(|(_, proof)| proof)
            .expect("the loop should prove its accesses");
        (within(&proof.guards), within_steps(&proof.guards))
    };
    // `xs[i + 7]` is inside a list of `n` when `n` is a multiple of 8.
    assert_eq!(guards("loads"), (vec![], vec![(8, 7)]));
    // Steps of 6 reach only even values from an even one.
    assert_eq!(guards("sixes"), (vec![], vec![(2, 1)]));
    // A step of an odd number, or a counter that starts again elsewhere,
    // may reach every value below the bound.
    assert_eq!(guards("threes"), (vec![2], vec![]));
    assert_eq!(guards("restarts"), (vec![1], vec![]));
}

#[test]
fn a_lane_load_asks_for_one_guard_of_each_kind() {
    let xs = proof("lanes", "xs");
    assert_eq!(xs.covered.len(), 4, "{xs:?}");
    // Four lanes need the counter at least 0 once, and the furthest lane
    // inside the list from the entry and from the advance.
    assert_eq!(at_least(&xs.guards), vec![0]);
    assert_eq!(within(&xs.guards), vec![4]);
    assert_eq!(within_steps(&xs.guards), vec![(4, 7)]);
}

#[test]
fn an_inner_loop_that_starts_beside_the_outer_counter_is_covered() {
    // `xs[i]` and `xs[j]`, each read and written. The inner counter starts
    // at `i + 1` and stops at a constant the outer loop sets on each round.
    let xs = proof("pairs", "xs");
    assert_eq!(xs.covered.len(), 4, "{xs:?}");
    assert!(at_least(&xs.guards).iter().all(|least| *least == 0));
    assert!(within(&xs.guards).iter().all(|distance| *distance == 0));
    assert!(xs.guards.iter().any(|guard| matches!(
        guard,
        RangeGuard::Within {
            bound: RangeBound::Int(5),
            distance: 0
        }
    )));
    let ms = proof("pairs", "ms");
    assert_eq!(ms.covered.len(), 2, "{ms:?}");

    // Three deep: `k` starts beside `j`, which starts beside `i`.
    let chained = proof("chained", "xs");
    assert_eq!(chained.covered.len(), 1, "{chained:?}");
    assert!(at_least(&chained.guards).iter().all(|least| *least <= 0));
}

#[test]
fn an_inner_start_below_the_outer_counter_guards_the_outer_counter() {
    // `j` starts at `i - 1`, so `xs[j]` needs `i` to start at 1 or more.
    let xs = proof("pairs_before", "xs");
    assert_eq!(xs.covered.len(), 1, "{xs:?}");
    assert_eq!(at_least(&xs.guards), vec![0, 1]);
    assert!(xs.guards.iter().any(|guard| matches!(
        guard,
        RangeGuard::Within {
            bound: RangeBound::Int(4),
            distance: 0
        }
    )));
}

#[test]
fn a_start_is_followed_through_a_few_counters_only() {
    // `b` rests on `a`. `f` rests on five counters, which is more than a
    // lower bound is followed through, so `xs[f]` keeps its check.
    let xs = proof("deep", "xs");
    assert_eq!(xs.covered.len(), 1, "{xs:?}");
}

#[test]
fn an_inner_start_nothing_bounds_is_not_a_counter() {
    let found = proofs("pairs_from");
    assert!(!found.is_empty());
    assert!(found.iter().all(|(_, proof)| proof.is_none()), "{found:?}");
}

/// What decides whether the loop of `list` in `name` is unrolled (see
/// `few_passes`), by the entry of the loop.
fn unrolled(source: &str, name: &str, list: &str) -> Option<Vec<String>> {
    let function = lower_source_to_mir(source)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    let int64 = Type::named("int64");
    let is_index = |place: &str| {
        function
            .local_types
            .iter()
            .any(|local| local.name == place && local.ty == int64)
            || function
                .params
                .iter()
                .any(|param| param.name == place && param.ty == int64)
    };
    let region = list_snapshot_regions(&function, |_| true, |_| false)
        .into_iter()
        .find(|region| region.list == list)
        .expect("the list should have a loop");
    let proof = range_proof(&function, &region, is_index)?;
    super::super::list_snapshots::few_passes(&function, &region, &proof)
}

const SHORT_LOOPS: &str = r#"
def to_five(xs: mut list[int64]):
    mut i: int64 = 0
    while i < 5:
        xs[i] += 1
        i += 1

def to_nine(xs: mut list[int64]):
    mut i: int64 = 0
    while i < 9:
        xs[i] += 1
        i += 1

def main():
    mut xs = [1, 2, 3, 4, 5, 6, 7, 8, 9]
    to_five(xs)
    to_nine(xs)
    print(xs)
"#;

#[test]
fn a_proof_lists_the_counters_that_only_step_up_to_a_fixed_bound() {
    // The outer counter of `pairs`. The inner one starts beside it and
    // stops at a bound the outer loop sets, so it is not listed.
    let xs = proof("pairs", "xs");
    assert_eq!(xs.counted.len(), 1, "{xs:?}");
    assert_eq!(xs.counted[0].header, "pairs_for_iter_0");
    assert_eq!(xs.counted[0].done, "pairs_for_end_2");
    assert!(
        matches!(xs.counted[0].bound, RangeBound::Place(_)),
        "{xs:?}"
    );
    // Both tests of `two_tests` bound the counter.
    let both = proof("two_tests", "xs");
    let bounds = both
        .counted
        .iter()
        .map(|counted| (counted.counter.as_str(), &counted.bound))
        .collect::<Vec<_>>();
    assert_eq!(
        bounds,
        vec![
            ("i", &RangeBound::Place("n".to_string())),
            ("i", &RangeBound::Place("m".to_string()))
        ]
    );
    // Three deep, only the outermost counter starts from a constant.
    let chained = proof("chained", "xs");
    assert_eq!(chained.counted.len(), 1, "{chained:?}");
    assert_eq!(chained.counted[0].header, "chained_for_iter_0");
}

#[test]
fn a_small_loop_entered_at_a_counters_test_may_be_unrolled() {
    // The loop's entry tests the outer counter against the stop of its
    // `range`, and both must be small constants there.
    let found = unrolled(SOURCE, "pairs", "xs").expect("`pairs` counts its outer loop");
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(unrolled(SOURCE, "pairs", "ms"), Some(found));
    // A bound that is a parameter is asked for too, and is no constant
    // when the loop is entered.
    let asked = Some(vec!["n".to_string(), "i".to_string()]);
    assert_eq!(unrolled(SOURCE, "counted", "xs"), asked);
    // A literal bound asks for the counter alone, up to eight passes.
    assert_eq!(
        unrolled(SHORT_LOOPS, "to_five", "xs"),
        Some(vec!["i".to_string()])
    );
    assert_eq!(unrolled(SHORT_LOOPS, "to_nine", "xs"), None);
}

#[test]
fn a_loop_that_is_large_or_entered_elsewhere_is_not_unrolled() {
    // The counter starts from another local, so no counter is listed.
    assert_eq!(unrolled(SOURCE, "pairs_from", "xs"), None);
    // The loop is entered at a block that tests no counter.
    assert_eq!(unrolled(SOURCE, "stepped", "xs"), None);
    // No proof at all.
    assert_eq!(unrolled(SOURCE, "backwards", "xs"), None);
    // The same loop as `to_five` with a long body.
    let mut source =
        String::from("def long(xs: mut list[int64]):\n    mut i: int64 = 0\n    while i < 5:\n");
    for step in 0..70 {
        source.push_str(&format!("        xs[i] += {step}\n"));
    }
    source.push_str("        i += 1\n\ndef main():\n    mut xs = [1, 2, 3, 4, 5]\n");
    source.push_str("    long(xs)\n    print(xs)\n");
    assert_eq!(unrolled(&source, "long", "xs"), None);
}

#[test]
fn a_loop_keeps_its_proof_when_its_checks_are_proved() {
    // The verifier proves the reads and the advance. The loop's copy still
    // needs its proof: LLVM vectorizes only that copy.
    let source = r#"
def every_other(xs: list[int64], n: int64) -> int64:
    requires 0 <= n and n <= len(xs) and n <= 1000
    mut kept: int64 = 0
    mut i: int64 = 0
    while i < n:
        invariant 0 <= i
        if xs[i] > 0:
            kept = xs[i]
        i += 2
    return kept

def main():
    print(every_other([1, 2, 3], 3))
"#;
    let covered = |proofs: Vec<(String, Option<RangeProof>)>| {
        proofs
            .into_iter()
            .map(|(list, proof)| (list, proof.map_or(0, |proof| proof.covered.len())))
            .collect::<Vec<_>>()
    };
    let named = |module: crate::mir::MirModule| {
        module
            .functions
            .into_iter()
            .find(|function| function.name == "every_other")
            .expect("the function should exist")
    };
    let checked = named(lower_source_to_mir(source).expect("the source should lower"));
    let program = crate::check_source(source).expect("the source should check");
    let (module, removed) = crate::mir::lower_with_proved_checks(&program, false, |module| {
        let options = crate::verify::Options {
            prove_sites: true,
            ..crate::verify::Options::default()
        };
        crate::verify::verify_module(&program, module, &options).map(|report| report.proved_sites)
    })
    .expect("the source should verify");
    assert!(removed.bounds >= 2, "{removed:?}");
    assert!(removed.arithmetic >= 1, "{removed:?}");
    let expected = vec![("xs".to_string(), 2)];
    assert_eq!(covered(proofs_of(checked)), expected);
    assert_eq!(covered(proofs_of(named(module))), expected);
}
