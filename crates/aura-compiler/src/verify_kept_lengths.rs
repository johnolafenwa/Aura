//! What a loop's writes leave of the lengths of a list and of its rows
//! (ADR-0416).
//!
//! A loop makes every local it writes unknown at its header. A write such
//! as `a[i][j] = v` changes one element of one row: it cannot add or remove
//! a row, or make a row longer or shorter. So when every write of a list in
//! a loop is such a write, the list has the length it had on entry, and so
//! does each of its rows.
//!
//! Each write is described by the place it goes to and by how many levels
//! of list there keep their lengths. `a.append(row)` keeps none, `a[i] =
//! row` keeps the length of `a`, and `a[i][j] = v` keeps the length of `a`
//! and those of its rows. A write this module does not recognize keeps
//! none.

use std::collections::{BTreeMap, BTreeSet};

use super::{block_effects, join_path, root_of, set_in, Exec, State, Store, Val};
use crate::mir::{BasicBlock, Instruction};
use crate::runtime_ops::{ListOp, RuntimeOp};

/// How the loans of a function begin, by the loan's name.
type Begins<'m> = BTreeMap<&'m str, Vec<&'m Instruction>>;

fn begins(blocks: &[BasicBlock]) -> Begins<'_> {
    let mut begins = Begins::new();
    for instruction in blocks.iter().flat_map(|block| &block.instructions) {
        if let Instruction::BeginLoan { loan, .. }
        | Instruction::BeginElementLoan { loan, .. }
        | Instruction::BeginReturnedLoan { loan, .. }
        | Instruction::Reborrow { loan, .. }
        | Instruction::ReborrowElement { loan, .. } = instruction
        {
            begins.entry(loan).or_default().push(instruction);
        }
    }
    begins
}

/// The loans that begin in the blocks `body`.
pub(super) fn begun_in(blocks: &[BasicBlock], body: &BTreeSet<usize>) -> BTreeSet<String> {
    body.iter()
        .flat_map(|&block| begins(std::slice::from_ref(&blocks[block])).into_keys())
        .map(str::to_string)
        .collect()
}

/// The writes of a loop by place, each with the number of levels of list at
/// that place that keep their lengths.
#[derive(Default)]
struct Kept(BTreeMap<String, usize>);

impl Kept {
    fn add(&mut self, place: String, levels: usize) {
        let slot = self.0.entry(place).or_insert(levels);
        *slot = levels.min(*slot);
    }

    /// Adds a write to `place` that keeps `levels` levels of list there,
    /// following the loan `place` may start at to what it borrows. `through`
    /// holds the loans already followed.
    fn write(&mut self, begins: &Begins<'_>, place: &str, levels: usize, through: &[&str]) {
        let root = root_of(place);
        let Some(starts) = begins.get(root) else {
            self.add(place.to_string(), levels);
            return;
        };
        let rest = place[root.len()..].trim_start_matches('.');
        if through.contains(&root) {
            // A view that moves along what it borrows. Its first beginning
            // was followed already, to a source this write may not be at.
            for source in starts.iter().map(|start| source_of(start)) {
                self.whole(begins, source);
            }
            return;
        }
        let through: Vec<&str> = through.iter().copied().chain([root]).collect();
        for start in starts {
            match start {
                Instruction::BeginLoan { source, .. } => {
                    self.write(begins, &join_path(source, rest), levels, &through);
                }
                Instruction::Reborrow {
                    parent, projection, ..
                } => {
                    let place = join_path(parent, &join_path(projection, rest));
                    self.write(begins, &place, levels, &through);
                }
                Instruction::BeginElementLoan {
                    source, projection, ..
                }
                | Instruction::ReborrowElement {
                    parent: source,
                    projection,
                    ..
                } => {
                    // The elements stay as many. What a field of an element
                    // holds is not one more level of the list.
                    let whole = projection.is_empty() && rest.is_empty();
                    let levels = if whole { levels + 1 } else { 1 };
                    self.write(begins, source, levels, &through);
                }
                other => self.whole(begins, source_of(other)),
            }
        }
    }

