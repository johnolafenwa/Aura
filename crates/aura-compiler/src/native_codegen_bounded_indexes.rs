//! Proves that element accesses whose index a loop tests against a length
//! of the list stay inside it, so the loop's copy for a qualifying view
//! (see `native_codegen_list_snapshots`) runs them with no bounds check.
//!
//! A sift loop of a binary heap reads `size = heap.len()` once and then
//! tests each child before it reads it:
//!
//! ```text
//! while true:
//!     left = 2 * i + 1
//!     mut smallest = i
//!     if left < size and heap[left] < heap[smallest]:
//!         smallest = left
//!     ...
//!     heap.swap(smallest, i)
//!     i = smallest
//! ```
//!
//! Every index is in range, but the index is no counter (see
//! `native_codegen_range_loops`), and native code compares each one with
//! the list's length again after the program compared it with `size`.
//!
//! This pass follows three facts about the `int64` locals of a loop that
//! reads a list's view once:
//!
//! - **At least zero.** A constant, a copy of such a local, and a checked
//!   sum or product of two such values.
//! - **Below a bound.** On the true edge of a branch on `place < bound`,
//!   `place` is below `bound` until an instruction assigns it. A bound is
//!   a local the loop does not assign and that the function only ever
//!   gives a length of the list, so it is at most the length wherever the
//!   list has not shrunk since. A copy of a local below a bound is below it.
//! - **Short.** A value below `2^bits`: a constant, a local below a bound
//!   that is itself at most `2^SHORT_BITS`, and sums and products of such
//!   values, which add one bit or the bits of both operands.
//!
//! A fact at the start of a block holds on every edge that reaches it. Where
//! the loop is entered each local is taken to hold all three; each fact that
//! an access depends on becomes a guard native code checks there, with
//! `bound <= len(list)` for the bound, and the loop's copy runs only when
//! the guards hold. A loop of these lists does not change the length, and
//! does not assign the bound, so an index at least zero and below the bound
//! is the position of an element on every round. A checked sum or product
//! of values at least zero that stays below `2^MAX_BITS` cannot overflow,
//! and the copy computes it with no overflow check.
//!
//! When a guard fails, the loop runs as it always has, and an index out of
//! range stops the program at the access that reaches it.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::list_snapshots::ListSnapshotRegion;
use super::range_loops::{
    assigned, changes, escapes, int_constant, length_of, terminator_changes, RangeBound,
    RangeGuard, MAX_CHAIN,
};
use crate::ast::BinaryOp;
use crate::mir::{
    ArithmeticTrap, BasicBlock, CallTarget, Instruction, MirFunction, Operand, Rvalue, Terminator,
};
use crate::runtime_ops::{ListOp, RuntimeOp};

/// A bound the guards hold at most `2^SHORT_BITS`: far above any list a
/// program builds, and far enough below `int64` for sums and products of
/// indexes to stay exact.
const SHORT_BITS: u8 = 40;

/// The most bits a value may take for a sum or product to be exact.
const MAX_BITS: u8 = 62;

/// The guards a fact depends on.
type Guards = BTreeSet<RangeGuard>;

/// What is known of one local at one point.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Fact {
    /// Set when the local is at least zero.
    least: Option<Guards>,
    /// Each bound the local is below.
    below: BTreeMap<String, Guards>,
    /// Set when the local is below two to the power of the count.
    bits: Option<(u8, Guards)>,
}

impl Fact {
    fn constant(value: i64) -> Self {
        let bits = (i64::BITS - value.leading_zeros()) as u8;
        Self {
            least: Some(Guards::new()),
            below: BTreeMap::new(),
            bits: Some((bits, Guards::new())),
        }
    }

    /// The fewest bits the local is known to fit, from its own count or
    /// from a bound it is below.
    fn short(&self) -> Option<(u8, Guards)> {
        let bounded = self.below.iter().next().map(|(bound, guards)| {
            let mut guards = guards.clone();
            guards.insert(RangeGuard::Below {
                place: bound.clone(),
                bound: RangeBound::Int((1 << SHORT_BITS) + 1),
            });
            (SHORT_BITS, guards)
        });
        match (&self.bits, bounded) {
            (Some((bits, _)), Some(bounded)) if *bits > SHORT_BITS => Some(bounded),
            (Some(own), _) => Some(own.clone()),
            (None, bounded) => bounded,
        }
    }

