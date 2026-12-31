//! Reads of a dictionary's entries, stated in the form that finds the
//! entry once and copies only what is used.
//!
//! `match seen.get(page): case Lookup.Found(pair)` with a value that is a
//! tuple of numbers made a box for the tuple in the entry, then a `Lookup`
//! around it, and took both apart again. `match seen.lookup(page)` of the
//! same dict lowers to a `contains_key` test whose found side begins with
//! `seen[page]`, which generated code turns into one probe and a read of
//! the numbers where they lie (see `native_codegen_entry_reads.rs`).
//! [`state_entry_reads`] gives the `get` that form.
//!
//! `cells[cell] += 1` with a key of numbers reads the entry and then stores
//! it, and each looked the key up. It becomes a mutable loan of the entry,
//! which is found once, or by the `cell in cells` test before it.
//!
//! Both happen only when nothing else reads what the first step made. The
//! failures stay as they were: a `get` has none, and a loan of a missing
//! key reports what `items[code]` does, at the same place.
//!
//! It runs on validated MIR: the emitter alone reads what it makes.

use std::collections::{HashMap, HashSet};

use super::inline_lends::Program;
use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions, MirLocalType};

/// The start of the names of the locals [`state_entry_reads`] makes.
const LOCAL_PREFIX: &str = "%read";

pub(super) fn state_entry_reads(module: &mut MirModule) {
    if module.ownership != crate::mir::MirOwnership::Explicit {
        return;
    }
    let rewrites = {
        let program = Program::of(module);
        module
            .functions
            .iter()
            .chain(module.top_level.iter())
            .map(|function| rewrite(&program, function))
            .collect::<Vec<_>>()
    };
    for (function, rewrite) in module
        .functions
        .iter_mut()
        .chain(module.top_level.as_mut())
        .zip(rewrites)
    {
        if let Some(rewritten) = rewrite {
            *function = rewritten;
        }
    }
}

fn rewrite(program: &Program<'_>, function: &MirFunction) -> Option<MirFunction> {
    let reads = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(
                dict_read(instruction),
                Some(DictRead {
                    op: DictOp::Get | DictOp::GetInt64 | DictOp::Index,
                    ..
                })
            )
        });
    if !reads {
        return None;
    }
    let mut rewritten = function.clone();
    let mut made = 0;
    let mut changed = update_in_place(program, &mut rewritten, &mut made);
    while test_before_read(program, &mut rewritten, &mut made) {
        changed = true;
    }
    changed.then(|| {
        rewritten
            .local_types
            .sort_by(|left, right| left.name.cmp(&right.name));
        rewritten
    })
}

/// A lookup in a dict held in a local or lent to a temporary.
struct DictRead<'a> {
    target: &'a str,
    op: DictOp,
    map: &'a str,
    args: &'a [MirArg],
}

fn dict_read(instruction: &Instruction) -> Option<DictRead<'_>> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Dict(op),
                        receiver: Some(Operand::Place(map)),
                        ..
                    },
                args,
                ..
            },
    } = instruction
    else {
        return None;
    };
    (!map.contains('.')).then_some(DictRead {
        target,
        op: *op,
        map,
        args,
    })
}

fn root(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap_or(place)
}

/// How often `function` names each local, its own assignments included.
fn mentions(function: &MirFunction) -> HashMap<String, usize> {
    let mut counts = HashMap::<String, usize>::new();
    let mut count = |place: &str| *counts.entry(root(place).to_string()).or_default() += 1;
    for block in &function.blocks {
        for instruction in &block.instructions {
            let mut places = Vec::new();
            instruction_place_mentions(instruction, &mut places);
            if let Instruction::Assign { target, .. } = instruction {
                places.push(target);
            }
            places.into_iter().for_each(&mut count);
        }
        terminator_place_mentions(&block.terminator)
            .into_iter()
            .for_each(&mut count);
    }
    counts
}

fn is_scalar(program: &Program<'_>, ty: &Type) -> bool {
    matches!(
        direct_type(ty, program.classes()),
        Some(DirectType::Scalar(kind)) if kind.direct_kind().is_some()
    )
}

/// The `Lend` before `at` and the `EndLend` after it that lend `map` to the
/// instruction there alone, as the place they lend.
fn lent_around<'a>(instructions: &'a [Instruction], at: usize, map: &str) -> Option<&'a str> {
    let Some(Instruction::Lend { place, temp, .. }) = at
        .checked_sub(1)
        .and_then(|before| instructions.get(before))
    else {
        return None;
    };
    let Some(Instruction::EndLend { temp: ended, .. }) = instructions.get(at + 1) else {
        return None;
    };
    (temp == map && ended == map).then_some(place)
}

