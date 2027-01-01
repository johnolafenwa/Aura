//! Reads a compiled constant once in a function that reads it in a loop.
//!
//! A module constant the compiler worked out is a box the runtime makes
//! from the program's data on the first read and keeps until the program
//! ends. Every read asks the runtime for it. In a loop such as a CRC-32,
//! which looks up a table for each byte, that call costs more than the
//! lookup, and the table is a new temporary in each pass, so the loop
//! cannot keep the address and length of its elements in registers (see
//! `list_snapshots`).
//!
//! This pass, which runs on native code's copy of the module, reads such a
//! constant where the function begins and has the loop use that local.
//! Nobody can tell the difference: a compiled constant has no initializer
//! that runs, never changes, and is never freed, so it needs no reference
//! of the loop's own. A constant whose initializer runs as the program
//! starts is read where it always was.
//!
//! A collection or `str` is read once when the loop only calls operations
//! on it. A tuple of scalars is read once whatever the loop does with it,
//! because each use copies it.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::list_snapshots::strongly_connected;
use crate::mir::{
    instruction_place_mentions, terminator_place_mentions, CallTarget, Instruction, MirFunction,
    MirLocalType, MirModule, Operand, Rvalue,
};
use crate::sema::Type;

/// What the name of each local this pass adds starts with.
const LOCAL: &str = "%constant";

/// How a loop may use a constant of a type for it to be read once.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    /// A frozen box, used only as the receiver of an operation.
    Boxed,
    /// A tuple of scalars, copied by each use.
    Copied,
}

fn kind(ty: &Type) -> Option<Kind> {
    match ty {
        Type::Named(name, _) => match name.as_str() {
            "list" | "dict" | "set" | "str" => Some(Kind::Boxed),
            _ => None,
        },
        Type::Tuple(items) if items.iter().all(is_scalar) => Some(Kind::Copied),
        _ => None,
    }
}

fn is_scalar(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if args.is_empty() && matches!(
        name.as_str(),
        "int8" | "int16" | "int32" | "int64" | "uint8" | "uint16" | "uint32" | "uint64"
            | "bool" | "float32" | "float64"
    ))
}

/// Reads each compiled constant that a loop of `module` reads once.
pub(super) fn read_once(module: &mut MirModule) {
    let constants = module
        .constants
        .iter()
        .filter(|constant| constant.frozen.is_some())
        .filter_map(|constant| Some((constant.key.as_str(), (kind(&constant.ty)?, &constant.ty))))
        .collect::<HashMap<_, _>>();
    if constants.is_empty() {
        return;
    }
    for function in &mut module.functions {
        read_once_in(function, &constants);
    }
}

