//! Append copies of a scalar in one reservation before a counted loop. Leave the
//! loop intact. Its cursor starts at the number of elements the runtime
//! filled, or zero when it declines. A negative limit already skips it.
//!
//! The caller excludes debugger builds and programs with task starts.
//! The matched loop does no work except one scalar append per iteration.
//! Its cursor cannot overflow: it advances from zero only below an int64
//! limit. No read or write of a view moves ahead of the loop.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

pub(super) struct Fill<'a> {
    pub(super) list: &'a str,
    cursor: &'a str,
    limit: &'a str,
    item: &'a Operand,
    element: &'a Type,
    kind: ScalarElement,
}

pub(super) fn next<'a>(
    block: &BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<&'a BasicBlock> {
    let Terminator::Goto(label) = &block.terminator else {
        return None;
    };
    blocks.get(label.as_str()).copied()
}

fn assignment(instruction: &Instruction) -> Option<(&str, &Rvalue)> {
    match instruction {
        Instruction::Assign { target, value } => Some((target, value)),
        _ => None,
    }
}

pub(super) fn plans(function: &MirFunction) -> HashMap<&str, Fill<'_>> {
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), block))
        .collect();
    function
        .blocks
        .iter()
        .filter_map(|block| Some((block.label.as_str(), plan(function, block, &blocks)?)))
        .collect()
}

/// The common shape of a lowered unit-step range. The body is a
/// single block followed by the loop safepoint.
pub(super) struct CountedLoop<'a> {
    pub(super) header: &'a BasicBlock,
    pub(super) step: &'a BasicBlock,
    pub(super) body: &'a BasicBlock,
    pub(super) cursor: &'a str,
    pub(super) limit: &'a str,
    pub(super) flag: &'a str,
    /// The cursor itself when nothing reads the index. Only a fill
    /// accepts such a loop.
    pub(super) binding: &'a str,
}

pub(super) fn counted_loop<'a>(
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<CountedLoop<'a>> {
    single_body(entry, blocks, range_head(entry, blocks)?)
}

fn single_body<'a>(
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
    range: CountedLoop<'a>,
) -> Option<CountedLoop<'a>> {
    let [.., start, _] = entry.instructions.as_slice() else {
        return None;
    };
    let (_, Rvalue::Use(Operand::Int(0))) = assignment(start)? else {
        return None;
    };
    let back = next(range.body, blocks)?;
    if !matches!(&back.instructions[..], [Instruction::Safepoint])
        || next(back, blocks)?.label != range.header.label
    {
        return None;
    }
    Some(range)
}

/// The head and induction step of a unit-step range. The caller
/// validates the initialization, body and back edge.
pub(super) fn range_head<'a>(
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<CountedLoop<'a>> {
    let header = next(entry, blocks)?;
    parse_head(entry, blocks, header, header).filter(|range| range.binding != range.cursor)
}

fn parse_head<'a>(
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
    header: &'a BasicBlock,
    condition: &'a BasicBlock,
) -> Option<CountedLoop<'a>> {
    let [.., start, end] = entry.instructions.as_slice() else {
        return None;
    };
    let (cursor, Rvalue::Use(_)) = assignment(start)? else {
        return None;
    };
    let (limit, Rvalue::Use(_)) = assignment(end)? else {
        return None;
    };
    let [test] = condition.instructions.as_slice() else {
        return None;
    };
    let (
        flag,
        Rvalue::Binary {
            op: BinaryOp::Less,
            left: Operand::Place(left),
            right: Operand::Place(right),
            ..
        },
    ) = assignment(test)?
    else {
        return None;
    };
    let Terminator::Branch {
        condition: Operand::Place(cond),
        then_label,
        ..
    } = &condition.terminator
    else {
        return None;
    };
    if left != cursor || right != limit || cond != flag {
        return None;
    }

    let step = *blocks.get(then_label.as_str())?;
    let (bind, increment) = match step.instructions.as_slice() {
        [bind, increment] if std::ptr::eq(header, condition) => (Some(bind), increment),
        [increment] if !std::ptr::eq(header, condition) => {
            (Some(header.instructions.first()?), increment)
        }
        // An invariant was the only reader of the index and is gone.
        [increment] => (None, increment),
        _ => return None,
    };
    let (binding, index) = match bind.map(assignment) {
        None => (cursor, cursor),
        Some(Some((binding, Rvalue::Use(Operand::Place(index))))) => (binding, index.as_str()),
        Some(_) => return None,
    };
    let (
        updated,
        Rvalue::Binary {
            op: BinaryOp::Add,
            left: Operand::Place(previous),
            right: Operand::Int(1),
            ..
        },
    ) = assignment(increment)?
    else {
        return None;
    };
    if index != cursor || updated != cursor || previous != cursor {
        return None;
    }
    let body = next(step, blocks)?;
    Some(CountedLoop {
        header,
        step,
        body,
        cursor,
        limit,
        flag,
        binding,
    })
}

