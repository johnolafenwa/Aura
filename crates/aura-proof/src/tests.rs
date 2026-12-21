//! The engine on small problems written as the verifier writes them.

use super::*;
use crate::rat::Rat;

fn prove(decls: &str, facts: &[&str], query: &str) -> Answer {
    let mut engine = Engine::new();
    engine.declare(decls);
    for fact in facts {
        engine.assume(Some(fact));
    }
    engine.prove(facts.len(), query, Budget::default())
}

const XY: &str = "(declare-const x Int) (declare-const y Int) (declare-const z Int)";

#[test]
fn bounds_follow_from_facts() {
    let facts = ["(<= 0 x)", "(< x 10)", "(= y (+ x 1))"];
    assert_eq!(
        prove(XY, &facts, "(assert (not (<= y 10)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(XY, &facts, "(assert (not (< y 10)))"),
        Answer::Unknown
    );
}

#[test]
fn integers_are_whole() {
    // 2x = 2y + 1 has no integer solution.
    assert_eq!(
        prove(XY, &[], "(assert (= (* 2 x) (+ (* 2 y) 1)))"),
        Answer::Proved
    );
    // x > 0 and x < 1.
    assert_eq!(prove(XY, &["(> x 0)"], "(assert (< x 1))"), Answer::Proved);
}

#[test]
fn case_splits_on_disjunctions() {
    let facts = ["(or (= x 1) (= x 2))"];
    assert_eq!(
        prove(XY, &facts, "(assert (not (and (>= x 1) (<= x 2))))"),
        Answer::Proved
    );
    assert_eq!(prove(XY, &facts, "(assert (not (= x 1)))"), Answer::Unknown);
}

#[test]
fn ite_terms_are_defined() {
    let query = "(assert (not (>= (ite (< x 0) (- x) x) 0)))";
    assert_eq!(prove(XY, &[], query), Answer::Proved);
    assert_eq!(prove(XY, &[], "(assert (< (abs x) 0))"), Answer::Proved);
}

#[test]
fn congruence_links_function_values() {
    let decls = "(declare-const x Int) (declare-const y Int) (declare-const a (Array Int Int)) \
                 (declare-fun f (Int) Int)";
    let facts = ["(= x y)", "(> (f x) 3)", "(= (select a x) 5)"];
    assert_eq!(
        prove(decls, &facts, "(assert (<= (f y) 3))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &facts, "(assert (not (= (select a y) 5)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &facts, "(assert (not (= (select a 0) 5)))"),
        Answer::Unknown
    );
}

#[test]
fn div_and_mod_by_numerals() {
    let facts = ["(>= x 0)"];
    assert_eq!(
        prove(XY, &facts, "(assert (not (< (mod x 8) 8)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(XY, &facts, "(assert (not (<= (div x 2) x)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(XY, &[], "(assert (not (<= (div x 2) x)))"),
        Answer::Unknown
    );
    // Euclidean: the remainder is never negative, even for a negative divisor.
    assert_eq!(
        prove(XY, &[], "(assert (< (mod x (- 3)) 0))"),
        Answer::Proved
    );
}

#[test]
fn booleans_and_uninterpreted_sorts() {
    let decls = "(declare-const p Bool) (declare-const q Bool) (declare-const s Word) \
                 (declare-const t Word) (declare-fun g (Word) Bool)";
    assert_eq!(
        prove(decls, &["(=> p q)", "p"], "(assert (not q))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &["(= s t)", "(g s)"], "(assert (not (g t)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &["(= p (not q))"], "(assert (and p q))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &["(distinct s t)"], "(assert (= s t))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &["(g s)"], "(assert (not (g t)))"),
        Answer::Unknown
    );
}

#[test]
fn quantifiers_and_unknown_text_only_weaken() {
    let decls = "(declare-const x Int)";
    // The engine cannot use a quantifier, so it cannot prove this.
    let facts = ["(forall ((i Int)) (> x i))"];
    assert_eq!(prove(decls, &facts, "(assert (< x 0))"), Answer::Unknown);
    // Unreadable facts and queries are left out.
    assert_eq!(prove(decls, &["(> x"], "(assert (< x 0))"), Answer::Unknown);
    assert_eq!(prove(decls, &[], "(assert (< x"), Answer::Unknown);
    assert_eq!(prove(decls, &[], "(check-sat)"), Answer::Unknown);
}

#[test]
fn relevant_facts_only() {
    // A contradiction among unrelated facts is not looked for.
    let facts = ["(> y 0)", "(< y 0)"];
    assert_eq!(prove(XY, &facts, "(assert (> x 0))"), Answer::Unknown);
    // Facts linked through a chain of constants are used.
    let facts = ["(= z (+ y 1))", "(= x z)", "(> y 5)"];
    assert_eq!(prove(XY, &facts, "(assert (< x 7))"), Answer::Proved);
}

#[test]
fn only_the_first_facts_count() {
    let mut engine = Engine::new();
    engine.declare(XY);
    engine.assume(Some("(> x 0)"));
    engine.assume(None);
    engine.assume(Some("(< x 0)"));
    assert_eq!(engine.fact_count(), 3);
    assert_eq!(
        engine.prove(2, "(assert (> x 5))", Budget::default()),
        Answer::Unknown
    );
    assert_eq!(
        engine.prove(3, "(assert (> x 5))", Budget::default()),
        Answer::Proved
    );
}

#[test]
fn int64_ranges_and_overflow_checks() {
    let decls = "(declare-const a Int) (declare-const b Int)";
    let facts = [
        "(and (<= (- 9223372036854775808) a) (<= a 9223372036854775807))",
        "(and (<= 0 b) (<= b 100))",
        "(< a 1000)",
    ];
    let query = "(push 1)\n(assert (not (and (<= (- 9223372036854775808) (+ a b)) (<= (+ a b) 9223372036854775807))))";
    assert_eq!(prove(decls, &facts, query), Answer::Proved);
}

#[test]
fn let_bindings_and_macros_in_queries() {
    let decls =
        "(declare-const x Int) (define-fun in_range ((v Int)) Bool (and (<= 0 v) (< v 10)))";
    let facts = ["(in_range x)"];
    assert_eq!(
        prove(decls, &facts, "(assert (let ((y (+ x 1))) (> y 10)))"),
        Answer::Proved
    );
}

#[test]
fn budgets_stop_the_search() {
    // Many independent two-way splits with a conflict only at the end.
    let mut decls = String::new();
    let mut facts = Vec::new();
    for i in 0..30 {
        decls.push_str(&format!("(declare-const v{i} Int)"));
        facts.push(format!("(or (= v{i} 0) (= v{i} 1))"));
    }
    let sum: Vec<String> = (0..30).map(|i| format!("v{i}")).collect();
    let query = format!("(assert (> (+ {}) 30))", sum.join(" "));
    let facts: Vec<&str> = facts.iter().map(String::as_str).collect();
    let mut engine = Engine::new();
    engine.declare(&decls);
    for fact in &facts {
        engine.assume(Some(fact));
    }
    let tiny = Budget {
        checks: 5,
        pivots: 1_000,
        branches: 10,
        work: 100_000,
    };
    assert_eq!(engine.prove(facts.len(), &query, tiny), Answer::Unknown);
}

#[test]
fn midpoint_stays_in_range() {
    let decls = "(declare-const hi Int) (declare-const lo Int) (declare-const d Int) (declare-const m Int) (declare-const a Int) (declare-const b Int)";
    let facts = [
        "(and (<= (- 9223372036854775808) hi) (<= hi 9223372036854775807))",
        "(and (<= (- 9223372036854775808) lo) (<= lo 9223372036854775807))",
        "(= d (- hi lo))",
        "(= m (ite (= 2 0) 0 (ite (> 2 0) (div d 2) (div (- d) (- 2)))))",
        "(= a (+ lo m))",
        "(= b (+ a 1))",
    ];
    let query = "(assert (and (< lo hi) (not (and (<= (- 9223372036854775808) b) (<= b 9223372036854775807)))))";
    let mut engine = Engine::new();
    engine.declare(decls);
    for fact in &facts {
        engine.assume(Some(fact));
    }
    let answer = engine.prove(facts.len(), query, Budget::default());
    assert_eq!(answer, Answer::Proved, "{}", engine.last_reason());
}

#[test]
fn array_reads_see_writes() {
    let decls = "(declare-const a (Array Int Int)) (declare-const b (Array Int Int)) \
                 (declare-const c (Array Int Int)) (declare-const x Int) (declare-const i Int)";
    let facts = [
        "(= b (store a 0 5))",
        "(= c (store b 1 7))",
        "(= x (select c 0))",
    ];
    assert_eq!(
        prove(decls, &facts, "(assert (not (= x 5)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &facts, "(assert (not (= (select c 1) 7)))"),
        Answer::Proved
    );
    assert_eq!(
        prove(
            decls,
            &facts,
            "(assert (not (= (select c 2) (select a 2))))"
        ),
        Answer::Proved
    );
    assert_eq!(
        prove(decls, &facts, "(assert (not (= (select c i) 7)))"),
        Answer::Unknown
    );
    let sets = "(declare-const s (Array Word Bool)) (declare-const t (Array Word Bool))";
    let facts = ["(= t (store s \"linus\" true))"];
    assert_eq!(
        prove(sets, &facts, "(assert (not (select t \"linus\")))"),
        Answer::Proved
    );
    let consts = "(declare-const k (Array Int Bool))";
    let facts = ["(= k ((as const (Array Int Bool)) false))"];
    assert_eq!(
        prove(consts, &facts, "(assert (select k 3))"),
        Answer::Proved
    );
}

#[test]
fn array_axioms_hold_only_where_the_arrays_are_equal() {
    // In one case `k` is the empty set; the axiom about reading the empty
    // set must not leak into the other case.
    let decls =
        "(declare-const n Int) (declare-const k (Array Word Bool)) (declare-const line Word)";
    let facts = ["(=> (= n 0) (= k ((as const (Array Word Bool)) false)))"];
    assert_eq!(
        prove(decls, &facts, "(assert (select k line))"),
        Answer::Unknown
    );
    assert_eq!(
        prove(decls, &facts, "(assert (and (= n 0) (select k line)))"),
        Answer::Proved
    );
    let decls = "(declare-const p Bool) (declare-const a (Array Int Int)) (declare-const b (Array Int Int))";
    let facts = ["(=> p (= a (store b 0 1)))"];
    assert_eq!(
        prove(decls, &facts, "(assert (not (= (select a 0) 1)))"),
        Answer::Unknown
    );
    assert_eq!(
        prove(decls, &facts, "(assert (and p (not (= (select a 0) 1))))"),
        Answer::Proved
    );
}

#[test]
fn an_integer_numeral_does_not_make_a_real_ite_whole() {
    // `(ite c 1 r)` is a real when `r` is: with `r = 0.5` it lies strictly
    // between 0 and 1, which no integer does.
    let decls = "(declare-const r Real) (declare-const c Bool)";
    assert_eq!(
        prove(
            decls,
            &["(not c)"],
            "(assert (> (ite c 1 r) 0)) (assert (< (ite c 1 r) 1))"
        ),
        Answer::Unknown
    );
}

#[test]
fn coefficients_near_the_i128_limits_give_up_instead_of_panicking() {
    // Rationals built from coefficients near -2^127 once overflowed in
    // `gcd` and aborted the whole verifier run.
    let decls = "(declare-const x0 Int) (declare-const x1 Int) (declare-const x2 Int) \
                 (declare-const x3 Int) (declare-const b0 Bool)";
    let query = "(assert (= (+ (div x1 x3) (ite b0 10 x3) x1) \
                 (* (- 85070591730234615865843651857942052864) x1) (- (+ x2 x2 x2))))";
    let _ = prove(decls, &[], query);
    for value in [i128::MIN, i128::MIN + 1, i128::MAX] {
        let _ = Rat::new(value, 3);
        let _ = Rat::new(3, value);
        let _ = Rat::int(value).mul(Rat::new(1, 3).unwrap());
        let _ = Rat::int(value).add(Rat::new(1, 3).unwrap());
    }
}
