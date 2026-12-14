//! Running totals: an integer local that each pass of a counted loop adds
//! one value to, as `sum(xs)` lowers to and as `total += x` is written.
//!
//! The total at the loop's header is `before` plus what the passes so far
//! added. With `t(k)` the value pass `k` adds, a function of the pass
//! (`pass_term`), the model states the partial sums `P` with `P(start) =
//! before` and `P(k + 1) = P(k) + t(k)`, and the total is `P(now)`. A
//! solver does not prove facts about `P` by induction, so the model also
//! states the induction's results for a few constants `c`: when every
//! pass adds at least `c`, the total is at least `before + c * (now -
//! start)`, and likewise at most. Each is a theorem about sums, so stating
//! it is sound for any `c`; the constants are the integer literals the
//! function's facts already name, which is where bounds on the elements
//! come from.
//!
//! The facts are about the passes before the current one, so they hold at
//! every check inside the loop as well: they are given to those checks as
//! late facts, which is how the overflow check of the addition itself is
//! proved.

use std::collections::{BTreeMap, BTreeSet};

use super::exec::{collect_instruction_writes, loan_roots, terminator_targets, Exec, State, Val};
use crate::mir::{BasicBlock, Instruction};

/// The most constants the induction's results are stated for.
const MAX_BOUNDS: usize = 8;

/// How many passes the partial sums are stated for one by one.
const EXACT_PASSES: usize = 16;

/// An integer local that each pass of a loop being run adds to at most
/// once, and that nothing else in the loop writes.
pub(super) struct Total {
    root: String,
    /// Its value on entry to the loop, and at the header.
    before: String,
    now: String,
    /// The pass counter's value on entry to the loop, and at the header.
    start: String,
    counter: String,
    /// Whether every pass adds, rather than at most one.
    every_pass: bool,
    /// The value each addition in the pass adds, and the path to it.
    adds: Vec<(Option<String>, String)>,
    /// The checks made before the loop's pass ran.
    obligations: usize,
}

/// Whether `instruction` writes the local `root` itself: `root = value`.
fn assigns(instruction: &Instruction, root: &str) -> bool {
    matches!(instruction, Instruction::Assign { target, .. } if target == root)
}

/// Each integer literal the SMT texts name, with its negation, smallest
/// in size first.
fn literals<'t>(texts: impl IntoIterator<Item = &'t str>) -> Vec<i128> {
    let mut found: BTreeSet<i128> = BTreeSet::from([0]);
    for text in texts {
        for token in text.split(|ch: char| ch == '(' || ch == ')' || ch.is_whitespace()) {
            if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            if let Ok(value) = token.parse::<i128>() {
                if value <= i128::from(i64::MAX) {
                    found.insert(value);
                    found.insert(-value);
                }
            }
        }
    }
    let mut values: Vec<i128> = found.into_iter().collect();
    values.sort_by_key(|value| (value.unsigned_abs(), *value < 0));
    values.truncate(MAX_BOUNDS);
    values
}

impl Total {
    /// The local the loop adds to.
    pub(super) fn root(&self) -> &str {
        &self.root
    }

    /// The pass counter's value on entry to the loop.
    pub(super) fn start(&self) -> &str {
        &self.start
    }

    /// The pass counter's value at the loop's header.
    pub(super) fn counter(&self) -> &str {
        &self.counter
    }
}

