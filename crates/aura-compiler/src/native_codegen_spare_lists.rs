//! Empty lists a loop makes from the list it dropped.
//!
//! A loop that builds a new list each pass and drops the one before it
//! (`following = []` ... `current = following`) asks the runtime for a box
//! and hands one back each time round. The box it hands back is, nearly
//! always, an unshared list of scalars with storage: exactly what the
//! next `[]` of the same type would grow into. So the function keeps one
//! such box in a variable of its own, emptied, instead of releasing it,
//! and the next `[]` of that type takes it.
//!
//! The box is kept only when it is what an empty literal of the type
//! makes, but for its storage:
//!
//! - It still has the shape the literal's own tag gave it. The runtime
//!   clears a box's shape on every write and on every change of its name,
//!   so the box has the tag's name and element type.
//! - The function holds its only reference.
//! - It has room. A list has room only while it is confined to its thread,
//!   keeps unboxed scalars, and shares its storage with no other value.
//!   Generated code may lower the length of such a list in place, as a
//!   `pop` does, and scalars need no drop, so storing a length of 0
//!   empties it.
//!
//! Any other box is released as before, and a `[]` that finds no kept box
//! calls the runtime as before. The kept box stays linked in the task's
//! ledger with the one reference the function holds, so a failure frees
//! it with the task's other references, and every return releases it.

use std::collections::{HashMap, HashSet};

use crate::mir::{Instruction, MirFunction, Rvalue};
use crate::sema::Type;

/// The lists of one function that take part (see the module
/// documentation): one element type, and the locals whose release keeps
/// the box.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct SpareListPlan {
    /// The element type of the empty literals that take the kept box.
    pub(super) element: Type,
    /// The locals of that list type released in a loop that also makes
    /// an empty list of the type.
    pub(super) released: HashSet<String>,
}

/// The plan for `function`, when a loop of it both releases a local list
/// and makes an empty list of the same type. `element_of` gives the
/// element type of a local that holds a list of scalars native code keeps
/// unboxed, and `successors` the blocks each block jumps to.
pub(super) fn spare_list_plan(
    function: &MirFunction,
    element_of: impl Fn(&str) -> Option<Type>,
    successors: &HashMap<&str, Vec<&str>>,
) -> Option<SpareListPlan> {
    let reaches = |from: &str, to: &str| {
        let mut seen = HashSet::new();
        let mut pending = successors.get(from).cloned().unwrap_or_default();
        while let Some(block) = pending.pop() {
            if block == to {
                return true;
            }
            if seen.insert(block) {
                pending.extend(successors.get(block).into_iter().flatten().copied());
            }
        }
        false
    };
    // Each empty literal with the type of the local it is assigned to.
    let literals = function
        .blocks
        .iter()
        .flat_map(|block| {
            block
                .instructions
                .iter()
                .map(move |instruction| (block, instruction))
        })
        .filter_map(|(block, instruction)| match instruction {
            Instruction::Assign {
                target,
                value: Rvalue::VecLiteral { elements, .. },
            } if elements.is_empty() => Some((block.label.as_str(), element_of(target)?)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let (_, element) = literals.first()?.clone();
    let released = function
        .blocks
        .iter()
        .flat_map(|block| {
            block
                .instructions
                .iter()
                .map(move |instruction| (block, instruction))
        })
        .filter_map(|(block, instruction)| match instruction {
            Instruction::Release { place } if element_of(place).as_ref() == Some(&element) => {
                let label = block.label.as_str();
                literals
                    .iter()
                    .any(|(made, made_element)| {
                        *made_element == element && reaches(made, label) && reaches(label, made)
                    })
                    .then(|| place.clone())
            }
            _ => None,
        })
        .collect::<HashSet<_>>();
    (!released.is_empty()).then_some(SpareListPlan { element, released })
}

#[cfg(test)]
#[path = "native_codegen_spare_lists_tests.rs"]
mod tests;