    /// Adds a write that may replace all of each local `place` reaches.
    fn whole(&mut self, begins: &Begins<'_>, place: &str) {
        let mut seen = BTreeSet::new();
        let mut work = vec![root_of(place)];
        while let Some(root) = work.pop() {
            if !seen.insert(root) {
                continue;
            }
            match begins.get(root) {
                Some(starts) => work.extend(starts.iter().map(|start| root_of(source_of(start)))),
                None => self.add(root.to_string(), 0),
            }
        }
    }

    /// The places whose own length every write keeps, with the number of
    /// levels kept. A write to a place that holds or is inside another one
    /// says nothing about the other, so neither is kept.
    fn places(&self) -> impl Iterator<Item = (&str, usize)> {
        let inside = |inner: &str, outer: &str| {
            inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with('.'))
        };
        self.0
            .iter()
            .filter(move |(place, levels)| {
                **levels > 0
                    && !self
                        .0
                        .keys()
                        .any(|other| inside(other, place) || inside(place, other))
            })
            .map(|(place, levels)| (place.as_str(), *levels))
    }
}

/// The place a loan's first instruction borrows from.
fn source_of(start: &Instruction) -> &str {
    match start {
        Instruction::BeginLoan { source, .. } | Instruction::BeginElementLoan { source, .. } => {
            source
        }
        Instruction::BeginReturnedLoan { origin, .. } => origin,
        Instruction::Reborrow { parent, .. } | Instruction::ReborrowElement { parent, .. } => {
            parent
        }
        _ => unreachable!("only instructions that begin a loan are kept"),
    }
}

/// Whether `op` leaves its list as long as it was: it writes elements where
/// they are, or puts them in another order.
pub(super) fn keeps_length(op: RuntimeOp) -> bool {
    matches!(
        op,
        RuntimeOp::List(
            ListOp::Set
                | ListOp::SetIndex
                | ListOp::SetIndexScalar(_)
                | ListOp::Swap
                | ListOp::Reverse
                | ListOp::Sort
                | ListOp::SortByKeys
                | ListOp::Permute
        )
    )
}

impl Exec<'_> {
    /// Gives each list the loop only writes elements of the length it had
    /// on entry, in the state `havoc` of any arrival at the loop's header,
    /// and gives its rows theirs when the loop writes only their elements.
    pub(super) fn kept_lengths(
        &mut self,
        body: &BTreeSet<usize>,
        entry: &State,
        havoc: &mut State,
    ) {
        let blocks = &self.function.blocks;
        let begins = begins(blocks);
        let mut kept = Kept::default();
        for &block in body {
            block_effects(&blocks[block], true, &mut |place, levels| {
                kept.write(&begins, place, levels, &[]);
            });
        }
        for (place, levels) in kept.places() {
            let mut segments = place.split('.');
            let root = segments.next().unwrap_or(place);
            let path: Vec<&str> = segments.collect();
            // A closure that captures the local may write it in any way.
            if self.captured.contains(root) || entry.is_view(root) || havoc.is_view(root) {
                continue;
            }
            let (Some(before), Some(after)) = (entry.env.get(root), havoc.env.get(root)) else {
                continue;
            };
            let at = |value: &Val| {
                path.iter().try_fold(value.clone(), |value, segment| {
                    self.project(&value, segment)
                })
            };
            let (
                Some(Val::List {
                    len, data: before, ..
                }),
                Some(Val::List { data, elem, .. }),
            ) = (at(before), at(after))
            else {
                continue;
            };
            let data = match (before, data) {
                (Some(Store::Lists(lens, _)), Some(Store::Lists(_, rows))) if levels > 1 => {
                    Some(Store::Lists(lens, rows))
                }
                (_, data) => data,
            };
            let list = Val::List { len, data, elem };
            let mut value = after.clone();
            if path.is_empty() {
                value = list;
            } else if !set_in(&mut value, &path, list) {
                continue;
            }
            havoc.env.insert(root.to_string(), value);
        }
    }
}
