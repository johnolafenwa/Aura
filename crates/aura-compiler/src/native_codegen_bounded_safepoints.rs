//! Finds the functions whose loop safepoints can never yield.
//!
//! In a program that starts tasks, every loop passes a safepoint on each
//! pass. Native code counts the passes down from
//! `NATIVE_LOOP_SAFEPOINT_INTERVAL`, which it sets where the function
//! begins, and yields when the count reaches zero (see
//! `Instruction::Safepoint` in `compile_instruction`). A call that passes
//! its safepoints fewer times than that never yields, so the count is
//! work for nothing: `for _ in range(16)` in a helper a worker task calls
//! pays a decrement and a branch on each pass, and keeps LLVM from
//! unrolling the loop.
//!
//! A call passes a safepoint at most this many times:
//!
//! - **Outside a loop.** A block on no cycle of the control flow graph
//!   runs at most once per call.
//! - **In a counted loop.** Each strongly connected component of the
//!   graph is entered at most once per call: a way from its exit back to
//!   its entry would be a cycle through it. A component qualifies when
//!   one block of it, the header, branches out of the loop unless
//!   `counter < bound`, the rest of the component holds no cycle of its
//!   own, and every way from the header back to it advances the counter.
//!   The counter is a local nothing reaches but plain reads and
//!   assignments (see `range_loops::escapes`); the loop changes it only
//!   by adding a positive constant, and the function sets it outside the
//!   loop only to constants. The bound is a constant, or such a local the
//!   function sets only to constants. Each pass but the last then raises
//!   the counter by at least the least step, from at least the least
//!   start, and stays below the greatest bound, so the header takes its
//!   way into the loop at most `(bound - start) / step` times, rounded
//!   up, and each block of the loop runs at most twice more than that.
//!
//! When the sum over all safepoints is below the interval, native code
//! keeps no count and the safepoints compile to nothing. The program
//! behaves exactly as before: the yield they would have made never came.

use std::collections::{HashMap, HashSet};

use crate::ast::{BinaryOp, UnaryOp};
use crate::mir::{Instruction, MirFunction, Operand, Rvalue, Terminator};

use super::range_loops::{changes, escapes, int_constant, terminator_changes};

/// The most locals a bound follows through copies to its constants.
const MAX_COPIES: usize = 8;

