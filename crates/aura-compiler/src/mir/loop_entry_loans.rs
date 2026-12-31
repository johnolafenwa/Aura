//! Loops that change the elements of a list held in a dictionary.
//!
//! `for value in mut table[key]:` lends the element it is at, and to reach it
//! lends the entry of `table` first, once for every element. Each of those
//! loans looks `key` up again, although the loop never leaves the entry.
//!
//! [`hoist`] begins the loan of the entry once, before the loop, and ends it
//! where the loop is left. The loop has just read the list's length through
//! the same entry, so the entry exists and the earlier loan cannot fail, and
//! nothing in the loop may name the dictionary, so nobody can see that the
//! loan is alive between two elements.
//!
//! This runs on MIR the compiler made, before the ownership pass. The native
//! backend then finds the entry once for the whole loop (see
//! `native_codegen_entry_boxes.rs`).

use super::returned_views::{field_type, local_type, split_place};
use super::*;

pub(super) fn hoist(module: &mut MirModule) {
    let lends_elements = |function: &MirFunction| {
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| {
                matches!(
                    instruction,
                    Instruction::BeginElementLoan { mutable: true, .. }
                )
            })
    };
    let mut fields = None;
    for function in module.functions.iter_mut().chain(module.top_level.as_mut()) {
        if !lends_elements(function) {
            continue;
        }
        let fields = fields.get_or_insert_with(|| {
            module
                .classes
                .iter()
                .filter(|class| class.type_params.is_empty())
                .map(|class| (class.name.clone(), class.fields.clone()))
                .collect::<BTreeMap<_, _>>()
        });
        for block in 0..function.blocks.len() {
            if let Some(plan) = plan(function, block, fields) {
                apply(function, plan);
            }
        }
    }
}

/// How the loan that starts block `body` moves out of its loop.
struct Plan {
    body: usize,
    /// Where in `body` the loan and the key it is given are, in order.
    begin: Vec<usize>,
    /// The block that enters the loop.
    entry: usize,
    /// The blocks of the loop that end the loan before the next element.
    ends: Vec<usize>,
    loan: String,
    /// The ways out of the loop on which the loan had ended: the block, and
    /// the label it leaves for.
    left: Vec<(usize, String)>,
}

fn is_marker(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::SourceLocation { .. } | Instruction::SourceName { .. }
    )
}

fn mentions(instruction: &Instruction, name: &str) -> bool {
    let mut places = Vec::new();
    instruction_place_mentions(instruction, &mut places);
    if let Instruction::Assign { target, .. } = instruction {
        places.push(target);
    }
    places.iter().any(|place| split_place(place).0 == name)
}

/// The key the loan at `at` selects by: `selector`, or what the block put in
/// the temporary it names, with where it did.
fn selected<'a>(
    block: &'a BasicBlock,
    at: usize,
    selector: &'a Operand,
) -> (Option<usize>, &'a Operand) {
    let Operand::Place(name) = selector else {
        return (None, selector);
    };
    block.instructions[..at]
        .iter()
        .enumerate()
        .rev()
        .find_map(|(position, instruction)| match instruction {
            Instruction::Assign {
                target,
                value: Rvalue::Use(value),
            } if target == name && name.starts_with('%') => Some((Some(position), value)),
            _ => None,
        })
        .unwrap_or((None, selector))
}

