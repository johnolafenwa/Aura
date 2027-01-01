//! Peels each pass of a short counted loop into code of its own.
//!
//! A loop such as `for step in range(4):` whose body tests `step` reaches
//! LLVM as a header, a counter, and a body that branches on the counter.
//! LLVM unrolls such a loop only when it can count its passes, and it
//! counts them only while the loop keeps the shape it was written in. A
//! body whose `continue`s and calls change different locals on different
//! ways back to the header can lose that shape before the unroller runs:
//! the loop then runs as written, testing the counter in every pass and
//! keeping the values each pass works out in memory.
//!
//! That is what a call does to a short loop: LLVM inlines the callee
//! before it unrolls, and a callee with a loop of its own, such as the
//! sift-up of a heap push, joins its exits to the loop's ways back. A
//! loop that calls nothing keeps its shape, and LLVM unrolls it as the
//! emitter asks (see `FunctionBackend::unroll_loop`).
//!
//! This pass, which runs on native code's copy of the module, writes the
//! loop's first passes out as code of their own, one copy of the loop's
//! blocks per pass. Copy `k` runs pass `k`: its header tests the counter
//! as the loop's does, its ways out of the loop leave as the loop's do,
//! and its ways back to the header go on to the header of copy `k + 1`,
//! or, from the last copy, to the loop itself. The way into the loop goes
//! to the header of copy 0.
//!
//! Each copy runs the same instructions as the pass of the loop it stands
//! for, so the program does the same work in the same order whatever the
//! counter holds: a loop that runs fewer passes leaves from a copy's
//! header, and one that runs more goes on in the loop. Where the counter
//! starts at a constant, LLVM knows its value in each copy, settles each
//! test of it, and drops the loop, which the counter then never enters.
//!
//! A loop qualifies when it is counted (see `bounded_safepoints`), runs at
//! most [`PEEL_PASSES`] passes, calls a function, holds no loop of its own, lies in no other
//! loop counted a few times (which LLVM unrolls whole when it is small,
//! and whose inner loops it unrolls as they are), and holds only plain
//! instructions: assignments of values,
//! arithmetic, calls of functions, and reads and writes of scalar list
//! elements, which keep nothing from one pass to the next but locals. A
//! loop that reads or writes elements at its counter, or at a value worked
//! out from it, is left as it is: it checks those accesses once, where it
//! is entered (see `range_loops`), and peeled it would check each. The
//! temporaries the loop alone names get a name of their own in each copy,
//! so each temporary is still assigned in one place. The copies leave out
//! the loop's safepoints: they are not a loop, and the loop keeps its own.
//! Only the ways into the loop's header move to the copies; the loop
//! keeps every block, so a way into it past its header still runs it as
//! it always has.

use std::collections::{HashMap, HashSet};

use super::range_loops::{changes, terminator_changes};
use crate::mir::ownership::relabel;
use crate::mir::{
    instruction_place_mentions, terminator_place_mentions, BasicBlock, CallTarget, Instruction,
    MirArg, MirFunction, MirModule, Operand, Rvalue, Terminator,
};
use crate::runtime_ops::{FunctionOp, ListOp, RuntimeOp};

/// The most passes of a loop that are peeled.
pub(super) const PEEL_PASSES: i128 = 8;

/// The most instructions the copies of one loop add.
pub(super) const PEEL_INSTRUCTIONS: usize = 512;

/// Peels the short counted loops of every function of `module`.
pub(super) fn peel_short_loops(module: &mut MirModule) {
    for function in &mut module.functions {
        peel_function(function);
    }
}

/// Peels the loops of `function` one at a time, each found anew in the
/// blocks the last one left.
pub(super) fn peel_function(function: &mut MirFunction) {
    let mut peeled = HashSet::new();
    while let Some(found) = next_loop(function, &peeled) {
        peeled.insert(found.header.clone());
        peel(function, &found);
    }
}

/// A loop to peel.
#[derive(Debug)]
struct PeeledLoop {
    header: String,
    blocks: HashSet<String>,
    passes: usize,
}

