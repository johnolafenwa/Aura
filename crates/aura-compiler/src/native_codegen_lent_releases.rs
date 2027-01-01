//! Ends the lends of a call before the releases that follow it.
//!
//! The ownership pass releases what a call used last right after the call,
//! so `objects[id].put(key, value)` releases `key` before it ends the lend of
//! the element. The passes that keep a lent value where it lies look for the
//! call and its `EndLend`s side by side. A release of anything else can wait
//! for the ends: they put back what was lent and run none of the program's
//! code, and a hook the release runs cannot reach a lent place, which the
//! function holds. So the releases move behind them.

use super::nested_reads::root;
use super::*;

pub(super) fn end_lends_first(module: &mut MirModule) {
    for function in module.functions.iter_mut().chain(module.top_level.as_mut()) {
        for block in &mut function.blocks {
            let mut start = 0;
            while let Some(found) = block.instructions[start..]
                .iter()
                .position(|instruction| matches!(instruction, Instruction::Release { .. }))
            {
                start += found;
                start += end_first(&mut block.instructions[start..]);
            }
        }
    }
}

/// Moves the releases `instructions` start with behind the `EndLend`s that
/// follow them, unless one of them ends a place or a temporary of those.
/// Returns how many instructions that was.
fn end_first(instructions: &mut [Instruction]) -> usize {
    let releases = instructions
        .iter()
        .take_while(|instruction| matches!(instruction, Instruction::Release { .. }))
        .count();
    let (released, rest) = instructions.split_at(releases);
    let mut lent = HashSet::new();
    let ends = rest
        .iter()
        .map_while(|instruction| match instruction {
            Instruction::EndLend { place, temp, .. } => Some([root(place), root(temp)]),
            _ => None,
        })
        .map(|names| lent.extend(names))
        .count();
    let apart = released.iter().all(
        |release| matches!(release, Instruction::Release { place } if !lent.contains(root(place))),
    );
    if apart {
        instructions[..releases + ends].rotate_left(releases);
    }
    releases + ends
}

#[cfg(test)]
#[path = "native_codegen_lent_releases_tests.rs"]
mod tests;