    /// What holds when either `self` or `other` does.
    fn either(&self, other: &Self) -> Self {
        let union = |left: &Guards, right: &Guards| left.union(right).cloned().collect::<Guards>();
        Self {
            least: match (&self.least, &other.least) {
                (Some(left), Some(right)) => Some(union(left, right)),
                _ => None,
            },
            below: self
                .below
                .iter()
                .filter_map(|(bound, left)| {
                    Some((bound.clone(), union(left, other.below.get(bound)?)))
                })
                .collect(),
            bits: match (self.short(), other.short()) {
                (Some((left, from)), Some((right, also))) => {
                    Some((left.max(right), union(&from, &also)))
                }
                _ => None,
            },
        }
    }

    fn is_empty(&self) -> bool {
        self.least.is_none() && self.below.is_empty() && self.bits.is_none()
    }
}

type Known = BTreeMap<String, Fact>;

/// The accesses of one list in one loop that stay in range, and the sums
/// that stay exact, while the guards hold.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct BoundedProof {
    pub(super) guards: Vec<RangeGuard>,
    /// Each covered access: its block and its position in the block.
    pub(super) covered: HashSet<(String, usize)>,
    /// Each checked `int64` sum or product that cannot overflow: its block
    /// and its position in the block.
    pub(super) exact: HashSet<(String, usize)>,
}

/// A branch on `place < bound`.
struct Test {
    block: String,
    then_label: String,
    place: String,
    bound: String,
}

fn plain_local(operand: &Operand) -> Option<&str> {
    match operand {
        Operand::Place(place) if !place.contains(['.', '[']) => Some(place),
        _ => None,
    }
}

/// Whether `function` only ever gives `name` a length of `list`, directly
/// or through a temporary it only gives one.
fn measures(function: &MirFunction, name: &str, list: &str, depth: u8) -> bool {
    let mut values = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(assigned)
        .filter(|(target, _)| *target == name)
        .map(|(_, value)| value)
        .peekable();
    values.peek().is_some()
        && values.all(|value| match value {
            Rvalue::Use(operand) => plain_local(operand)
                .is_some_and(|from| depth > 0 && measures(function, from, list, depth - 1)),
            _ => length_of(value) == Some(list),
        })
}

/// The index operands of the element access `instruction` makes on `list`.
fn index_operands<'f>(instruction: &'f Instruction, list: &str) -> Option<Vec<&'f Operand>> {
    let (_, value) = assigned(instruction)?;
    let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op: RuntimeOp::List(op),
                receiver: Some(Operand::Place(receiver)),
                ..
            },
        args,
        ..
    } = value
    else {
        return None;
    };
    let count = match op {
        ListOp::Index | ListOp::IndexScalar(_) | ListOp::SetIndexScalar(_) => 1,
        ListOp::Swap => 2,
        _ => return None,
    };
    (receiver == list).then(|| args.iter().take(count).map(|arg| &arg.value).collect())
}

/// What is known of `operand` given `known`.
fn operand_fact(known: &Known, operand: &Operand) -> Option<Fact> {
    match operand {
        Operand::Int(_) => int_constant(operand).map(Fact::constant),
        _ => known.get(plain_local(operand)?).cloned(),
    }
}

/// The fact of a checked sum or product of `left` and `right`, both at
/// least zero, with the guards that keep it exact when it is short enough.
fn combined(op: BinaryOp, left: &Fact, right: &Fact) -> Option<(Fact, Option<Guards>)> {
    let mut least = left.least.clone()?;
    least.extend(right.least.clone()?);
    let bits = left.short().zip(right.short()).and_then(|(left, right)| {
        let bits = match op {
            BinaryOp::Add => left.0.max(right.0) + 1,
            _ => left.0 + right.0,
        };
        let mut guards = left.1;
        guards.extend(right.1);
        (bits <= MAX_BITS).then_some((bits, guards))
    });
    let exact = bits.as_ref().map(|(_, guards)| {
        let mut guards = guards.clone();
        guards.extend(least.iter().cloned());
        guards
    });
    Some((
        Fact {
            least: Some(least),
            below: BTreeMap::new(),
            bits,
        },
        exact,
    ))
}

/// The fact instruction `value` gives its target, with the guards that
/// make a checked sum or product exact.
fn value_fact(known: &Known, value: &Rvalue) -> Option<(Fact, Option<Guards>)> {
    match value {
        Rvalue::Use(operand) => Some((operand_fact(known, operand)?, None)),
        Rvalue::Binary {
            op: op @ (BinaryOp::Add | BinaryOp::Mul),
            left,
            right,
            trap: ArithmeticTrap::Overflow | ArithmeticTrap::Proved,
            ..
        } => combined(
            *op,
            &operand_fact(known, left)?,
            &operand_fact(known, right)?,
        ),
        _ => None,
    }
}

