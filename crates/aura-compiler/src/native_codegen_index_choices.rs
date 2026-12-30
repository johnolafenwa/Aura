//! Keep the value alongside an index selected by two guarded comparisons.
//!
//! In `if a < n and xs[a] < xs[best]: best = a`, either arm of the
//! comparison knows the value at the resulting index. A second such test
//! can use it after reading its own candidate. If the first guard skipped
//! the comparison, the second test must still read and check the subscript.
//! No assumption about the order or range of the two candidates is needed.

use super::range_loops::assigned;
use super::*;

#[path = "native_codegen_swap_cursor.rs"]
mod swap_cursor;

struct Choice<'a> {
    list: &'a str,
    candidate: &'a str,
    winner: &'a str,
    new_value: &'a str,
    old_value: &'a str,
}

fn copy(inst: &Instruction) -> Option<(&str, &str)> {
    let (temp, Rvalue::Use(Operand::Place(value))) = assigned(inst)? else {
        return None;
    };
    Some((temp, value))
}

fn read<'a>(inst: &'a Instruction, index: &str) -> Option<(&'a str, &'a str)> {
    let (
        target,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::IndexScalar(ScalarElement::Int64)),
                    receiver: Some(Operand::Place(list)),
                    receiver_place: Some(base),
                },
            args,
            ..
        },
    ) = assigned(inst)?
    else {
        return None;
    };
    let [key, line, column] = args.as_slice() else {
        return None;
    };
    (list == base
        && !list.contains(['.', '['])
        && matches!(&key.value, Operand::Place(p) if p == index)
        && matches!(line.value, Operand::Int(_))
        && matches!(column.value, Operand::Int(_))
        && args.iter().all(|arg| arg.writeback_place.is_none()))
    .then_some((list, target))
}

fn comparison(block: &BasicBlock) -> Option<Choice<'_>> {
    let [a, first, b, second, test] = block.instructions.as_slice() else {
        return None;
    };
    let (i, candidate) = copy(a)?;
    let (j, winner) = copy(b)?;
    let (list, new_value) = read(first, i)?;
    let (other, old_value) = read(second, j)?;
    let (
        flag,
        Rvalue::Binary {
            op: BinaryOp::Less | BinaryOp::Greater | BinaryOp::LessEq | BinaryOp::GreaterEq,
            left: Operand::Place(lhs),
            right: Operand::Place(rhs),
            ..
        },
    ) = assigned(test)?
    else {
        return None;
    };
    if list != other
        || lhs != new_value
        || rhs != old_value
        || !matches!(&block.terminator, Terminator::Branch {condition: Operand::Place(p),..} if p == flag)
    {
        return None;
    }
    Some(Choice {
        list,
        candidate,
        winner,
        new_value,
        old_value,
    })
}

struct Plan {
    guard: usize,
    first: usize,
    update: usize,
    second: usize,
    tested: String,
    new_value: String,
    old_value: String,
}

fn plan(
    f: &MirFunction,
    guard: usize,
    labels: &HashMap<&str, usize>,
    incoming: &[usize],
) -> Option<Plan> {
    let branch = |b: usize| match &f.blocks[b].terminator {
        Terminator::Branch {
            condition: Operand::Place(c),
            then_label,
            else_label,
        } => Some((
            c,
            *labels.get(then_label.as_str())?,
            *labels.get(else_label.as_str())?,
        )),
        _ => None,
    };
    let (tested, first, skip) = branch(guard)?;
    let a = comparison(&f.blocks[first])?;
    let (_, update, lost) = branch(first)?;
    let Terminator::Goto(next) = &f.blocks[skip].terminator else {
        return None;
    };
    if skip != lost
        || !f.blocks[skip].instructions.is_empty()
        || !matches!(&f.blocks[update].terminator, Terminator::Goto(end) if end == next)
    {
        return None;
    }
    let [load, save] = f.blocks[update].instructions.as_slice() else {
        return None;
    };
    let (temp, value) = copy(load)?;
    if value != a.candidate || copy(save)? != (a.winner, temp) {
        return None;
    }

    let join = *labels.get(next.as_str())?;
    let (_, second, _) = branch(join)?;
    let b = comparison(&f.blocks[second])?;
    if b.list != a.list || b.winner != a.winner {
        return None;
    }
    // Only a copy and a scalar order test may intervene. In particular,
    // no call, index write, loan or scheduling point can change the list.
    let [arg, check] = f.blocks[join].instructions.as_slice() else {
        return None;
    };
    copy(arg)?;
    if !matches!(
        assigned(check)?.1,
        Rvalue::Binary {
            op: BinaryOp::Less | BinaryOp::LessEq | BinaryOp::Greater | BinaryOp::GreaterEq,
            trap: ArithmeticTrap::None,
            ..
        }
    ) {
        return None;
    }

    // The entry counts as a predecessor. Reject any other way in,
    // including a backedge past the first guard, and any assignment to
    // a saved index, condition or value outside its expected definition.
    let mut written = HashSet::new();
    // A private winner cannot alias the list or either candidate via
    // a caller's mutable argument. Never retain an indirect condition.
    let private = |name: &str, kind: &str| {
        !name.contains(['.', '['])
            && !f.params.iter().any(|p| p.name == name)
            && f.local_types
                .iter()
                .any(|v| v.name == name && v.ty == Type::named(kind))
    };
    if !private(tested, "bool")
        || !private(a.winner, "int64")
        || [a.candidate, b.candidate]
            .iter()
            .any(|name| name.contains(['.', '[']))
    {
        return None;
    }
    for (id, count) in [(first, 1), (skip, 2), (update, 1), (join, 2), (second, 1)] {
        if incoming[id] != count || id == guard {
            return None;
        }
        for inst in &f.blocks[id].instructions {
            let (target, _) = assigned(inst)?;
            if !written.insert(target)
                || target == tested
                || target == a.list
                || target == a.candidate
                || target == b.candidate
                || (target == a.winner && !std::ptr::eq(inst, save))
                || (!std::ptr::eq(inst, save) && !target.starts_with("%t"))
                || target.contains(['.', '['])
            {
                return None;
            }
        }
    }
    Some(Plan {
        guard,
        first,
        update,
        second,
        tested: tested.clone(),
        new_value: a.new_value.to_string(),
        old_value: a.old_value.to_string(),
    })
}

