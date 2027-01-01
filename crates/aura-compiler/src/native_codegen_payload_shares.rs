//! Finds the payload reads of a `match mut` that share the payload's box.
//!
//! `match mut value:` with `case Value.Array(items):` reads `items` out of
//! the variant into a temporary, runs the arm on it, then builds the variant
//! again and stores it back. A read that copied the payload left the list's
//! storage shared between the variant and the arm, so the arm's first write
//! copied every element. A read found here takes a reference to the
//! variant's own box instead: the arm changes the list where it lies, and
//! the write back stores what is already there.
//!
//! The variant changes as the arm runs, not when it ends, so the read shares
//! only when nothing can tell: from the read until the write back, no
//! instruction names the scrutinee, what it is a loan of, or any place that
//! overlaps either, except to test and read its other payloads. A place a
//! cleanup may reach after a trap is never shared, since the cleanup would
//! see the arm's change. The runtime shares the box only of a variant that
//! nothing else holds, and copies any other payload (see
//! `aura_direct_share_payload`).

use std::collections::{HashMap, HashSet};

use crate::mir::{
    instruction_place_mentions, mir_place_paths_overlap, terminator_place_mentions, BasicBlock,
    Instruction, MirFunction, Operand, Rvalue, Terminator,
};

/// One payload read of a place.
struct PayloadRead<'f> {
    block: usize,
    instruction: usize,
    target: &'f str,
    scrutinee: &'f str,
    variant: &'f str,
    index: usize,
}

/// The temporaries `function` reads a payload into to change it and write
/// it back, which may share the payload's box.
pub(super) fn shared_payload_reads(function: &MirFunction) -> HashSet<String> {
    let reads = payload_reads(function);
    if reads.is_empty() {
        return HashSet::new();
    }
    let loans = loan_sources(function);
    let blocks = function
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.label.as_str(), index))
        .collect::<HashMap<_, _>>();
    let cleanups = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::PushCleanup { place, .. } => Some(place.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    reads
        .iter()
        .filter(|read| rebuilds(function, read))
        .filter(|read| {
            let Some(places) = reached_places(read.scrutinee, &loans) else {
                return false;
            };
            let overlaps = |mention: &str| {
                places
                    .iter()
                    .any(|place| mir_place_paths_overlap(place, mention))
            };
            !cleanups.iter().any(|place| overlaps(place))
                && unseen_until_written(function, &blocks, read, &overlaps)
        })
        .map(|read| read.target.to_string())
        .collect()
}

fn payload_reads(function: &MirFunction) -> Vec<PayloadRead<'_>> {
    let mut reads = Vec::new();
    for (block, body) in function.blocks.iter().enumerate() {
        for (instruction, step) in body.instructions.iter().enumerate() {
            if let Instruction::Assign {
                target,
                value:
                    Rvalue::VariantPayload {
                        scrutinee: Operand::Place(scrutinee),
                        variant_name,
                        index,
                    },
            } = step
            {
                reads.push(PayloadRead {
                    block,
                    instruction,
                    target,
                    scrutinee,
                    variant: variant_name,
                    index: *index,
                });
            }
        }
    }
    reads
}

/// The place each loan is of, or `None` for a loan begun more than once or
/// one a call returned.
fn loan_sources(function: &MirFunction) -> HashMap<&str, Option<&str>> {
    let mut sources = HashMap::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let (loan, source) = match instruction {
            Instruction::BeginLoan { loan, source, .. }
            | Instruction::BeginElementLoan { loan, source, .. } => (loan, Some(source.as_str())),
            Instruction::Reborrow { loan, parent, .. }
            | Instruction::ReborrowElement { loan, parent, .. } => (loan, Some(parent.as_str())),
            Instruction::BeginReturnedLoan { loan, .. } => (loan, None),
            _ => continue,
        };
        sources
            .entry(loan.as_str())
            .and_modify(|known| *known = None)
            .or_insert(source);
    }
    sources
}