/// Applies instruction `position` of `block` to `known`, and returns the
/// guards that make it exact when it is a sum or product that is.
fn step(
    known: &mut Known,
    block: &BasicBlock,
    position: usize,
    usable: &impl Fn(&str) -> bool,
) -> Option<Guards> {
    let instruction = &block.instructions[position];
    let made = assigned(instruction)
        .filter(|(target, _)| usable(target))
        .and_then(|(target, value)| Some((target, value_fact(known, value)?)));
    known.retain(|place, _| !changes(instruction, place));
    let (target, (fact, exact)) = made?;
    known.insert(target.to_string(), fact);
    exact
}

/// The locals that hold the value of `operand` just before instruction
/// `position` of `block`: MIR compares through temporaries, so `left <
/// size` reaches the compare as `%a = left`, and this follows the copies
/// back from `%a` to `left`, and on to what `left` was copied from, while
/// each still holds what it held when it was copied.
fn copies<'f>(block: &'f BasicBlock, position: usize, operand: &'f Operand) -> Vec<&'f str> {
    let mut found = Vec::new();
    let mut next = plain_local(operand).map(|place| (place, position));
    while let Some((place, before)) = next {
        found.push(place);
        next = block.instructions[..before]
            .iter()
            .rposition(|instruction| changes(instruction, place))
            .and_then(|written| {
                let (target, value) = assigned(&block.instructions[written])?;
                let Rvalue::Use(from) = value else {
                    return None;
                };
                let from = plain_local(from).filter(|_| target == place)?;
                let kept = !block.instructions[written..position]
                    .iter()
                    .any(|instruction| changes(instruction, from));
                kept.then_some((from, written))
            });
    }
    found
}

/// The branches of `blocks` that test a local against a bound of `list`.
fn tests(
    function: &MirFunction,
    blocks: &[&BasicBlock],
    list: &str,
    usable: &impl Fn(&str) -> bool,
) -> Vec<Test> {
    let mut found = Vec::new();
    for block in blocks {
        let Terminator::Branch {
            condition: Operand::Place(condition),
            then_label,
            else_label,
        } = &block.terminator
        else {
            continue;
        };
        if then_label == else_label {
            continue;
        }
        let Some(position) = block
            .instructions
            .iter()
            .rposition(|instruction| changes(instruction, condition))
        else {
            continue;
        };
        let Some((
            _,
            Rvalue::Binary {
                op: BinaryOp::Less,
                left,
                right,
                ..
            },
        )) = assigned(&block.instructions[position])
        else {
            continue;
        };
        let later = &block.instructions[position + 1..];
        let kept = |name: &str| !later.iter().any(|instruction| changes(instruction, name));
        let fixed = |name: &str| {
            !blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .any(|instruction| changes(instruction, name))
        };
        let Some(bound) = copies(block, position, right).into_iter().find(|bound| {
            usable(bound) && fixed(bound) && measures(function, bound, list, MAX_CHAIN)
        }) else {
            continue;
        };
        found.extend(
            copies(block, position, left)
                .into_iter()
                .filter(|place| usable(place) && kept(place))
                .map(|place| Test {
                    block: block.label.clone(),
                    then_label: then_label.clone(),
                    place: place.to_string(),
                    bound: bound.to_string(),
                }),
        );
    }
    found
}