fn apply(f: &mut MirFunction, p: Plan, original: Option<String>) {
    let name = &f.blocks[p.second].label;
    let reload = format!("{name}#reload");
    let ready = format!("{name}#ready");
    let held = format!("%choice{}", p.second);
    if f.blocks
        .iter()
        .any(|b| b.label == ready || b.label == reload)
        || f.local_types.iter().any(|v| v.name == held)
        || f.params.iter().any(|v| v.name == held)
    {
        return;
    }
    f.local_types.push(crate::mir::MirLocalType {
        name: held.clone(),
        ty: Type::named("int64"),
    });
    let remember = |value| Instruction::Assign {
        target: held.clone(),
        value: Rvalue::Use(value),
    };
    f.blocks[p.update]
        .instructions
        .push(remember(Operand::Place(p.new_value)));
    if let Some(original) = original {
        // The initial store already checked the index. A skipped
        // comparison preserves its value, so no reload edge is needed.
        f.blocks[p.guard]
            .instructions
            .push(remember(Operand::Place(original.clone())));
        for (id, source) in [(p.first, original), (p.second, held)] {
            let Instruction::Assign { value, .. } = &mut f.blocks[id].instructions[3] else {
                unreachable!("comparison verified both index reads")
            };
            *value = Rvalue::Use(Operand::Place(source));
        }
        return;
    }

    f.blocks[p.guard]
        .instructions
        .push(remember(Operand::Int(0)));
    f.blocks[p.first]
        .instructions
        .push(remember(Operand::Place(p.old_value)));

    let second = &mut f.blocks[p.second];
    let mut compare = second.instructions.split_off(3);
    let Instruction::Assign { value, .. } = &mut compare[0] else {
        unreachable!()
    };
    let fallback = std::mem::replace(value, Rvalue::Use(Operand::Place(held.clone())));
    let end = std::mem::replace(
        &mut second.terminator,
        Terminator::Branch {
            condition: Operand::Place(p.tested),
            then_label: ready.clone(),
            else_label: reload.clone(),
        },
    );
    f.blocks.push(BasicBlock {
        label: reload,
        instructions: vec![Instruction::Assign {
            target: held,
            value: fallback,
        }],
        terminator: Terminator::Goto(ready.clone()),
    });
    f.blocks.push(BasicBlock {
        label: ready,
        instructions: compare,
        terminator: end,
    });
}

pub(super) fn forward(module: &mut MirModule) {
    // Do not carry a value over a safepoint if a peer task can run.
    let sequential = !module
        .functions
        .iter()
        .chain(module.top_level.iter())
        .flat_map(|f| &f.blocks)
        .flat_map(|b| &b.instructions)
        .any(|i| matches!(assigned(i), Some((_, Rvalue::StartTask { .. }))));
    for f in &mut module.functions {
        if !f.blocks.iter().any(|b| comparison(b).is_some()) {
            continue;
        }
        let labels = f
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.label.as_str(), i))
            .collect::<HashMap<_, _>>();
        let mut incoming = vec![0; f.blocks.len()];
        for label in f
            .blocks
            .iter()
            .flat_map(|b| direct_terminator_successors(&b.terminator))
            .chain([f.entry.as_str()])
        {
            if let Some(id) = labels.get(label) {
                incoming[*id] += 1;
            }
        }
        if let Some(found) = (0..f.blocks.len()).find_map(|i| plan(f, i, &labels, &incoming)) {
            let original = if sequential {
                swap_cursor::carried(f, &found, &labels)
            } else {
                None
            };
            apply(f, found, original);
        }
    }
}
