//! A string selected from a borrowed dictionary can go straight into
//! a buffered join. Check the entire path from lookup to return and
//! from call to append. No view of the entry ever leaves the runtime.

use super::*;

/// Positions in a positional call. A second dictionary is consulted
/// only on a miss in the first one, under the same key.
#[derive(Clone, Copy, Debug)]
pub(super) struct Selection {
    key: usize,
    map: usize,
    fallback: Option<usize>,
}

/// `return map[key].clone()` and nothing else.
fn subscript(block: &BasicBlock) -> Option<(&str, &str)> {
    let (target, map, key, _) = dict_str_clone(&block.instructions)?;
    (block.instructions.len() == 3
        && matches!(&block.terminator, Terminator::Return(Operand::MovePlace(place)) if place == target))
        .then_some((map, key))
}

fn branch<'a>(block: &'a BasicBlock, source: &str, variant: &str) -> Option<(&'a str, &'a str)> {
    let Terminator::Match {
        scrutinee: Operand::Place(place),
        arms,
        otherwise,
    } = &block.terminator
    else {
        return None;
    };
    let [arm] = arms.as_slice() else { return None };
    (place == source
        && !arm.wildcard
        && arm.enum_name.as_deref() == Some("Lookup")
        && arm.variant_name.as_deref() == Some(variant))
    .then_some((&arm.label, otherwise))
}

/// A match that clones the found string or indexes a second dictionary.
/// Follow the actual edges. Any extra computation, including a contract
/// check on either return, must still run.
fn fallback_read<'a>(
    function: &'a MirFunction,
    entry: &'a BasicBlock,
) -> Option<(&'a str, &'a str, &'a str)> {
    let [get] = entry.instructions.as_slice() else {
        return None;
    };
    let (
        result,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::Dict(DictOp::Get),
                    receiver: Some(Operand::Place(map)),
                    ..
                },
            args,
            ..
        },
    ) = range_loops::assigned(get)?
    else {
        return None;
    };
    let [MirArg {
        value: Operand::Place(key),
        writeback_place: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    let block = |label: &str| function.blocks.iter().find(|b| b.label == label);
    let (found, other) = branch(entry, result, "Found")?;
    let found = block(found)?;
    let [Instruction::Assign {
        target,
        value:
            Rvalue::VariantPayload {
                scrutinee: Operand::Place(scrutinee),
                variant_name,
                index: 0,
            },
    }] = found.instructions.as_slice()
    else {
        return None;
    };
    let Terminator::Goto(next) = &found.terminator else {
        return None;
    };
    let hit = block(next)?;
    let [copy, Instruction::Release { place: first }, Instruction::Release { place: second }] =
        hit.instructions.as_slice()
    else {
        return None;
    };
    let (cloned, _) = range_loops::assigned(copy)?;
    if scrutinee != result
        || variant_name != "Found"
        || element_loans::clone_receiver(copy)? != target
        || first != result
        || second != target
        || !matches!(&hit.terminator, Terminator::Return(Operand::MovePlace(place)) if place == cloned)
    {
        return None;
    }
    let other = block(other)?;
    let (missing, _) = branch(other, result, "Missing")?;
    let missing = block(missing)?;
    if !other.instructions.is_empty()
        || !matches!(missing.instructions.as_slice(), [Instruction::Release {place}] if place == result)
    {
        return None;
    }
    let Terminator::Goto(next) = &missing.terminator else {
        return None;
    };
    let (fallback, second_key) = subscript(block(next)?)?;
    (key == second_key && map != fallback).then_some((key, map, fallback))
}

pub(super) fn selection(function: &MirFunction) -> Option<Selection> {
    if function.receiver.is_some()
        || !(2..=3).contains(&function.params.len())
        || function.return_type != Type::named("str")
        || function
            .params
            .iter()
            .any(|param| param.passing != MirReceiverKind::Borrow)
    {
        return None;
    }
    let entry = function
        .blocks
        .iter()
        .find(|block| block.label == function.entry)?;
    let text = Type::named("str");
    let dict = Type::Named("dict".to_owned(), vec![text.clone(), text.clone()]);
    let position = |name: &str, ty: &Type| {
        function
            .params
            .iter()
            .position(|p| p.name == name && p.ty == *ty)
    };
    let (key, map, fallback) = if function.params.len() == 2 {
        let (map, key) = subscript(entry)?;
        (key, map, None)
    } else {
        let (key, map, other) = fallback_read(function, entry)?;
        (key, map, Some(position(other, &dict)?))
    };
    Some(Selection {
        key: position(key, &text)?,
        map: position(map, &dict)?,
        fallback,
    })
}

/// A direct named call with positional, read-only arguments.
fn call(instruction: &Instruction) -> Option<(&str, &str, &[MirArg])> {
    let (
        temp,
        Rvalue::Call {
            callee: CallTarget::Name(name),
            args,
            type_args,
        },
    ) = range_loops::assigned(instruction)?
    else {
        return None;
    };
    (type_args.is_empty()
        && args
            .iter()
            .all(|a| a.name.is_none() && a.writeback_place.is_none()))
    .then_some((temp, name, args))
}

/// The source of an owned string, either in this block or in a
/// helper whose entire body we checked in `selection`.
struct Read<'a> {
    temp: &'a str,
    map: &'a str,
    fallback: Option<&'a str>,
    key: &'a Operand,
    loan: Option<&'a str>,
}