fn next_loop(function: &MirFunction, peeled: &HashSet<String>) -> Option<PeeledLoop> {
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
    // Each set of blocks, and whether it lies in a loop counted a few times.
    let mut work = vec![(
        function
            .blocks
            .iter()
            .map(|block| (block.label.as_str(), ()))
            .collect::<HashMap<_, _>>(),
        false,
    )];
    while let Some((nodes, inside_short)) = work.pop() {
        for component in super::list_snapshots::strongly_connected(&nodes, &successors) {
            let cyclic = component.len() > 1
                || component
                    .iter()
                    .any(|label| successors[label].contains(label));
            if !cyclic {
                continue;
            }
            let size = function
                .blocks
                .iter()
                .filter(|block| component.contains(block.label.as_str()))
                .map(|block| block.instructions.len())
                .sum::<usize>();
            let counted =
                super::bounded_safepoints::counted_loop(function, &component, &successors, true);
            let short =
                counted.is_some_and(|(_, runs)| runs <= super::list_snapshots::FEW_PASSES as i128);
            let entered = |label: &str| {
                label == function.entry
                    || function.blocks.iter().any(|block| {
                        !component.contains(block.label.as_str())
                            && successors[block.label.as_str()].contains(&label)
                    })
            };
            if !inside_short {
                if let Some(found) = qualifies(function, &component, &successors, size, peeled) {
                    return Some(found);
                }
            }
            work.push((
                component
                    .iter()
                    .filter(|label| {
                        counted.is_none_or(|(header, _)| **label != header) && !entered(label)
                    })
                    .map(|label| (*label, ()))
                    .collect(),
                inside_short || short,
            ));
        }
    }
    None
}

/// The loop `component` to peel, when it qualifies (see the module
/// documentation).
fn qualifies(
    function: &MirFunction,
    component: &HashSet<&str>,
    successors: &HashMap<&str, Vec<&str>>,
    size: usize,
    peeled: &HashSet<String>,
) -> Option<PeeledLoop> {
    let (header, runs) =
        super::bounded_safepoints::counted_loop(function, component, successors, false)?;
    let passes = usize::try_from(runs).ok().filter(|passes| {
        *passes > 0 && runs <= PEEL_PASSES && passes.saturating_mul(size) <= PEEL_INSTRUCTIONS
    })?;
    let blocks = function
        .blocks
        .iter()
        .filter(|block| component.contains(block.label.as_str()))
        .collect::<Vec<_>>();
    let plain = blocks
        .iter()
        .all(|block| block.instructions.iter().all(plain_instruction));
    let calls = blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Name(_),
                        ..
                    },
                    ..
                }
            )
        });
    if peeled.contains(header) || !plain || !calls || indexes_by_counter(&blocks, header) {
        return None;
    }
    Some(PeeledLoop {
        header: header.to_string(),
        blocks: component.iter().map(|label| label.to_string()).collect(),
        passes,
    })
}

/// Whether a copy of `instruction` in another block runs as it does: it
/// keeps nothing but the locals it assigns.
pub(super) fn plain_instruction(instruction: &Instruction) -> bool {
    match instruction {
        Instruction::Safepoint | Instruction::SourceLocation { .. } | Instruction::Eval { .. } => {
            true
        }
        Instruction::Assign { value, .. } => matches!(
            value,
            Rvalue::Use(_)
                | Rvalue::Unary { .. }
                | Rvalue::Binary { .. }
                | Rvalue::Cast { .. }
                | Rvalue::Call {
                    callee: CallTarget::Name(_),
                    ..
                }
                | Rvalue::Call {
                    callee: CallTarget::Runtime {
                        op: RuntimeOp::List(
                            ListOp::Len | ListOp::IndexScalar(_) | ListOp::SetIndexScalar(_)
                        ) | RuntimeOp::Function(
                            FunctionOp::Abs | FunctionOp::Min | FunctionOp::Max
                        ),
                        ..
                    },
                    ..
                }
        ),
        _ => false,
    }
}