/// Turns each `cells[cell] += 1` of an `int64` under a key of numbers into
/// a read and a write through one loan of the entry.
fn update_in_place(program: &Program<'_>, function: &mut MirFunction, made: &mut usize) -> bool {
    let counts = mentions(function);
    let mut blocks = function.blocks.clone();
    let mut locals = Vec::new();
    for block in &mut blocks {
        let mut at = 0;
        while at < block.instructions.len() {
            let loan = format!("{LOCAL_PREFIX}{made}");
            let update = entry_update(program, function, &counts, &block.instructions, at, loan);
            if let Some((instructions, local)) = update {
                *made += 1;
                locals.push(local);
                block.instructions = instructions;
            }
            at += 1;
        }
    }
    let changed = !locals.is_empty();
    function.blocks = blocks;
    function.local_types.extend(locals);
    changed
}

/// `instructions` with the entry the read at `at` reads, and a later store
/// under the same key replaces, updated through `loan`.
fn entry_update(
    program: &Program<'_>,
    function: &MirFunction,
    counts: &HashMap<String, usize>,
    instructions: &[Instruction],
    at: usize,
    loan: String,
) -> Option<(Vec<Instruction>, MirLocalType)> {
    let read = dict_read(&instructions[at])?;
    let (DictOp::Index, [key, line, column]) = (read.op, read.args) else {
        return None;
    };
    let (Operand::Place(key), Operand::Int(line), Operand::Int(column)) =
        (&key.value, &line.value, &column.value)
    else {
        return None;
    };
    let lent = lent_around(instructions, at, read.map);
    if key.contains('.') || (lent.is_none() && read.map.starts_with('%')) {
        return None;
    }
    let source = lent.unwrap_or(read.map);
    let Some(Type::Named(name, types)) = program.place_type(function, source) else {
        return None;
    };
    let ("dict", [key_ty, value_ty]) = (name.as_str(), types.as_slice()) else {
        return None;
    };
    if *value_ty != Type::named("int64") || !program.is_words(key_ty) {
        return None;
    }
    let lends = usize::from(lent.is_some());
    let after = at + 1 + lends;
    let stored = (after..instructions.len())
        .find(|&next| !computes(&instructions[next], key, root(source)))?;
    let store_at = stored + usize::from(matches!(instructions[stored], Instruction::Lend { .. }));
    let store = dict_read(instructions.get(store_at)?)?;
    let (DictOp::SetIndex, [stored_key, value, ..]) = (store.op, store.args) else {
        return None;
    };
    let same_place = match lent_around(instructions, store_at, store.map) {
        Some(place) => store_at != stored && place == source,
        None => store_at == stored && lent.is_none() && store.map == source,
    };
    let Operand::Place(value) = &value.value else {
        return None;
    };
    if !same_place
        || !matches!(&stored_key.value, Operand::Place(name) | Operand::MovePlace(name) if name == key)
        || counts.get(store.target) != Some(&1)
    {
        return None;
    }
    // The loan begins the block when only copies of the key come before it,
    // where a test of the same key finds the entry for it.
    let start = at - lends;
    let mut selector = key.as_str();
    let mut begins_at = start;
    for (before, instruction) in instructions[..start].iter().enumerate().rev() {
        match instruction {
            Instruction::Assign {
                target,
                value: Rvalue::Use(Operand::Place(from)),
            } if target == selector && !from.contains('.') => {
                selector = from;
                begins_at = before;
            }
            Instruction::SourceLocation { .. } => {}
            _ => break,
        }
    }
    if instructions[..begins_at]
        .iter()
        .any(|instruction| !matches!(instruction, Instruction::SourceLocation { .. }))
    {
        (selector, begins_at) = (key, start);
    }
    let mut rewritten = Vec::with_capacity(instructions.len() + 1);
    rewritten.push(Instruction::BeginElementLoan {
        loan: loan.clone(),
        source: source.to_string(),
        selector: Operand::Place(selector.to_string()),
        projection: String::new(),
        mutable: true,
        span: Span {
            line: usize::try_from(*line).ok()?,
            column: usize::try_from(*column).ok()?,
        },
        checked: true,
        proved: false,
    });
    rewritten.extend_from_slice(&instructions[begins_at..start]);
    rewritten.push(Instruction::ReadLoan {
        target: read.target.to_string(),
        loan: loan.clone(),
    });
    rewritten.extend_from_slice(&instructions[after..stored]);
    rewritten.push(Instruction::WriteLoan {
        loan: loan.clone(),
        value: Rvalue::Use(Operand::Place(value.clone())),
    });
    rewritten.push(Instruction::EndLoan { loan: loan.clone() });
    rewritten.extend_from_slice(&instructions[store_at + 1 + lends..]);
    rewritten.splice(0..0, instructions[..begins_at].iter().cloned());
    let ty = value_ty.clone();
    Some((rewritten, MirLocalType { name: loan, ty }))
}