/// The accesses of `region`'s list that stay in range and the sums that
/// stay exact, with the guards that make them so, or `None` when the loop
/// has neither. `is_index` says whether a local is an `int64` native code
/// keeps in one word.
pub(super) fn bounded_proof(
    function: &MirFunction,
    region: &ListSnapshotRegion,
    is_index: impl Fn(&str) -> bool,
) -> Option<BoundedProof> {
    let blocks = function
        .blocks
        .iter()
        .filter(|block| region.blocks.contains(&block.label))
        .collect::<Vec<_>>();
    let checked = std::cell::RefCell::new(BTreeMap::<String, bool>::new());
    let usable = |name: &str| {
        if let Some(&known) = checked.borrow().get(name) {
            return known;
        }
        let usable = is_index(name)
            && !escapes(function, name)
            && !blocks
                .iter()
                .any(|block| terminator_changes(&block.terminator, name));
        checked.borrow_mut().insert(name.to_string(), usable);
        usable
    };
    let tests = tests(function, &blocks, &region.list, &usable);
    if tests.is_empty() {
        return None;
    }
    let bounds = tests
        .iter()
        .map(|test| test.bound.as_str())
        .collect::<BTreeSet<_>>();
    // Where the loop is entered, each local it reads is taken to hold
    // every fact, each under the guard that checks it there.
    let mut at_entry = Known::new();
    for (_, value) in blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(assigned)
    {
        let operands = match value {
            Rvalue::Use(operand) => vec![operand],
            Rvalue::Binary { left, right, .. } => vec![left, right],
            Rvalue::Call { args, .. } => args.iter().map(|arg| &arg.value).collect(),
            _ => Vec::new(),
        };
        for place in operands.into_iter().filter_map(plain_local) {
            if !usable(place) || at_entry.contains_key(place) {
                continue;
            }
            let below = bounds
                .iter()
                .filter(|bound| **bound != place)
                .map(|bound| {
                    let guard = RangeGuard::Below {
                        place: place.to_string(),
                        bound: RangeBound::Place(bound.to_string()),
                    };
                    (bound.to_string(), Guards::from([guard]))
                })
                .collect();
            let least = RangeGuard::AtLeast {
                place: place.to_string(),
                least: 0,
            };
            at_entry.insert(
                place.to_string(),
                Fact {
                    least: Some(Guards::from([least])),
                    below,
                    bits: None,
                },
            );
        }
    }
    // What is known on the edge from `block` to `next`, given what is
    // known at the end of `block`.
    let leave = |block: &BasicBlock, next: &str, mut known: Known| {
        for test in &tests {
            if test.block == block.label && test.then_label == next {
                known
                    .entry(test.place.clone())
                    .or_default()
                    .below
                    .insert(test.bound.clone(), Guards::new());
            }
        }
        known
    };
    let mut at_start = BTreeMap::<&str, Option<Known>>::new();
    for block in &blocks {
        let entered = region.entries.iter().any(|(_, to)| *to == block.label);
        at_start.insert(block.label.as_str(), entered.then(|| at_entry.clone()));
    }
    let mut pending = blocks
        .iter()
        .map(|block| block.label.as_str())
        .collect::<Vec<_>>();
    while let Some(label) = pending.pop() {
        let Some(Some(start)) = at_start.get(label).cloned() else {
            continue;
        };
        let block = blocks
            .iter()
            .find(|block| block.label == label)
            .expect("a pending block is in the loop");
        let mut known = start;
        for position in 0..block.instructions.len() {
            step(&mut known, block, position, &usable);
        }
        for next in super::direct_terminator_successors(&block.terminator) {
            let Some(slot) = at_start.get_mut(next) else {
                continue;
            };
            let arriving = leave(block, next, known.clone());
            let merged = match slot.as_ref() {
                None => arriving,
                Some(existing) => existing
                    .iter()
                    .filter_map(|(place, fact)| {
                        let fact = fact.either(arriving.get(place)?);
                        (!fact.is_empty()).then(|| (place.clone(), fact))
                    })
                    .collect(),
            };
            if slot.as_ref() != Some(&merged) {
                *slot = Some(merged);
                if !pending.contains(&next) {
                    pending.push(next);
                }
            }
        }
    }

    let mut guards = Guards::new();
    let mut covered = HashSet::new();
    let mut sums = Vec::new();
    for block in &blocks {
        let Some(Some(start)) = at_start.get(block.label.as_str()) else {
            continue;
        };
        let mut known = start.clone();
        for (position, instruction) in block.instructions.iter().enumerate() {
            // The guards that hold every index of the access at least
            // zero and below a bound that is at most the length.
            let needed = index_operands(instruction, &region.list).and_then(|indexes| {
                let mut needed = Guards::new();
                for index in indexes {
                    let fact = known.get(plain_local(index)?)?;
                    let (bound, below) = fact.below.iter().next()?;
                    needed.extend(fact.least.clone()?);
                    needed.extend(below.iter().cloned());
                    needed.insert(RangeGuard::Within {
                        bound: RangeBound::Place(bound.clone()),
                        distance: 0,
                    });
                }
                Some(needed)
            });
            if let Some(needed) = needed {
                covered.insert((block.label.clone(), position));
                guards.extend(needed);
            }
            if let Some(needed) = step(&mut known, block, position, &usable) {
                sums.push((needed, block.label.clone(), position));
            }
        }
    }
    // A sum is exact when the guards of the accesses already hold its
    // operands, and its bounds short. A guard no access needs would only
    // stand between the loop and its copy.
    let shortens = |guard: &RangeGuard| {
        matches!(
            guard,
            RangeGuard::Below {
                bound: RangeBound::Int(_),
                ..
            }
        )
    };
    let mut exact = HashSet::new();
    let held = guards.clone();
    for (needed, label, position) in sums {
        if needed
            .iter()
            .all(|guard| shortens(guard) || held.contains(guard))
        {
            exact.insert((label, position));
            guards.extend(needed);
        }
    }
    (!covered.is_empty()).then(|| BoundedProof {
        guards: guards.into_iter().collect(),
        covered,
        exact,
    })
}

#[cfg(test)]
#[path = "native_codegen_bounded_indexes_tests.rs"]
mod tests;