fn read<'a>(shapes: &shapes::ProgramShapes, inst: &'a [Instruction]) -> Option<Read<'a>> {
    if let Instruction::BeginElementLoan {
        loan,
        source,
        selector,
        projection,
        mutable: false,
        checked: true,
        ..
    } = &inst[0]
    {
        let copy = inst.get(1)?;
        let (temp, _) = range_loops::assigned(copy)?;
        return (projection.is_empty()
            && temp != loan
            && element_loans::clone_receiver(copy)? == loan)
            .then_some(Read {
                temp,
                map: source,
                fallback: None,
                key: selector,
                loan: Some(loan),
            });
    }
    let (temp, name, args) = call(&inst[0])?;
    let selection = shapes.map_selections.get(name)?;
    if args.len() != 2 + usize::from(selection.fallback.is_some()) {
        return None;
    }
    let place = |index: usize| match &args[index].value {
        Operand::Place(place) => Some(place.as_str()),
        _ => None,
    };
    Some(Read {
        temp,
        map: place(selection.map)?,
        fallback: match selection.fallback {
            Some(index) => Some(place(index)?),
            None => None,
        },
        key: &args[selection.key].value,
        loan: None,
    })
}

/// Match a contiguous read, optional escape and append. A direct
/// subscript stays borrowed until the append expression ends.
struct Append<'a> {
    read: Read<'a>,
    list: &'a str,
    part: &'a str,
    result: &'a str,
    table: Option<&'a [u8]>,
    release_key: bool,
    last: usize,
}

fn append<'a>(shapes: &'a shapes::ProgramShapes, inst: &'a [Instruction]) -> Option<Append<'a>> {
    let read = read(shapes, inst)?;
    let release_key = read.loan.is_none()
        && matches!((read.key, inst.get(1)),
        (Operand::Place(name), Some(Instruction::Release {place})) if place == name);
    let next = 1 + usize::from(read.loan.is_some() || release_key);
    let (part, push, table) = match call(inst.get(next)?) {
        Some((
            escaped,
            helper,
            [MirArg {
                value: Operand::Place(input),
                ..
            }],
        )) if input == read.temp
            && matches!(inst.get(next + 1), Some(Instruction::Release { place }) if place == input) =>
        {
            (
                escaped,
                next + 2,
                Some(shapes.replacement_helpers.get(helper)?.as_slice()),
            )
        }
        _ => (read.temp, next, None),
    };
    let (
        result,
        ListOp::Push,
        list,
        [MirArg {
            value: Operand::MovePlace(moved),
            ..
        }],
    ) = private_lists::list_call(inst.get(push)?)?
    else {
        return None;
    };
    if moved != part || !result.starts_with("%t") {
        return None;
    }
    let last = if let Some(loan) = read.loan {
        if !matches!(&inst[push+1..], [
            Instruction::Eval { value: Operand::Place(unit) },
            Instruction::EndLoan { loan: ended }, ..
        ] if unit == result && ended == loan)
        {
            return None;
        }
        push + 2
    } else {
        push
    };
    Some(Append {
        read,
        list,
        part,
        result,
        table,
        release_key,
        last,
    })
}