/// Whether `instruction` computes a number from others, and so may run
/// while an entry of the dict in the local `dict` is lent, and leaves `key`
/// as it is.
fn computes(instruction: &Instruction, key: &str, dict: &str) -> bool {
    let mut names = Vec::new();
    instruction_place_mentions(instruction, &mut names);
    if names.iter().any(|name| root(name) == dict) {
        return false;
    }
    match instruction {
        Instruction::SourceLocation { .. } => true,
        Instruction::Assign {
            target,
            value:
                Rvalue::Use(Operand::Place(_) | Operand::Int(_))
                | Rvalue::Binary { .. }
                | Rvalue::Unary { .. }
                | Rvalue::Cast { .. },
        } => root(target) != key && root(target) != dict,
        _ => false,
    }
}

/// Gives one `match` on a `get` of a tuple of numbers the form of a test
/// and a read. Returns whether it found one.
fn test_before_read(program: &Program<'_>, function: &mut MirFunction, made: &mut usize) -> bool {
    let counts = mentions(function);
    let mut predecessors = HashMap::<&str, usize>::from([(function.entry.as_str(), 1)]);
    for block in &function.blocks {
        for successor in super::elements::successors(&block.terminator) {
            *predecessors.entry(successor).or_default() += 1;
        }
    }
    let found = function
        .blocks
        .iter()
        .enumerate()
        .find_map(|(index, _)| matched_get(program, function, &counts, &predecessors, index));
    let Some(MatchedGet {
        block,
        at,
        lent,
        found,
        missing,
        passed,
    }) = found
    else {
        return false;
    };
    let test = &mut function.blocks[block];
    let Instruction::Assign { target, value } = &mut test.instructions[at] else {
        unreachable!("the match reads a call's result");
    };
    let target = target.clone();
    let mut read = value.clone();
    let Rvalue::Call {
        callee: CallTarget::Runtime { op, .. },
        ..
    } = value
    else {
        unreachable!("the match reads a call's result");
    };
    *op = RuntimeOp::Dict(match op {
        RuntimeOp::Dict(DictOp::GetInt64) => DictOp::ContainsKeyInt64,
        _ => DictOp::ContainsKey,
    });
    test.terminator = Terminator::Branch {
        condition: Operand::Place(target.clone()),
        then_label: found.clone(),
        else_label: missing.clone(),
    };
    let temp = lent.as_ref().map(|_| {
        *made += 1;
        format!("{LOCAL_PREFIX}{}", *made - 1)
    });
    if let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op,
                receiver,
                receiver_place,
            },
        args,
        ..
    } = &mut read
    {
        *op = RuntimeOp::Dict(DictOp::Index);
        for _ in 0..2 {
            // The test found the key, so no failure names this place.
            args.push(MirArg {
                name: None,
                value: Operand::Int(0),
                writeback_place: None,
            });
        }
        if let Some(temp) = &temp {
            *receiver = Some(Operand::Place(temp.clone()));
            *receiver_place = Some(temp.clone());
        }
    }
    for block in &mut function.blocks {
        if passed.contains(&block.label) {
            block.terminator = Terminator::Goto(missing.clone());
        }
        if block.label == found {
            let Some(Instruction::Assign { value, .. }) = block.instructions.first_mut() else {
                unreachable!("the found side reads the payload");
            };
            *value = read.clone();
            if let (Some(place), Some(temp)) = (&lent, &temp) {
                let lend = |begins: bool| {
                    let (place, temp, mutable) = (place.clone(), temp.clone(), false);
                    if begins {
                        Instruction::Lend {
                            place,
                            temp,
                            mutable,
                        }
                    } else {
                        Instruction::EndLend {
                            place,
                            temp,
                            mutable,
                        }
                    }
                };
                block.instructions.insert(1, lend(false));
                block.instructions.insert(0, lend(true));
            }
        }
    }
    let map_type = lent
        .as_ref()
        .and_then(|place| program.place_type(function, place));
    if let (Some(name), Some(ty)) = (temp, map_type) {
        function.local_types.push(MirLocalType { name, ty });
    }
    for local in &mut function.local_types {
        if local.name == target {
            local.ty = Type::named("bool");
        }
    }
    true
}

