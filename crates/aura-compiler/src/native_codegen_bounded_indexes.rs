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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::list_snapshots::ListSnapshotRegion;
use super::range_loops::{
    assigned, changed_roots, changes, escapes, int_constant, length_of, terminator_changes,
    RangeBound, RangeGuard, MAX_CHAIN,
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

/// The guards a fact depends on, as sorted numbers (see [`Names`]). Facts
/// share their guards, so copying what is known from block to block copies
/// no guard.
type Guards = Rc<[u32]>;

/// What is known of one local at one point.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Fact {
    /// Set when the local is at least zero.
    least: Option<Guards>,
    /// Each bound the local is below, in the order of the bounds.
    below: Vec<(u32, Guards)>,
    /// Set when the local is below two to the power of the count.
    bits: Option<(u8, Guards)>,
}

fn no_guards() -> Guards {
    Rc::from([])
}

/// The guards of `left` and `right` together.
fn union(left: &Guards, right: &Guards) -> Guards {
    if Rc::ptr_eq(left, right) || right.is_empty() || left == right {
        return left.clone();
    }
    if left.is_empty() {
        return right.clone();
    }
    let mut all = left.iter().chain(right.iter()).copied().collect::<Vec<_>>();
    all.sort_unstable();
    all.dedup();
    all.into()
}

/// The locals and bounds a proof follows, by number, and the number of each
/// guard on them. A local's guards come first: at least zero, then below
/// each bound. The guards that hold a bound short come last.
struct Names<'f> {
    locals: Vec<&'f str>,
    numbers: HashMap<&'f str, u32>,
    /// The bounds, sorted.
    bounds: Vec<&'f str>,
}

impl<'f> Names<'f> {
    fn number(&mut self, local: &'f str) -> u32 {
        *self.numbers.entry(local).or_insert_with(|| {
            self.locals.push(local);
            self.locals.len() as u32 - 1
        })
    }

    fn bound(&self, name: &str) -> u32 {
        self.bounds.binary_search(&name).expect("a tested bound") as u32
    }

    fn at_least(&self, local: u32) -> u32 {
        self.bounds.len() as u32 + local * (self.bounds.len() as u32 + 1)
    }

    fn below(&self, local: u32, bound: u32) -> u32 {
        self.at_least(local) + 1 + bound
    }

    fn guard(&self, number: u32) -> RangeGuard {
        let bounds = self.bounds.len() as u32;
        let Some(number) = number.checked_sub(bounds) else {
            return RangeGuard::Below {
                place: self.bounds[number as usize].to_string(),
                bound: RangeBound::Int((1 << SHORT_BITS) + 1),
            };
        };
        let place = self.locals[(number / (bounds + 1)) as usize].to_string();
        match number % (bounds + 1) {
            0 => RangeGuard::AtLeast { place, least: 0 },
            bound => RangeGuard::Below {
                place,
                bound: RangeBound::Place(self.bounds[bound as usize - 1].to_string()),
            },
        }
    }
}

impl Fact {
    fn constant(value: i64) -> Self {
        let bits = (i64::BITS - value.leading_zeros()) as u8;
        Self {
            least: Some(no_guards()),
            below: Vec::new(),
            bits: Some((bits, no_guards())),
        }
    }

    /// The fewest bits the local is known to fit, from its own count or
    /// from a bound it is below. The guard that holds a bound short has the
    /// bound's own number.
    fn short(&self) -> Option<(u8, Guards)> {
        let bounded = || {
            let (bound, guards) = self.below.first()?;
            Some((SHORT_BITS, union(guards, &Rc::from([*bound]))))
        };
        match &self.bits {
            Some((bits, _)) if *bits > SHORT_BITS => bounded().or_else(|| self.bits.clone()),
            Some(own) => Some(own.clone()),
            None => bounded(),
        }
    }

    /// What holds when either `self` or `other` does.
    fn either(&self, other: &Self) -> Self {
        Self {
            least: match (&self.least, &other.least) {
                (Some(left), Some(right)) => Some(union(left, right)),
                _ => None,
            },
            below: self
                .below
                .iter()
                .filter_map(|(bound, left)| Some((*bound, union(left, other.under(*bound)?))))
                .collect(),
            bits: match (self.short(), other.short()) {
                (Some((left, from)), Some((right, also))) => {
                    Some((left.max(right), union(&from, &also)))
                }
                _ => None,
            },
        }
    }