/// Whether no call of `function` passes its safepoints `limit` times.
pub(super) fn safepoints_never_yield(function: &MirFunction, limit: u64) -> bool {
    let safepoints = |label: &str| -> u64 {
        function
            .blocks
            .iter()
            .find(|block| block.label == label)
            .map_or(0, |block| {
                block
                    .instructions
                    .iter()
                    .filter(|instruction| matches!(instruction, Instruction::Safepoint))
                    .count() as u64
            })
    };
    let nodes = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), ()))
        .collect::<HashMap<_, _>>();
    let successors = function
        .blocks
        .iter()
        .map(|block| {
            (
                block.label.as_str(),
                super::direct_terminator_successors(&block.terminator),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut total = 0u64;
    for component in super::list_snapshots::strongly_connected(&nodes, &successors) {
        let passes = component.iter().map(|label| safepoints(label)).sum::<u64>();
        if passes == 0 {
            continue;
        }
        let cyclic = component.len() > 1
            || component
                .iter()
                .any(|label| successors[label].contains(label));
        let runs = if cyclic {
            match loop_runs(function, &component, &successors) {
                Some(runs) => runs,
                None => return false,
            }
        } else {
            1
        };
        total = total.saturating_add(passes.saturating_mul(runs));
        if total >= limit {
            return false;
        }
    }
    true
}

/// The most times a block of the loop `component` runs per call, when it
/// is a counted loop (see the module documentation).
fn loop_runs(
    function: &MirFunction,
    component: &HashSet<&str>,
    successors: &HashMap<&str, Vec<&str>>,
) -> Option<u64> {
    // The loop may be entered at a block past the header, which then
    // runs once more than the header's passes.
    counted_loop(function, component, successors, false)
        .and_then(|(_, passes)| u64::try_from(passes + 2).ok())
}

/// The headers of the loops of `function` counted at most `passes` times
/// whose blocks hold at most `size` instructions, as the module
/// documentation counts them but with loops inside them allowed: each
/// such loop's header takes its way into the loop at most `passes` times
/// per entry of the loop. A loop inside another is found the same way
/// among the other's blocks but its header and those it is entered at. Native code asks the optimizer to
/// unroll these loops, which then leaves no loop where it finds the count
/// (see `FunctionBackend::unroll_loop`).
pub(super) fn short_counted_loops(function: &MirFunction, passes: u64, size: usize) -> Vec<String> {
    let successors = function
        .blocks
        .iter()
        .map(|block| {
            (
                block.label.as_str(),
                super::direct_terminator_successors(&block.terminator),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut found = Vec::new();
    let mut work = vec![function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), ()))
        .collect::<HashMap<_, _>>()];
    while let Some(nodes) = work.pop() {
        for component in super::list_snapshots::strongly_connected(&nodes, &successors) {
            let cyclic = component.len() > 1
                || component
                    .iter()
                    .any(|label| successors[label].contains(label));
            if !cyclic {
                continue;
            }
            // The loops inside this one lie among its blocks but those it
            // is entered at, and its header.
            let counted = counted_loop(function, &component, &successors, true);
            let entered = |label: &str| {
                label == function.entry
                    || function.blocks.iter().any(|block| {
                        !component.contains(block.label.as_str())
                            && successors[block.label.as_str()].contains(&label)
                    })
            };
            work.push(
                component
                    .iter()
                    .filter(|label| {
                        counted.is_none_or(|(header, _)| **label != header) && !entered(label)
                    })
                    .map(|label| (*label, ()))
                    .collect(),
            );
            let Some((header, runs)) = counted else {
                continue;
            };
            let instructions = function
                .blocks
                .iter()
                .filter(|block| component.contains(block.label.as_str()))
                .map(|block| block.instructions.len())
                .sum::<usize>();
            if runs <= i128::from(passes) && instructions <= size {
                found.push(header.to_string());
            }
        }
    }
    found.sort();
    found
}

/// The header of the counted loop `component` and the most times the
/// header takes its way into the loop per entry of the loop. With
/// `nested`, the blocks past the header may hold loops of their own.
pub(super) fn counted_loop<'f>(
    function: &'f MirFunction,
    component: &HashSet<&str>,
    successors: &HashMap<&str, Vec<&str>>,
    nested: bool,
) -> Option<(&'f str, i128)> {
    let blocks = function
        .blocks
        .iter()
        .filter(|block| component.contains(block.label.as_str()))
        .collect::<Vec<_>>();
    blocks.iter().find_map(|header| {
        let Terminator::Branch {
            condition: Operand::Place(condition),
            then_label,
            else_label,
        } = &header.terminator
        else {
            return None;
        };
        if !component.contains(then_label.as_str())
            || component.contains(else_label.as_str())
            || then_label == &header.label
        {
            return None;
        }
        // The condition is the last value the header gives it, a compare
        // of the counter with the bound, unchanged up to the branch.
        let compare = header.instructions.iter().rposition(|instruction| {
            matches!(instruction, Instruction::Assign { target, .. } if target == condition)
        })?;
        let Instruction::Assign {
            value:
                Rvalue::Binary {
                    op: BinaryOp::Less,
                    left: Operand::Place(counter),
                    right: bound,
                    ..
                },
            ..
        } = &header.instructions[compare]
        else {
            return None;
        };
        let counter = counter.as_str();
        if header.instructions[compare + 1..]
            .iter()
            .any(|instruction| changes(instruction, condition) || changes(instruction, counter))
        {
            return None;
        }
        if escapes(function, counter) || function.params.iter().any(|p| p.name == counter) {
            return None;
        }
        // The counter: advanced in the loop, set to constants outside it.
        let mut step = None::<i64>;
        let mut start = None::<i64>;
        for block in &function.blocks {
            let inside = component.contains(block.label.as_str());
            if terminator_changes(&block.terminator, counter) {
                return None;
            }
            for instruction in &block.instructions {
                if !changes(instruction, counter) {
                    continue;
                }
                let value = match instruction {
                    Instruction::Assign { target, value } if target == counter => value,
                    _ => return None,
                };
                if inside {
                    let by = advance(value, counter).filter(|by| *by > 0)?;
                    step = Some(step.map_or(by, |least| least.min(by)));
                } else {
                    let set = constant_of(function, value, MAX_COPIES)?;
                    start = Some(start.map_or(set, |least| least.min(set)));
                }
            }
        }
        let (step, start) = (step?, start?);
        let bound = match bound {
            Operand::Place(place) => greatest_constant(function, place, MAX_COPIES)?,
            operand => int_constant(operand)?,
        };
        // Every way from the header back to it advances the counter, and
        // none of them is a cycle of its own.
        let rest = component
            .iter()
            .copied()
            .filter(|label| *label != header.label)
            .collect::<HashSet<_>>();
        if !nested && !acyclic(&rest, successors) {
            return None;
        }
        let advances = |label: &str| {
            blocks.iter().any(|block| {
                block.label == label
                    && block
                        .instructions
                        .iter()
                        .any(|instruction| changes(instruction, counter))
            })
        };
        let mut seen = HashSet::new();
        let mut work = vec![then_label.as_str()];
        while let Some(label) = work.pop() {
            if advances(label) || !seen.insert(label) {
                continue;
            }
            for next in &successors[label] {
                if *next == header.label.as_str() {
                    return None;
                }
                if rest.contains(next) {
                    work.push(next);
                }
            }
        }
        let span = i128::from(bound) - i128::from(start);
        let passes = if span <= 0 {
            0
        } else {
            (span + i128::from(step) - 1) / i128::from(step)
        };
        Some((header.label.as_str(), passes))
    })
}

/// The constant `value` adds to `counter`, for `counter + k` or `k +
/// counter`.
fn advance(value: &Rvalue, counter: &str) -> Option<i64> {
    let Rvalue::Binary {
        op: BinaryOp::Add,
        left,
        right,
        ..
    } = value
    else {
        return None;
    };
    match (left, right) {
        (Operand::Place(place), constant) | (constant, Operand::Place(place))
            if place == counter =>
        {
            int_constant(constant)
        }
        _ => None,
    }
}

/// The constant `value` is: a literal, a negated literal, or a copy of a
/// local the function sets only to one constant (see
/// [`greatest_constant`]).
fn constant_of(function: &MirFunction, value: &Rvalue, depth: usize) -> Option<i64> {
    match value {
        Rvalue::Use(Operand::Place(place)) => {
            let least = least_constant(function, place, depth)?;
            (greatest_constant(function, place, depth)? == least).then_some(least)
        }
        Rvalue::Use(operand) => int_constant(operand),
        // `range(-1, 2)` starts from the negated literal. A literal is
        // from 0 to the greatest `int64`, whose negation fits.
        Rvalue::Unary {
            op: UnaryOp::Neg,
            value,
            ..
        } => int_constant(value).map(|value| -value),
        _ => None,
    }
}

/// The greatest constant the local `place` holds, when the function sets it
/// only to constants and nothing else reaches it.
fn greatest_constant(function: &MirFunction, place: &str, depth: usize) -> Option<i64> {
    constants(function, place, depth)?.into_iter().max()
}

fn least_constant(function: &MirFunction, place: &str, depth: usize) -> Option<i64> {
    constants(function, place, depth)?.into_iter().min()
}

/// Every constant the function sets the local `place` to, when it sets it
/// to nothing else and nothing but plain reads and assignments reaches it.
fn constants(function: &MirFunction, place: &str, depth: usize) -> Option<Vec<i64>> {
    if depth == 0
        || place.contains(['.', '['])
        || escapes(function, place)
        || function.params.iter().any(|param| param.name == place)
    {
        return None;
    }
    let mut found = Vec::new();
    for block in &function.blocks {
        if terminator_changes(&block.terminator, place) {
            return None;
        }
        for instruction in &block.instructions {
            if !changes(instruction, place) {
                continue;
            }
            match instruction {
                Instruction::Assign { target, value } if target == place => {
                    found.push(constant_of(function, value, depth - 1)?);
                }
                _ => return None,
            }
        }
    }
    (!found.is_empty()).then_some(found)
}

/// Whether the graph of `nodes` with the edges of `successors` between
/// them has no cycle.
fn acyclic(nodes: &HashSet<&str>, successors: &HashMap<&str, Vec<&str>>) -> bool {
    // Kahn's algorithm: a graph with a cycle keeps nodes with entries.
    let mut entries = nodes
        .iter()
        .map(|node| (*node, 0usize))
        .collect::<HashMap<_, _>>();
    for node in nodes {
        for next in &successors[node] {
            if let Some(count) = entries.get_mut(next) {
                *count += 1;
            }
        }
    }
    let mut ready = entries
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(node, _)| *node)
        .collect::<Vec<_>>();
    let mut removed = 0;
    while let Some(node) = ready.pop() {
        removed += 1;
        for next in &successors[node] {
            if let Some(count) = entries.get_mut(next) {
                *count -= 1;
                if *count == 0 {
                    ready.push(next);
                }
            }
        }
    }
    removed == nodes.len()
}

#[cfg(test)]
#[path = "native_codegen_bounded_safepoints_tests.rs"]
mod tests;