fn plan(
    function: &MirFunction,
    body: usize,
    fields: &BTreeMap<String, Vec<MirClassField>>,
) -> Option<Plan> {
    let blocks = &function.blocks;
    let at = blocks[body]
        .instructions
        .iter()
        .position(|instruction| matches!(instruction, Instruction::BeginElementLoan { .. }))?;
    let Instruction::BeginElementLoan {
        loan,
        source,
        selector,
        projection,
        mutable: true,
        ..
    } = &blocks[body].instructions[at]
    else {
        return None;
    };
    let (root, path) = split_place(source);
    let is_dict = matches!(
        field_type(local_type(function, root)?, path, fields)?,
        Type::Named(name, _) if name == "dict"
    );
    if !is_dict || !projection.is_empty() {
        return None;
    }
    let (made, selector) = selected(&blocks[body], at, selector);
    let mut begin = made.into_iter().collect::<Vec<_>>();
    begin.push(at);
    if (0..at).any(|position| {
        !begin.contains(&position) && !is_marker(&blocks[body].instructions[position])
    }) {
        return None;
    }
    // The loop may read a number or a borrowed parameter. Any other text may
    // also be moved, so a loop that names it is left alone.
    let (key, plain_key) = match selector {
        Operand::Int(_) | Operand::String(_) => (None, true),
        Operand::Place(place) => (
            Some(split_place(place).0),
            local_type(function, place).is_some_and(|ty| *ty == Type::named("int64"))
                || function
                    .params
                    .iter()
                    .any(|param| param.name == *place && param.passing == MirReceiverKind::Borrow),
        ),
        _ => return None,
    };

    let index = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.label.as_str(), index))
        .collect::<BTreeMap<_, _>>();
    let successors = |block: usize| {
        terminator_successors(&blocks[block].terminator)
            .into_iter()
            .map(|label| index.get(label).copied())
            .collect::<Option<Vec<_>>>()
    };
    let mut before = vec![Vec::new(); blocks.len()];
    for block in 0..blocks.len() {
        for next in successors(block)? {
            before[next].push(block);
        }
    }
    let [header] = before[body].as_slice() else {
        return None;
    };
    // The loop: every block that leads back to the header without leaving
    // through it.
    let mut inside = BTreeSet::new();
    let reached = {
        let mut reached = BTreeSet::from([body]);
        let mut waiting = vec![body];
        while let Some(block) = waiting.pop() {
            for next in successors(block)? {
                if next != *header && reached.insert(next) {
                    waiting.push(next);
                }
            }
        }
        reached
    };
    let mut waiting = before[*header]
        .iter()
        .copied()
        .filter(|block| reached.contains(block))
        .collect::<Vec<_>>();
    while let Some(block) = waiting.pop() {
        if inside.insert(block) && block != body {
            waiting.extend(before[block].iter().copied());
        }
    }
    if !inside.contains(&body) || inside.contains(header) || !inside.is_subset(&reached) {
        return None;
    }
    let outside = before[*header]
        .iter()
        .copied()
        .filter(|block| !inside.contains(block))
        .collect::<Vec<_>>();
    let [entry] = outside.as_slice() else {
        return None;
    };
    if !matches!(blocks[*entry].terminator, Terminator::Goto(_)) {
        return None;
    }

    // The entry block read the entry, and nothing since could remove it.
    let known = (0..blocks[*entry].instructions.len())
        .rev()
        .find(|position| {
            let Instruction::BeginElementLoan {
                source: other,
                selector: key,
                projection,
                ..
            } = &blocks[*entry].instructions[*position]
            else {
                return false;
            };
            let (_, key) = selected(&blocks[*entry], *position, key);
            other == source
                && projection.is_empty()
                && match (key, selector) {
                    (Operand::Int(one), Operand::Int(other)) => one == other,
                    (Operand::String(one), Operand::String(other))
                    | (Operand::Place(one), Operand::Place(other)) => one == other,
                    _ => false,
                }
        })?;
    if blocks[*entry].instructions[known + 1..]
        .iter()
        .any(|instruction| mentions(instruction, root))
    {
        return None;
    }

    // Whether the loan is alive at the start of each block of the loop.
    let mut alive = BTreeMap::from([(body, false)]);
    let mut waiting = vec![body];
    let mut ends = BTreeSet::new();
    let mut left = Vec::new();
    while let Some(block) = waiting.pop() {
        let mut lives = alive[&block];
        for (position, instruction) in blocks[block].instructions.iter().enumerate() {
            if block == body && position == at {
                lives = true;
                continue;
            }
            match instruction {
                Instruction::EndLoan { loan: ended } if ended == loan => {
                    if !lives {
                        return None;
                    }
                    lives = false;
                    ends.insert(block);
                }
                Instruction::BeginElementLoan { loan: begun, .. } if begun == loan => return None,
                _ => {}
            }
        }
        for next in successors(block)? {
            if next == *header {
                if lives {
                    return None;
                }
            } else if !inside.contains(&next) {
                if !lives {
                    left.push((block, blocks[next].label.clone()));
                }
            } else {
                match alive.get(&next) {
                    None => {
                        alive.insert(next, lives);
                        waiting.push(next);
                    }
                    Some(known) if *known == lives => {}
                    Some(_) => return None,
                }
            }
        }
    }
    for next in successors(*header)? {
        if next != body {
            left.push((*header, blocks[next].label.clone()));
        }
    }
    if left.iter().any(|(block, _)| {
        !matches!(
            blocks[*block].terminator,
            Terminator::Goto(_) | Terminator::Branch { .. }
        )
    }) {
        return None;
    }

    // Nothing else in the loop names the dictionary or changes the key.
    for block in inside.iter().chain([header]) {
        for (position, instruction) in blocks[*block].instructions.iter().enumerate() {
            if *block == body && begin.contains(&position) {
                continue;
            }
            if mentions(instruction, root) {
                return None;
            }
            let Some(key) = key else { continue };
            let changes = match instruction {
                Instruction::Assign { target, value } => {
                    split_place(target).0 == key || !plain_key && mentions(instruction, key) || {
                        matches!(value, Rvalue::Call { args, .. } if args.iter().any(|arg| {
                            arg.writeback_place
                                .as_deref()
                                .is_some_and(|place| split_place(place).0 == key)
                        }))
                    }
                }
                _ => mentions(instruction, key),
            };
            if changes {
                return None;
            }
        }
        let named = terminator_place_mentions(&blocks[*block].terminator);
        if named
            .iter()
            .any(|place| split_place(place).0 == root || key == Some(split_place(place).0))
        {
            return None;
        }
    }
    Some(Plan {
        body,
        begin,
        entry: *entry,
        ends: ends.into_iter().collect(),
        loan: loan.clone(),
        left,
    })
}