impl FunctionCompiler<'_> {
    /// Use the same buffer as an append-only parameter. Ordinary local
    /// joins still carry their separator and status in registers.
    pub(super) fn plan_map_joins(&mut self, function: &MirFunction) {
        if self.private_joins.is_empty() {
            return;
        }
        for block in &function.blocks {
            for i in 0..block.instructions.len() {
                let Some(run) = append(self.program_shapes, &block.instructions[i..]) else {
                    continue;
                };
                if let Some(join) = self.private_joins.get_mut(run.list) {
                    self.has_map_joins = true;
                    if let joins::Join::Local { separator, .. } = join {
                        *join = joins::Join::Buffered(separator.clone());
                    }
                }
            }
        }
    }

    /// On a miss, emit the original calls, releases and append, with
    /// the original diagnostic frames.
    pub(super) fn join_map_text(
        &mut self,
        references: &durations::References<'_>,
        block: &BasicBlock,
        pos: usize,
    ) -> Result<Option<usize>, String> {
        let inst = &block.instructions[pos..];
        let Some(Append {
            read,
            list,
            part,
            result,
            table,
            release_key,
            last,
        }) = append(self.program_shapes, inst)
        else {
            return Ok(None);
        };
        let Read {
            map,
            fallback,
            key,
            loan,
            temp,
        } = read;
        let text = Type::named("str");
        let dict = Type::Named("dict".into(), vec![text.clone(), text.clone()]);
        let plain = |place: &str, ty: &Type| {
            !place.contains(['.', '['])
                && self.ordinary_join_input(place)
                && matches!(self.local_type(place), Ok(DirectType::Opaque(found)) if found == *ty)
        };
        let owned = |place: &str, uses| {
            place.starts_with("%t")
                && self.owns_str_temporary(place)
                && self.owns_counted_handle(place)
                && references.count(place) == uses
        };
        if self.deferred_element_retain.is_some()
            || !self.private_joins.contains_key(list)
            || !plain(map, &dict)
            || fallback.is_some_and(|other| !plain(other, &dict))
            || !(matches!(key, Operand::String(_))
                || self.holds_place_words(key)
                || matches!(key, Operand::Place(place) if plain(place, &text)))
            || !owned(part, 2)
            || table.is_some() && !owned(temp, 3)
        {
            return Ok(None);
        }
        // The receiver, its place and the end must exhaust this loan.
        // A prior membership probe may already be holding its entry.
        if let Some(loan) = loan {
            if references.count(loan) != 3
                || self
                    .fused_entry_probes
                    .values()
                    .any(|probe| probe.loan == loan)
            {
                return Ok(None);
            }
        }

        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let zero = self.builder.iconst(types::I64, 0);
        let (table_ptr, table_len) = match table {
            Some(table) => self.string_constant(table)?,
            None => (zero, zero),
        };
        let builder = self.load_root(list)?.values[0];
        let primary = self.load_root(map)?.values[0];
        let secondary = match fallback {
            Some(place) => self.load_root(place)?.values[0],
            None => zero,
        };
        let mut release = None;
        let (ptr, len) = if let Some(words) = self.load_place_words(key)? {
            release = words.released;
            (words.ptr, words.len)
        } else if let Operand::String(text) = key {
            self.string_constant(text.as_bytes())?
        } else if let Operand::Place(place) = key {
            let boxed = self.load_root(place)?.values[0];
            self.str_box_words(boxed)
        } else {
            unreachable!("the key is a literal, a string view or a root")
        };
        let ok = self
            .builder
            .call(
                self.runtime[RuntimeFn::TryJoinMapText],
                &[builder, primary, secondary, ptr, len, table_ptr, table_len],
            )
            .results[0];
        self.release_view_arguments(release.into_iter().collect());
        let slow = self.builder.create_block();
        let ready = self.builder.create_block();
        self.builder.brif(ok, ready, &[], slow, &[]);
        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        for (i, instruction) in inst[..=last].iter().enumerate() {
            // End the key's lifetime once after the paths rejoin.
            if i == 1 && release_key {
                continue;
            }
            self.current_snapshot_instruction = pos + i;
            self.compile_instruction(&block.label, pos + i, instruction)?;
        }
        self.builder.jump(ready, &[]);
        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        if release_key {
            self.current_snapshot_instruction = pos + 1;
            self.compile_instruction(&block.label, pos + 1, &inst[1])?;
            self.current_snapshot_instruction = pos + last;
        }
        self.shaped_boxes.clear();
        self.fresh_str_copies.clear();
        let unit = unit_value(&mut *self.builder);
        self.store_root(result, unit)?;
        Ok(Some(last))
    }
}