/// Whether an element access in `blocks`, the loop headed by `header`,
/// names its counter or a value worked out from it. The loop checks such
/// an access once, where it is entered (see `range_loops`): peeled, each
/// copy would check its own.
fn indexes_by_counter(blocks: &[&BasicBlock], header: &str) -> bool {
    let Some(Terminator::Branch {
        condition: Operand::Place(condition),
        ..
    }) = blocks
        .iter()
        .find(|block| block.label == header)
        .map(|block| &block.terminator)
    else {
        return false;
    };
    let counter = blocks
        .iter()
        .filter(|block| block.label == header)
        .flat_map(|block| &block.instructions)
        .find_map(|instruction| match instruction {
            Instruction::Assign {
                target,
                value:
                    Rvalue::Binary {
                        left: Operand::Place(counter),
                        ..
                    },
            } if target == condition => Some(counter.as_str()),
            _ => None,
        });
    let Some(counter) = counter else {
        return false;
    };
    let reads = |operand: &Operand, derived: &HashSet<&str>| {
        matches!(operand, Operand::Place(place) | Operand::MovePlace(place)
            if derived.contains(root(place)))
    };
    let mut derived = HashSet::from([counter]);
    loop {
        let before = derived.len();
        for instruction in blocks.iter().flat_map(|block| &block.instructions) {
            let Instruction::Assign { target, value } = instruction else {
                continue;
            };
            let from_counter = match value {
                Rvalue::Use(operand)
                | Rvalue::Unary { value: operand, .. }
                | Rvalue::Cast { value: operand, .. } => reads(operand, &derived),
                Rvalue::Binary { left, right, .. } => {
                    reads(left, &derived) || reads(right, &derived)
                }
                Rvalue::Call { args, .. } => args.iter().any(|arg| reads(&arg.value, &derived)),
                _ => false,
            };
            if from_counter {
                derived.insert(root(target));
            }
        }
        if derived.len() == before {
            break;
        }
    }
    blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Runtime {
                            op: RuntimeOp::List(ListOp::IndexScalar(_) | ListOp::SetIndexScalar(_)),
                            ..
                        },
                        args,
                        ..
                    },
                    ..
                } if args.iter().any(|arg| reads(&arg.value, &derived))
            )
        })
}

/// The local a place names.
fn root(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap_or(place)
}

/// The temporaries only the blocks `inside` names.
pub(super) fn own_temporaries(
    function: &MirFunction,
    inside: &impl Fn(&str) -> bool,
) -> HashSet<String> {
    let mut own = HashSet::new();
    for block in function.blocks.iter().filter(|block| inside(&block.label)) {
        let mut mentions = Vec::new();
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::Assign { target, .. } = instruction {
                mentions.push(target);
            }
        }
        mentions.extend(terminator_place_mentions(&block.terminator));
        own.extend(
            mentions
                .into_iter()
                .map(root)
                .filter(|local| local.starts_with("%t"))
                .map(str::to_string),
        );
    }
    for block in function.blocks.iter().filter(|block| !inside(&block.label)) {
        let mut mentions = Vec::new();
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut mentions);
        }
        mentions.extend(terminator_place_mentions(&block.terminator));
        own.retain(|local| {
            !mentions.iter().any(|place| root(place) == local)
                && !block
                    .instructions
                    .iter()
                    .any(|instruction| changes(instruction, local))
                && !terminator_changes(&block.terminator, local)
        });
    }
    own
}