/// A `get` whose `Lookup` only the `match` after it takes apart.
struct MatchedGet {
    block: usize,
    /// The place of the call in its block.
    at: usize,
    /// The place lent to the call's receiver.
    lent: Option<String>,
    /// The side of `Found`, which begins with a read of the payload, and
    /// that of `Missing`.
    found: String,
    missing: String,
    /// The empty blocks between, which only test the other variant.
    passed: HashSet<String>,
}

fn matched_get(
    program: &Program<'_>,
    function: &MirFunction,
    counts: &HashMap<String, usize>,
    predecessors: &HashMap<&str, usize>,
    index: usize,
) -> Option<MatchedGet> {
    let block = &function.blocks[index];
    let last = block.instructions.len().checked_sub(1)?;
    let at = match &block.instructions[last] {
        Instruction::EndLend { .. } => last.checked_sub(1)?,
        _ => last,
    };
    let read = dict_read(&block.instructions[at])?;
    if !matches!(read.op, DictOp::Get | DictOp::GetInt64) {
        return None;
    }
    let [MirArg {
        value: Operand::Place(key),
        writeback_place: None,
        ..
    }] = read.args
    else {
        return None;
    };
    let lent = lent_around(&block.instructions, at, read.map).map(str::to_string);
    if (at != last) != lent.is_some() || (lent.is_none() && read.map.starts_with('%')) {
        return None;
    }
    let Some(Type::Named(name, types)) =
        program.place_type(function, lent.as_deref().unwrap_or(read.map))
    else {
        return None;
    };
    let ("dict", [_, Type::Tuple(elements)]) = (name.as_str(), types.as_slice()) else {
        return None;
    };
    if elements.is_empty() || !elements.iter().all(|element| is_scalar(program, element)) {
        return None;
    }
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), block))
        .collect::<HashMap<_, _>>();
    // Each variant's side, through the tests that come before it.
    let mut sides = HashMap::<&str, &str>::new();
    let mut passed = HashSet::new();
    let mut tests = 0;
    let mut terminator = &block.terminator;
    loop {
        let Terminator::Match {
            scrutinee: Operand::Place(scrutinee),
            arms,
            otherwise,
        } = terminator
        else {
            return None;
        };
        if scrutinee != read.target {
            return None;
        }
        tests += 1;
        for arm in arms {
            match arm.variant_name.as_deref() {
                Some(variant @ ("Found" | "Missing")) if !arm.wildcard => {
                    sides.entry(variant).or_insert(&arm.label);
                }
                _ => return None,
            }
        }
        if sides.len() == 2 {
            break;
        }
        let next = blocks.get(otherwise.as_str())?;
        let tests_again = matches!(
            &next.terminator,
            Terminator::Match { scrutinee: Operand::Place(place), .. } if place == read.target
        );
        if tests_again
            && next.instructions.is_empty()
            && predecessors.get(otherwise.as_str()) == Some(&1)
            && passed.insert(otherwise.clone())
        {
            terminator = &next.terminator;
            continue;
        }
        if tests_again {
            return None;
        }
        for variant in ["Found", "Missing"] {
            sides.entry(variant).or_insert(otherwise);
        }
        break;
    }
    let (found, missing) = (sides["Found"], sides["Missing"]);
    let Some(Instruction::Assign {
        value:
            Rvalue::VariantPayload {
                scrutinee: Operand::Place(scrutinee),
                index: 0,
                ..
            },
        target,
    }) = blocks.get(found)?.instructions.first()
    else {
        return None;
    };
    // The call, each test, and the one read of the payload.
    let taken_apart = scrutinee == read.target
        && target != key
        && found != missing
        && predecessors.get(found) == Some(&1)
        && counts.get(read.target) == Some(&(tests + 2));
    taken_apart.then(|| MatchedGet {
        block: index,
        at,
        lent,
        found: found.to_string(),
        missing: missing.to_string(),
        passed,
    })
}

#[cfg(test)]
#[path = "native_codegen_entry_forms_tests.rs"]
mod tests;