    /// The guards under which the local is below `bound`.
    fn under(&self, bound: u32) -> Option<&Guards> {
        let at = self
            .below
            .binary_search_by_key(&bound, |(held, _)| *held)
            .ok()?;
        Some(&self.below[at].1)
    }

    /// Records that the local is below `bound` with no guard.
    fn hold_below(&mut self, bound: u32) {
        match self.below.binary_search_by_key(&bound, |(held, _)| *held) {
            Ok(at) => self.below[at].1 = no_guards(),
            Err(at) => self.below.insert(at, (bound, no_guards())),
        }
    }

    fn is_empty(&self) -> bool {
        self.least.is_none() && self.below.is_empty() && self.bits.is_none()
    }
}

/// What is known of each local, by its number.
type Known = Vec<Option<Rc<Fact>>>;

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

/// An operand a fact comes from.
#[derive(Clone, Copy)]
enum Source {
    Constant(i64),
    Local(u32),
}

impl Source {
    fn fact(self, known: &Known) -> Option<Rc<Fact>> {
        match self {
            Self::Constant(value) => Some(Rc::new(Fact::constant(value))),
            Self::Local(local) => known[local as usize].clone(),
        }
    }
}

/// What an instruction gives its target.
enum Made {
    Copy(Source),
    Combined(BinaryOp, Source, Source),
}

/// What an instruction does to the facts: the locals it changes, and the
/// local it gives a value the facts follow.
struct Effect {
    changed: Vec<u32>,
    made: Option<(u32, Made)>,
}

/// The fact of a checked sum or product of `left` and `right`, both at
/// least zero, with the guards that keep it exact when it is short enough.
fn combined(op: BinaryOp, left: &Fact, right: &Fact) -> Option<(Fact, Option<Guards>)> {
    let least = union(left.least.as_ref()?, right.least.as_ref()?);
    let bits = left.short().zip(right.short()).and_then(|(left, right)| {
        let bits = match op {
            BinaryOp::Add => left.0.max(right.0) + 1,
            _ => left.0 + right.0,
        };
        (bits <= MAX_BITS).then(|| (bits, union(&left.1, &right.1)))
    });
    let exact = bits.as_ref().map(|(_, guards)| union(guards, &least));
    Some((
        Fact {
            least: Some(least),
            below: Vec::new(),
            bits,
        },
        exact,
    ))
}

/// The value `instruction` gives a local the facts follow.
fn made(instruction: &Instruction, number: &impl Fn(&str) -> Option<u32>) -> Option<(u32, Made)> {
    let (target, value) = assigned(instruction)?;
    let source = |operand: &Operand| match operand {
        Operand::Int(_) => int_constant(operand).map(Source::Constant),
        _ => number(plain_local(operand)?).map(Source::Local),
    };
    let made = match value {
        Rvalue::Use(operand) => Made::Copy(source(operand)?),
        Rvalue::Binary {
            op: op @ (BinaryOp::Add | BinaryOp::Mul),
            left,
            right,
            trap: ArithmeticTrap::Overflow | ArithmeticTrap::Proved,
            ..
        } => Made::Combined(*op, source(left)?, source(right)?),
        _ => return None,
    };
    Some((number(target)?, made))
}