/// `place`, and every place the loans it lies in reach it through.
fn reached_places<'f>(
    place: &'f str,
    loans: &HashMap<&'f str, Option<&'f str>>,
) -> Option<Vec<&'f str>> {
    let mut places = vec![place];
    let mut current = place;
    while let Some(source) = loans.get(current.split('.').next().unwrap_or(current)) {
        let source = (*source)?;
        if places.contains(&source) {
            return None;
        }
        places.push(source);
        current = source;
    }
    Some(places)
}

/// Whether the function builds the variant `read` reads again from the
/// temporary it fills, or from the local the temporary is bound to.
fn rebuilds(function: &MirFunction, read: &PayloadRead<'_>) -> bool {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let mut names = vec![read.target];
    names.extend(instructions().filter_map(|instruction| match instruction {
        Instruction::Assign {
            target,
            value: Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)),
        } if source == read.target => Some(target.as_str()),
        _ => None,
    }));
    instructions().any(|instruction| {
        matches!(
            instruction,
            Instruction::Assign {
                value: Rvalue::EnumVariant { variant_name, payloads, .. },
                ..
            } if variant_name == read.variant
                && matches!(
                    payloads.get(read.index),
                    Some(Operand::Place(payload) | Operand::MovePlace(payload))
                        if names.contains(&payload.as_str())
                )
        )
    })
}

/// Whether every path from `read` reaches a write of the scrutinee, or the
/// end of its loan, before anything else names a place that `overlaps` it.
fn unseen_until_written(
    function: &MirFunction,
    blocks: &HashMap<&str, usize>,
    read: &PayloadRead<'_>,
    overlaps: &dyn Fn(&str) -> bool,
) -> bool {
    let mut pending = vec![(read.block, read.instruction + 1)];
    let mut seen = HashSet::new();
    let mut mentions = Vec::new();
    while let Some((index, start)) = pending.pop() {
        let block: &BasicBlock = &function.blocks[index];
        let mut written = false;
        for instruction in &block.instructions[start..] {
            mentions.clear();
            instruction_place_mentions(instruction, &mut mentions);
            match instruction {
                Instruction::Assign {
                    target,
                    value:
                        Rvalue::VariantPayload {
                            scrutinee: Operand::Place(place),
                            ..
                        },
                } if place == read.scrutinee => {
                    if overlaps(target) {
                        return false;
                    }
                    continue;
                }
                Instruction::Assign { target, .. } if target == read.scrutinee => {
                    written = !mentions.iter().any(|mention| overlaps(mention));
                    if !written {
                        return false;
                    }
                }
                // The write back of a parameter or local lets go of the old
                // variant first, with the variant built again already.
                Instruction::Release { place } if place == read.scrutinee => continue,
                Instruction::WriteLoan { loan, .. } if loan == read.scrutinee => {
                    let named = mentions.iter().filter(|mention| overlaps(mention)).count();
                    if named > 1 {
                        return false;
                    }
                    written = true;
                }
                Instruction::EndLoan { loan } if loan == read.scrutinee => written = true,
                Instruction::Assign { target, .. } if overlaps(target) => return false,
                _ if mentions.iter().any(|mention| overlaps(mention)) => return false,
                _ => {}
            }
            if written {
                break;
            }
        }
        if written {
            continue;
        }
        let tests = matches!(
            &block.terminator,
            Terminator::Match { scrutinee: Operand::Place(place), .. } if place == read.scrutinee
        );
        if !tests
            && terminator_place_mentions(&block.terminator)
                .into_iter()
                .any(overlaps)
        {
            return false;
        }
        for successor in super::direct_terminator_successors(&block.terminator) {
            let Some(next) = blocks.get(successor) else {
                return false;
            };
            if seen.insert(*next) {
                pending.push((*next, 0));
            }
        }
    }
    true
}

#[cfg(test)]
#[path = "native_codegen_payload_shares_tests.rs"]
mod tests;