fn peel(function: &mut MirFunction, found: &PeeledLoop) {
    let header = found.header.as_str();
    let inside = |label: &str| found.blocks.contains(label);
    let own = own_temporaries(function, &inside);
    let label = |name: &str, pass: usize| format!("{name}#peel{pass}");
    let mut copies = Vec::new();
    for pass in 0..found.passes {
        let renamed = own
            .iter()
            .map(|local| (local.clone(), label(local, pass)))
            .collect::<HashMap<_, _>>();
        for block in function.blocks.iter().filter(|block| inside(&block.label)) {
            let mut copy = BasicBlock {
                label: label(&block.label, pass),
                instructions: block
                    .instructions
                    .iter()
                    .filter(|instruction| !matches!(instruction, Instruction::Safepoint))
                    .cloned()
                    .collect(),
                terminator: block.terminator.clone(),
            };
            for instruction in &mut copy.instructions {
                rename_instruction(instruction, &renamed);
            }
            retarget(&mut copy.terminator, |target| {
                if !inside(target) {
                    target.to_string()
                } else if target == header {
                    if pass + 1 < found.passes {
                        label(header, pass + 1)
                    } else {
                        header.to_string()
                    }
                } else {
                    label(target, pass)
                }
            });
            if let Terminator::Branch { condition, .. } = &mut copy.terminator {
                rename_operand(condition, &renamed);
            }
            copies.push(copy);
        }
        for local in &own {
            if let Some(typed) = function
                .local_types
                .iter()
                .find(|typed| typed.name == *local)
            {
                let mut typed = typed.clone();
                typed.name = renamed[local].clone();
                function.local_types.push(typed);
            }
        }
    }
    for block in function
        .blocks
        .iter_mut()
        .filter(|block| !found.blocks.contains(&block.label))
    {
        retarget(&mut block.terminator, |target| {
            if target == header {
                label(header, 0)
            } else {
                target.to_string()
            }
        });
    }
    let at = function
        .blocks
        .iter()
        .position(|block| block.label == header)
        .unwrap_or(function.blocks.len());
    function.blocks.splice(at..at, copies);
}

/// Points each block `terminator` jumps to at `to(block)`.
pub(super) fn retarget(terminator: &mut Terminator, to: impl Fn(&str) -> String) {
    relabel(terminator, |label| *label = to(label));
}

fn rename_place(place: &mut String, renamed: &HashMap<String, String>) {
    let local = root(place);
    if let Some(name) = renamed.get(local) {
        *place = format!("{name}{}", &place[local.len()..]);
    }
}

pub(super) fn rename_operand(operand: &mut Operand, renamed: &HashMap<String, String>) {
    if let Operand::Place(place) | Operand::MovePlace(place) = operand {
        rename_place(place, renamed);
    }
}

/// Renames the locals of `instruction`, one [`plain_instruction`] passes,
/// a release, a lend, or a fact about an index.
pub(super) fn rename_instruction(instruction: &mut Instruction, renamed: &HashMap<String, String>) {
    match instruction {
        Instruction::Assign { target, value } => {
            rename_place(target, renamed);
            match value {
                Rvalue::Use(operand)
                | Rvalue::Unary { value: operand, .. }
                | Rvalue::Cast { value: operand, .. } => rename_operand(operand, renamed),
                Rvalue::Binary { left, right, .. } => {
                    rename_operand(left, renamed);
                    rename_operand(right, renamed);
                }
                Rvalue::Call { callee, args, .. } => {
                    if let CallTarget::Runtime {
                        receiver,
                        receiver_place,
                        ..
                    } = callee
                    {
                        if let Some(receiver) = receiver {
                            rename_operand(receiver, renamed);
                        }
                        if let Some(place) = receiver_place {
                            rename_place(place, renamed);
                        }
                    }
                    for MirArg {
                        value,
                        writeback_place,
                        ..
                    } in args
                    {
                        rename_operand(value, renamed);
                        if let Some(place) = writeback_place {
                            rename_place(place, renamed);
                        }
                    }
                }
                _ => {}
            }
        }
        Instruction::Eval { value } => rename_operand(value, renamed),
        Instruction::Release { place } => rename_place(place, renamed),
        Instruction::Lend { place, temp, .. } | Instruction::EndLend { place, temp, .. } => {
            rename_place(place, renamed);
            rename_place(temp, renamed);
        }
        Instruction::IndexInRange { list, index } => {
            rename_place(list, renamed);
            rename_place(index, renamed);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "native_codegen_peeled_loops_tests.rs"]
mod tests;