/// Applies `effect` to `known`, and returns the guards that make its
/// instruction exact when it is a sum or product that is.
fn step(known: &mut Known, effect: &Effect) -> Option<Guards> {
    let made = effect.made.as_ref().and_then(|(target, made)| {
        let (fact, exact) = match made {
            Made::Copy(source) => (source.fact(known)?, None),
            Made::Combined(op, left, right) => {
                let (fact, exact) = combined(*op, &*left.fact(known)?, &*right.fact(known)?)?;
                (Rc::new(fact), exact)
            }
        };
        Some((*target, fact, exact))
    });
    for local in &effect.changed {
        known[*local as usize] = None;
    }
    let (target, fact, exact) = made?;
    known[target as usize] = Some(fact);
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
    let mut names = Names {
        locals: Vec::new(),
        numbers: HashMap::new(),
        bounds: tests
            .iter()
            .map(|test| test.bound.as_str())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
    };
    // Where the loop is entered, each local it reads is taken to hold
    // every fact, each under the guard that checks it there.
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
            if usable(place) {
                names.number(place);
            }
        }
    }
    let mut at_entry = names
        .locals
        .iter()
        .zip(0..)
        .map(|(place, local)| {
            let below = names
                .bounds
                .iter()
                .zip(0..)
                .filter(|(bound, _)| *bound != place)
                .map(|(_, bound)| (bound, Guards::from([names.below(local, bound)])))
                .collect();
            Some(Rc::new(Fact {
                least: Some(Guards::from([names.at_least(local)])),
                below,
                bits: None,
            }))
        })
        .collect::<Known>();
    // The other locals the loop gives values or tests hold nothing there.
    for test in &tests {
        names.number(&test.place);
    }
    for (target, _) in blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(assigned)
    {
        if usable(target) {
            names.number(target);
        }
    }
    at_entry.resize(names.locals.len(), None);
    let number = |place: &str| names.numbers.get(place).copied();
    let effects = blocks
        .iter()
        .map(|block| {
            let effect = |instruction| Effect {
                changed: changed_roots(instruction)
                    .into_iter()
                    .filter_map(number)
                    .collect(),
                made: made(instruction, &number),
            };
            block.instructions.iter().map(effect).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    // What is known on the edge from `block` to `next`, given what is
    // known at the end of `block`.
    let leave = |block: &BasicBlock, next: &str, mut known: Known| {
        for test in &tests {
            if test.block == block.label && test.then_label == next {
                let slot = &mut known[names.numbers[test.place.as_str()] as usize];
                Rc::make_mut(slot.get_or_insert_default()).hold_below(names.bound(&test.bound));
            }
        }
        known
    };
    let positions = blocks
        .iter()
        .enumerate()
        .map(|(at, block)| (block.label.as_str(), at))
        .collect::<HashMap<_, _>>();
    let mut at_start = blocks
        .iter()
        .map(|block| {
            let entered = region.entries.iter().any(|(_, to)| *to == block.label);
            entered.then(|| at_entry.clone())
        })
        .collect::<Vec<Option<Known>>>();
    let mut pending = (0..blocks.len()).collect::<Vec<_>>();
    while let Some(at) = pending.pop() {
        let Some(mut known) = at_start[at].clone() else {
            continue;
        };
        for effect in &effects[at] {
            step(&mut known, effect);
        }
        for next in super::direct_terminator_successors(&blocks[at].terminator) {
            let Some(&to) = positions.get(next) else {
                continue;
            };
            let arriving = leave(blocks[at], next, known.clone());
            let merged = match &at_start[to] {
                None => arriving,
                Some(existing) => existing
                    .iter()
                    .zip(&arriving)
                    .map(|(held, arriving)| {
                        let (held, arriving) = (held.as_ref()?, arriving.as_ref()?);
                        let fact = held.either(arriving);
                        if fact == **held {
                            return Some(held.clone());
                        }
                        (!fact.is_empty()).then(|| Rc::new(fact))
                    })
                    .collect(),
            };
            if at_start[to].as_ref() != Some(&merged) {
                at_start[to] = Some(merged);
                if !pending.contains(&to) {
                    pending.push(to);
                }
            }
        }
    }

    let mut guards = BTreeSet::new();
    let mut covered = HashSet::new();
    let mut sums = Vec::new();
    for ((block, effects), start) in blocks.iter().zip(&effects).zip(at_start) {
        let Some(mut known) = start else {
            continue;
        };
        for (position, instruction) in block.instructions.iter().enumerate() {
            // The guards that hold every index of the access at least
            // zero and below a bound that is at most the length.
            let needed = index_operands(instruction, &region.list).and_then(|indexes| {
                let mut needed = BTreeSet::new();
                for index in indexes {
                    let fact = known[number(plain_local(index)?)? as usize].as_ref()?;
                    let (bound, below) = fact.below.first()?;
                    let least = fact.least.as_ref()?;
                    needed.extend(least.iter().chain(&**below).map(|&held| names.guard(held)));
                    needed.insert(RangeGuard::Within {
                        bound: RangeBound::Place(names.bounds[*bound as usize].to_string()),
                        distance: 0,
                    });
                }
                Some(needed)
            });
            if let Some(needed) = needed {
                covered.insert((block.label.clone(), position));
                guards.extend(needed);
            }
            if let Some(needed) = step(&mut known, &effects[position]) {
                let needed = needed.iter().map(|&held| names.guard(held));
                sums.push((needed.collect::<Vec<_>>(), block.label.clone(), position));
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