fn apply(function: &mut MirFunction, plan: Plan) {
    // The key comes before the loan, and the loan is the later position.
    let mut moved = Vec::new();
    for position in plan.begin.into_iter().rev() {
        moved.push(function.blocks[plan.body].instructions.remove(position));
    }
    moved.reverse();
    function.blocks[plan.entry].instructions.extend(moved);
    let end = Instruction::EndLoan {
        loan: plan.loan.clone(),
    };
    for block in plan.ends {
        function.blocks[block].instructions.retain(|instruction| {
            !matches!(instruction, Instruction::EndLoan { loan } if *loan == plan.loan)
        });
    }
    for (block, target) in plan.left {
        let label = format!("{}_leaves_{}", function.blocks[block].label, plan.loan);
        // Both ways out of one block lead to the one block that ends the loan
        // only when they lead to the same place, so number them.
        let label = format!("{label}_{}", function.blocks.len());
        let retarget = |next: &mut String| {
            if *next == target {
                next.clone_from(&label);
            }
        };
        match &mut function.blocks[block].terminator {
            Terminator::Goto(next) => retarget(next),
            Terminator::Branch {
                then_label,
                else_label,
                ..
            } => {
                retarget(then_label);
                retarget(else_label);
            }
            _ => unreachable!("the plan names jumps and branches only"),
        }
        function.blocks.push(BasicBlock {
            label,
            instructions: vec![end.clone()],
            terminator: Terminator::Goto(target),
        });
    }
}

#[cfg(test)]
#[path = "loop_entry_loans_tests.rs"]
mod tests;
