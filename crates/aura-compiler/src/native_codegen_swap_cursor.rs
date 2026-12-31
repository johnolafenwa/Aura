//! A swap moves the value at one index to the other. If a loop
//! assigns the other index to its cursor immediately afterwards,
//! the cursor still points at the original value. Check that fact
//! on every path to the first guarded comparison.

use super::super::private_lists::list_call;
use super::super::range_loops::{changes, escapes};
use super::*;

/// A successful store and the initial cursor use the same constant
/// index. An intervening length read cannot change the list.
fn seed<'a>(f: &MirFunction, body: &'a [Instruction], list: &str, cursor: &str) -> Option<&'a str> {
    let [before @ .., initial, save] = body else {
        return None;
    };
    let (start, Rvalue::Use(Operand::Int(pos))) = assigned(initial)? else {
        return None;
    };
    if copy(save)? != (cursor, start) {
        return None;
    }
    let length_copy = |len, size| {
        let (n, ListOp::Len, source, []) = list_call(len)? else {
            return None;
        };
        (source == list && copy(size)?.1 == n).then_some(())
    };
    let before = match before {
        [prefix @ .., len, size] if length_copy(len, size).is_some() => prefix,
        _ => before,
    };
    let [.., key, input, store] = before else {
        return None;
    };
    let (key, Rvalue::Use(Operand::Int(index))) = assigned(key)? else {
        return None;
    };
    let (word, _) = copy(input)?;
    let (unit, ListOp::SetIndexScalar(ScalarElement::Int64), source, [k, x, _, _]) =
        list_call(store)?
    else {
        return None;
    };
    (index == pos
        && [key, word, unit, start]
            .iter()
            .all(|name| name.starts_with("%t"))
        && key != word
        && source == list
        && matches!(&k.value, Operand::Place(name) if name == key)
        && matches!(&x.value, Operand::Place(name) if name == word)
        && body[before.len()..].iter().all(|i| {
            assigned(i).is_some_and(|(target, _)| {
                target != list
                    && !target.contains(['.', '['])
                    && !f.params.iter().any(|p| p.name == target)
            })
        }))
    .then_some(word)
}

/// Recognize a complete exchange followed by the matching advance.
/// No other use or effect may fall between them.
fn advance<'a>(
    body: &'a [Instruction],
    list: &str,
    cursor: &str,
    winner: &str,
) -> Option<&'a [Instruction]> {
    let [before @ .., one, two, swap, eval, load, save] = body else {
        return None;
    };
    let (first, to) = copy(one)?;
    let (second, from) = copy(two)?;
    let (result, ListOp::Swap, source, [a, b]) = list_call(swap)? else {
        return None;
    };
    let (tmp, next) = copy(load)?;
    (to == winner
        && cursor == from
        && next == to
        && to != from
        && source == list
        && first != second
        && !to.contains(['.', '['])
        && [first, second, result, tmp].iter().all(|name| {
            name.starts_with("%t")
                && !name.contains(['.', '['])
                && *name != to
                && *name != from
                && *name != list
        })
        && matches!(&a.value, Operand::Place(p) if p == first)
        && matches!(&b.value, Operand::Place(p) if p == second)
        && matches!(eval, Instruction::Eval {value: Operand::Place(p)} if p == result)
        && copy(save)? == (cursor, tmp))
        .then_some(before)
}

/// Walk backwards from the guard, stopping at the store on entry.
/// On a backedge every block either preserves both list and cursor
/// or advances them together. There may be no other way in.
pub(super) fn carried(
    f: &MirFunction,
    plan: &Plan,
    labels: &HashMap<&str, usize>,
) -> Option<String> {
    let a = comparison(&f.blocks[plan.first])?;
    let body = &f.blocks[plan.guard].instructions;
    let save = body.iter().rposition(|i| changes(i, a.winner))?;
    let (winner, temp) = copy(&body[save])?;
    let (name, cursor) = copy(body.get(save.checked_sub(1)?)?)?;
    let integer = |name: &str| {
        !name.contains(['.', '['])
            && !f.params.iter().any(|p| p.name == name)
            && f.local_types
                .iter()
                .any(|l| l.name == name && l.ty == Type::named("int64"))
    };
    if winner != a.winner
        || temp != name
        || !integer(cursor)
        || cursor == winner
        || escapes(f, cursor)
        || escapes(f, winner)
    {
        return None;
    }
    let scalars = f
        .local_types
        .iter()
        .filter(|v| {
            matches!(&v.ty, Type::Named(name, args)
            if args.is_empty() && matches!(name.as_str(), "bool" | "int64"))
        })
        .map(|v| v.name.as_str())
        .collect::<HashSet<_>>();
    let scalar = |x: &Operand| match x {
        Operand::Int(_) | Operand::Bool(_) => true,
        Operand::Place(p) => scalars.contains(p.as_str()),
        _ => false,
    };
    let mut incoming = vec![Vec::new(); f.blocks.len()];
    for (n, b) in f.blocks.iter().enumerate() {
        for target in direct_terminator_successors(&b.terminator) {
            incoming[*labels.get(target)?].push(n);
        }
    }

    let mut stack = vec![plan.guard];
    let mut seen = HashSet::new();
    let mut initial = None;
    let mut moved = false;
    while let Some(n) = stack.pop() {
        if !seen.insert(n) {
            continue;
        }
        let b = &f.blocks[n];
        if !matches!(
            b.terminator,
            Terminator::Branch { .. } | Terminator::Goto(_)
        ) {
            return None;
        }
        if let Some(word) = seed(f, &b.instructions, a.list, cursor) {
            if n == plan.guard || initial.replace(word).is_some() {
                return None;
            }
            continue;
        }
        if b.label == f.entry || incoming[n].is_empty() {
            return None;
        }
        let body = if let Some(rest) = advance(&b.instructions, a.list, cursor, winner) {
            if n == plan.guard {
                return None;
            }
            moved = true;
            rest
        } else {
            &b.instructions
        };
        for inst in body {
            if matches!(inst, Instruction::Safepoint) {
                continue;
            }
            let (target, value) = assigned(inst)?;
            if target == cursor
                || !scalars.contains(target)
                || target == a.list
                || target.contains(['.', '['])
                || f.params.iter().any(|p| p.name == target)
            {
                return None;
            }
            match value {
                Rvalue::Use(x) if scalar(x) => {}
                Rvalue::Binary { left, right, .. } if scalar(left) && scalar(right) => {}
                Rvalue::Call { .. } => {
                    let (_, op, list, _) = list_call(inst)?;
                    if list != a.list
                        || !matches!(op, ListOp::Len | ListOp::IndexScalar(ScalarElement::Int64))
                    {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        stack.extend(&incoming[n]);
    }
    let word = initial?;
    // The scalar temporary supplied to the store is its own snapshot.
    // Only that assignment may write it.
    if !moved
        || !integer(word)
        || escapes(f, word)
        || f.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|inst| changes(inst, word))
            .count()
            != 1
    {
        return None;
    }
    Some(word.to_owned())
}