fn read_once_in(function: &mut MirFunction, constants: &HashMap<&str, (Kind, &Type)>) {
    let looping = looping_blocks(function);
    // Each temporary a loop reads a constant into, with the constant.
    let mut reads = BTreeMap::<String, (String, String)>::new();
    let mut assigned = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let Instruction::Assign { target, value } = instruction else {
                continue;
            };
            *assigned.entry(target).or_default() += 1;
            let Rvalue::ModuleConstant { key, initializer } = value else {
                continue;
            };
            if target.starts_with('%')
                && constants.contains_key(key.as_str())
                && looping.contains(&block.label)
            {
                reads.insert(target.clone(), (key.clone(), initializer.clone()));
            }
        }
    }
    reads.retain(|temp, (key, _)| {
        constants[key.as_str()].0 == Kind::Copied
            || (assigned[temp.as_str()] == 1 && only_receives(function, temp))
    });
    if reads.is_empty() {
        return;
    }
    // One local for each constant, however many places read it.
    let mut locals = BTreeMap::<String, (String, String)>::new();
    for (key, initializer) in reads.values() {
        let next = locals.len();
        locals
            .entry(key.clone())
            .or_insert_with(|| (format!("{LOCAL}{next}"), initializer.clone()));
    }
    for block in &mut function.blocks {
        block.instructions.retain_mut(|instruction| {
            if let Instruction::Assign { target, value } = instruction {
                if let (Some((key, _)), Rvalue::ModuleConstant { .. }) =
                    (reads.get(target), &*value)
                {
                    *value = Rvalue::Use(Operand::Place(locals[key].0.clone()));
                    return constants[key.as_str()].0 == Kind::Copied;
                }
            }
            if let Instruction::Release { place } = instruction {
                return !reads
                    .get(place)
                    .is_some_and(|(key, _)| constants[key.as_str()].0 == Kind::Boxed);
            }
            if let Some((receiver, place)) = receiver_of(instruction) {
                if let Some((key, _)) = reads
                    .get(receiver.as_str())
                    .filter(|(key, _)| constants[key.as_str()].0 == Kind::Boxed)
                {
                    receiver.clone_from(&locals[key].0);
                    if let Some(place) = place {
                        place.clone_from(&locals[key].0);
                    }
                }
            }
            true
        });
    }
    let entry = function
        .blocks
        .iter_mut()
        .find(|block| block.label == function.entry)
        .expect("a function has its entry block");
    let mut first = Vec::new();
    for (key, (local, initializer)) in locals {
        function.local_types.push(MirLocalType {
            name: local.clone(),
            ty: constants[key.as_str()].1.clone(),
        });
        first.push(Instruction::Assign {
            target: local,
            value: Rvalue::ModuleConstant { key, initializer },
        });
    }
    entry.instructions.splice(0..0, first);
}

/// The labels of the blocks that lie in a loop.
fn looping_blocks(function: &MirFunction) -> HashSet<String> {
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
    let nodes = successors.keys().map(|label| (*label, ())).collect();
    strongly_connected(&nodes, &successors)
        .into_iter()
        .filter(|component| {
            component.len() > 1
                || component
                    .iter()
                    .any(|label| successors[label].contains(label))
        })
        .flatten()
        .map(str::to_string)
        .collect()
}

/// The local a runtime operation is called on, and the place it names.
fn receiver_of(instruction: &mut Instruction) -> Option<(&mut String, Option<&mut String>)> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            receiver: Some(Operand::Place(receiver)),
                            receiver_place,
                            ..
                        },
                    ..
                },
            ..
        } => Some((receiver, receiver_place.as_mut())),
        Instruction::IndexInRange { list, .. } => Some((list, None)),
        _ => None,
    }
}

/// Whether `function` uses the temporary `temp` only to call operations on
/// it, and releases it.
fn only_receives(function: &MirFunction, temp: &str) -> bool {
    let names = |mention: &&str| {
        *mention == temp
            || mention
                .strip_prefix(temp)
                .is_some_and(|rest| rest.starts_with(['.', '[']))
    };
    function.blocks.iter().all(|block| {
        !terminator_place_mentions(&block.terminator)
            .iter()
            .any(names)
            && block.instructions.iter().all(|instruction| {
                let mut mentions = Vec::new();
                instruction_place_mentions(instruction, &mut mentions);
                let count = mentions.iter().filter(|mention| names(mention)).count();
                match instruction {
                    _ if count == 0 => true,
                    Instruction::Release { place } => place == temp,
                    Instruction::IndexInRange { list, .. } => list == temp && count == 1,
                    Instruction::Assign { target, value } => match value {
                        Rvalue::ModuleConstant { .. } => target == temp,
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    receiver: Some(Operand::Place(receiver)),
                                    receiver_place,
                                    ..
                                },
                            ..
                        } => {
                            let place = receiver_place.as_deref() == Some(temp);
                            receiver == temp && count == 1 + usize::from(place)
                        }
                        _ => false,
                    },
                    _ => false,
                }
            })
    })
}

#[cfg(test)]
#[path = "native_codegen_constant_reads_tests.rs"]
mod tests;
