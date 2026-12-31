//! Finds the loans each `try` still holds when it returns an error.
//!
//! A `return` ends its loans with `EndLoan` instructions before it leaves,
//! but a `try` leaves from the middle of a block, and the `EndLoan`s that
//! follow it run only when it succeeds. A loan of a dictionary entry may
//! own the box of its key or a box that stands in for the entry, so the
//! error return has to give those back itself.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::mir::{terminator_successors, Instruction, MirFunction, Rvalue};

use super::FunctionCompiler;

/// The loans live at each `try` of `function`, by the local it assigns.
/// A `try` that holds no loan is left out.
pub(super) fn loans_at_tries(function: &MirFunction) -> HashMap<String, Vec<String>> {
    let mut held = HashMap::new();
    let has_try = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| try_target(instruction).is_some());
    if !has_try {
        return held;
    }
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), block))
        .collect::<HashMap<_, _>>();
    // Every path into a block holds the same loans, which MIR validation
    // checks, so the first path to reach one settles it.
    let mut reached = HashSet::from([function.entry.as_str()]);
    let mut pending = vec![(function.entry.as_str(), BTreeSet::<&str>::new())];
    while let Some((label, mut loans)) = pending.pop() {
        let Some(block) = blocks.get(label) else {
            continue;
        };
        for instruction in &block.instructions {
            match instruction {
                Instruction::BeginLoan { loan, .. }
                | Instruction::BeginElementLoan { loan, .. }
                | Instruction::BeginReturnedLoan { loan, .. }
                | Instruction::Reborrow { loan, .. }
                | Instruction::ReborrowElement { loan, .. } => {
                    loans.insert(loan);
                }
                Instruction::EndLoan { loan } | Instruction::ReturnLoan { loan, .. } => {
                    loans.remove(loan.as_str());
                }
                _ => {
                    if let Some(target) = try_target(instruction).filter(|_| !loans.is_empty()) {
                        held.insert(
                            target.to_string(),
                            loans.iter().map(|loan| (*loan).to_string()).collect(),
                        );
                    }
                }
            }
        }
        for next in terminator_successors(&block.terminator) {
            if reached.insert(next) {
                pending.push((next, loans.clone()));
            }
        }
    }
    held
}

fn try_target(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::Assign {
            target,
            value: Rvalue::Try { .. },
        } => Some(target),
        _ => None,
    }
}

impl FunctionCompiler<'_> {
    /// Gives back what the loans of the `try` that is returning its error
    /// own. The success path still holds them, so the maps keep them.
    pub(super) fn end_loans_of_failed_try(&mut self) {
        for loan in std::mem::take(&mut self.failing_try_loans) {
            self.release_loan_boxes(&loan);
            self.release_view_copy(&loan);
        }
    }
}