/// A range with an invariant binds its index before testing the limit.
/// Removing a proved check leaves a jump and the calculation of its
/// predicate. Only skip copies, the length of the very list being
/// filled and comparisons of those integers. The final header still
/// runs, overwriting every temporary even on a complete bulk fill.
fn length_clause(header: &BasicBlock, list: &str, binding: &str, reserved: &[&str]) -> Option<()> {
    use super::private_lists::list_call;
    let [_, rest @ ..] = header.instructions.as_slice() else {
        return None;
    };
    let mut integers = vec![binding];
    for inst in rest {
        let (target, value) = assignment(inst)?;
        if !target.starts_with("%t")
            || target.contains(['.', '['])
            || reserved.contains(&target)
            || target == list
        {
            return None;
        }
        match value {
            Rvalue::Use(Operand::Place(from)) if integers.contains(&from.as_str()) => {}
            Rvalue::Call { .. }
                if matches!(
                    list_call(inst), Some((_, ListOp::Len, receiver, [])) if receiver == list
                ) => {}
            Rvalue::Binary {
                op: BinaryOp::Eq,
                left: Operand::Place(left),
                right: Operand::Place(right),
                ..
            } if integers.contains(&left.as_str())
                && integers.contains(&right.as_str())
                && std::ptr::eq(inst, rest.last()?) =>
            {
                return Some(())
            }
            _ => return None,
        }
        integers.push(target);
    }
    None
}

fn plan<'a>(
    function: &'a MirFunction,
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<Fill<'a>> {
    let header = next(entry, blocks)?;
    let condition = next(header, blocks).unwrap_or(header);
    let range = parse_head(entry, blocks, header, condition)?;
    let CountedLoop {
        header,
        step,
        body,
        cursor,
        limit,
        flag,
        binding,
    } = single_body(entry, blocks, range)?;
    // An append statement discards the unit result. A comprehension
    // leaves it unused.
    let [copy, append, tail @ ..] = body.instructions.as_slice() else {
        return None;
    };
    let (saved, Rvalue::Use(item)) = assignment(copy)? else {
        return None;
    };
    let (
        result,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::PushScalar(kind)),
                    receiver: Some(Operand::Place(list)),
                    receiver_place: Some(receiver),
                },
            args,
            ..
        },
    ) = assignment(append)?
    else {
        return None;
    };
    if receiver != list
        || !matches!(args.as_slice(), [MirArg {value: Operand::Place(arg), writeback_place: None, ..}] if arg == saved)
        || !(tail.is_empty()
            || matches!(tail, [Instruction::Eval { value: Operand::Place(discarded) }] if discarded == result))
    {
        return None;
    }
    let mut temps = vec![cursor, limit, flag, saved, result];
    if binding != cursor {
        temps.push(binding);
    }
    if !std::ptr::eq(header, condition) {
        length_clause(header, list, binding, &temps)?;
    }
    for (i, name) in temps.iter().enumerate() {
        if !name.starts_with("%t") || temps[..i].contains(name) || *name == list {
            return None;
        }
    }
    let ty = |name: &str| {
        function
            .local_types
            .iter()
            .find(|local| local.name == name)
            .map(|local| &local.ty)
    };
    // Only local lists with a fixed scalar element type. The runtime
    // rejects shared storage and takes in any pending inline pushes.
    let Type::Named(name, args) = ty(list)? else {
        return None;
    };
    let [element] = args.as_slice() else {
        return None;
    };
    if name != "list"
        || ScalarElement::of(element)? != *kind
        || function.params.iter().any(|param| param.name == *list)
    {
        return None;
    }
    let int = Type::named("int64");
    if ty(cursor)? != &int || ty(limit)? != &int || ty(binding)? != &int || ty(saved)? != element {
        return None;
    }
    match item {
        Operand::Int(_) | Operand::Bool(_) | Operand::Float(_) => {}
        Operand::Place(name) if !name.starts_with('%') && ty(name)? == element => {}
        _ => return None,
    }

    // The skipped assignments must be invisible on exit. Source-level
    // uses of the induction variable also rule out a fill.
    let mut mentions = Vec::new();
    for block in &function.blocks {
        if [&step.label, &body.label, &header.label].contains(&&block.label) {
            continue;
        }
        mentions.clear();
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut mentions);
        }
        mentions.extend(terminator_place_mentions(&block.terminator));
        if mentions
            .iter()
            .any(|name| *name != cursor && [binding, saved, result].contains(name))
        {
            return None;
        }
    }
    Some(Fill {
        list,
        cursor,
        limit,
        item,
        element,
        kind: *kind,
    })
}

impl FunctionCompiler<'_> {
    pub(super) fn emit_scalar_fill(&mut self, fill: Fill<'_>) -> Result<(), String> {
        if self.view_places.contains_key(fill.list)
            || !self.variables.contains_key(fill.list)
            || self.snapshot_of_root(fill.list).is_some()
        {
            return Ok(());
        }
        if let Operand::Place(name) = fill.item {
            if self.view_places.contains_key(name) || !self.variables.contains_key(name) {
                return Ok(());
            }
        }
        let list = self.load_place(fill.list)?.values[0];
        let limit = self.load_place(fill.limit)?.values[0];
        let ty = ensure_direct_type(fill.element, &self.classes, "scalar fill")?;
        let loaded = self.load_operand_with_integer_hint(fill.item, ty.scalar_kind())?;
        let value = self.coerce_value(loaded, &ty)?.values[0];
        let bits = if fill.kind.is_float() {
            self.builder.bitcast(types::I64, value)
        } else {
            value
        };
        let mut words = vec![list, bits];
        self.push_runtime_call_words(
            RuntimeOp::List(ListOp::PushScalar(fill.kind)).runtime_call(),
            &mut words,
        );
        words.push(limit);
        let filled = self.runtime_call_results(self.runtime[RuntimeFn::VecFillScalar], &words);
        self.store_place(
            fill.cursor,
            ValueRef {
                values: filled,
                ty: DirectType::Scalar(ScalarKind::Int64),
            },
        )
    }
}