impl Exec<'_> {
    /// Watches the local `root` through a pass of the loop when it is a
    /// running total: an integer that the loop writes only by adding to
    /// it, at most once a pass, and that no closure or view can change.
    pub(super) fn watch_total(
        &mut self,
        body: &BTreeSet<usize>,
        header: usize,
        root: &str,
        (start, now): (&str, &str),
        entry: &State,
        havoc: &State,
    ) {
        let blocks = &self.function.blocks;
        let (Some(Val::Int(before, _)), Some(Val::Int(after, _))) =
            (entry.env.get(root), havoc.env.get(root))
        else {
            return;
        };
        if root.contains('.') || self.shared(root) || self.totals.iter().any(|t| t.root == root) {
            return;
        }
        let views = loan_roots(blocks);
        // Only the additions write it. A block that ends the function
        // never comes back to the header.
        let only_adds = body.iter().all(|&block| {
            let block = &blocks[block];
            terminator_targets(&block.terminator).is_empty()
                || block.instructions.iter().all(|instruction| {
                    let mut writes = BTreeSet::new();
                    collect_instruction_writes(instruction, &views, true, &mut writes);
                    assigns(instruction, root) || !writes.contains(root)
                })
        });
        if !only_adds {
            return;
        }
        let adds = |block: &BasicBlock| {
            let add = |instruction: &&Instruction| assigns(instruction, root);
            block.instructions.iter().filter(add).count() as u64
        };
        let Some((least, 1)) = self.per_pass(body, header, &adds).1 else {
            return;
        };
        self.totals.push(Total {
            root: root.to_string(),
            before: before.clone(),
            now: after.clone(),
            start: start.to_string(),
            counter: now.to_string(),
            every_pass: least == 1,
            adds: Vec::new(),
            obligations: self.obligations.len(),
        });
    }

    /// Notes what the write of a running total being watched adds to
    /// it, on the path `state` is on: `old` is its value before the
    /// write, and `new` the value written. The write must be `old + x`
    /// with `x` not naming `old`, possibly through defined constants.
    pub(super) fn note_total(&mut self, target: &str, old: &Val, new: &Val, pc: &str) {
        let Some(position) = self.totals.iter().rposition(|total| total.root == target) else {
            return;
        };
        let step = match (old, new) {
            (Val::Int(old, _), Val::Int(new, _)) => self.added_to(old, new),
            _ => None,
        };
        self.totals[position].adds.push((step, pc.to_string()));
    }

    /// `x` when the term `new` is `(+ old x)` or `(+ x old)`, looking
    /// through the definitions of defined constants, and `x` does not
    /// name `old`.
    fn added_to(&self, old: &str, new: &str) -> Option<String> {
        let mut term = new.to_string();
        for _ in 0..8 {
            if let Some(body) = term
                .strip_prefix("(+ ")
                .and_then(|rest| rest.strip_suffix(')'))
            {
                let left = super::collections::first_term(body)?.to_string();
                let right = body[left.len()..].trim();
                let right = super::collections::first_term(right)
                    .filter(|first| first.len() == right.len())?
                    .to_string();
                let names_old = |text: &str| super::exec::symbols(text).contains(&old);
                return if left == old && !names_old(&right) {
                    Some(right)
                } else if right == old && !names_old(&left) {
                    Some(left)
                } else {
                    None
                };
            }
            let at = *self.definitions.get(&term)?;
            let fact = &self.facts[at];
            let head = format!("(= {term} ");
            let body = fact
                .strip_prefix(&head)
                .or_else(|| fact.strip_prefix(&format!("(and {head}")))?;
            term = super::collections::first_term(body)?.to_string();
        }
        None
    }

    /// States what the passes before the current one added to `total`,
    /// once the pass has run: see the module comment.
    pub(super) fn total_facts(&mut self, total: Total, pass: super::collections::Pass) {
        let Total {
            before,
            now,
            start,
            counter,
            every_pass,
            adds,
            obligations,
            ..
        } = total;
        let [(Some(value), pc)] = adds.as_slice() else {
            return;
        };
        if counter != pass.counter || start != pass.start {
            return;
        }
        let mut made = BTreeMap::new();
        let k = self.bound_name();
        let Some(mut step) = self.pass_term(value, &pass, &k, &mut made) else {
            return;
        };
        if !every_pass {
            let Some(taken) = self.pass_term(pc, &pass, &k, &mut made) else {
                return;
            };
            step = format!("(ite {taken} {step} 0)");
        }
        let first = self.facts.len();
        self.pass_facts(&pass, &mut made);
        let sums = self.fresh_fun(&["Int"], "Int", "partial");
        let passes = format!("(and (<= {start} {k}) (< {k} {counter}))");
        let mut facts = vec![
            format!("(= ({sums} {start}) {before})"),
            format!("(= {now} ({sums} {counter}))"),
            // The sums pass by pass, for the first passes only: enough
            // for an exact total of a short list, and a long one keeps a
            // counterexample the solver can write down.
            format!(
                "(forall (({k} Int)) (=> (and {passes} (< {k} (+ {start} {EXACT_PASSES}))) (= ({sums} (+ {k} 1)) (+ ({sums} {k}) {step}))))"
            ),
        ];
        let count = format!("(- {counter} {start})");
        // The least and the greatest value a pass added, each the value of
        // some pass, bound the total: a product with the count.
        let (least, most) = (
            self.fresh_const("Int", "least_step"),
            self.fresh_const("Int", "most_step"),
        );
        let w = self.bound_name();
        let witness = |extreme: &str| {
            let at = step.replace(&k, &w);
            format!(
                "(=> (< {start} {counter}) (exists (({w} Int)) (and (<= {start} {w}) (< {w} {counter}) (= {at} {extreme}))))"
            )
        };
        facts.extend([
            format!("(forall (({k} Int)) (=> {passes} (and (<= {least} {step}) (<= {step} {most}))))"),
            witness(&least),
            witness(&most),
            format!("(=> (< {start} {counter}) (and (<= (+ {before} (* {least} {count})) {now}) (<= {now} (+ {before} (* {most} {count})))))"),
        ]);
        // The same bounds with a literal in place of the product, which a
        // solver handles better: if every pass adds at least `c`, the total
        // grew by at least `c` a pass. They follow from the facts above.
        for c in literals(self.facts.iter().map(String::as_str)) {
            let c = super::exec::lit(c);
            let reach = format!("(+ {before} (* {c} {count}))");
            facts.push(format!("(=> (<= {c} {least}) (<= {reach} {now}))"));
            facts.push(format!("(=> (<= {most} {c}) (<= {now} {reach}))"));
        }
        // A total a compiler-written loop keeps, as for `sum`, stays tagged
        // as not modeled: the facts can prove a check, but a check they
        // cannot prove is not a failure, since the facts give bounds only.
        // The facts are quantified, and a check they do not help is better
        // off without them: the solver asks for them only on a second try.
        for fact in facts {
            self.second_try.insert(self.facts.len());
            self.lazy_fact(&[&now, &sums, &least, &most], fact);
        }
        let late: Vec<usize> = (first..self.facts.len())
            .filter(|index| self.lazy.contains_key(index))
            .collect();
        for obligation in &mut self.obligations[obligations..] {
            obligation.late.extend(late.iter().copied());
        }
    }
}
