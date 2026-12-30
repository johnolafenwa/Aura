//! Borrow a decoded byte slice for an append or a read-only local.
//! Replace only the success path of a known direct callee. A miss
//! calls it at the original point.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

fn instructions(block: &BasicBlock) -> Vec<&Instruction> {
    block
        .instructions
        .iter()
        .filter(|i| {
            !matches!(
                i,
                Instruction::SourceLocation { .. } | Instruction::SourceName { .. }
            )
        })
        .collect()
}

/// Recognize a borrowed byte list and two scalar endpoints, with exactly
/// the slice, conversion and return of the Ok payload on the hot path.
fn decoder(function: &MirFunction) -> Option<()> {
    let [data, start, end] = function.params.as_slice() else {
        return None;
    };
    if function.receiver.is_some()
        || function.return_type != Type::named("str")
        || data.ty != Type::Named("list".into(), vec![Type::named("uint8")])
        || start.ty != Type::named("int64")
        || end.ty != start.ty
        || function
            .params
            .iter()
            .any(|p| p.passing != MirReceiverKind::Borrow || p.keyword_only)
    {
        return None;
    }
    let find = |name: &str| function.blocks.iter().find(|b| b.label == name);
    let entry = find(&function.entry)?;
    let body = instructions(entry);
    let [Instruction::Assign {
        target: lo,
        value: Rvalue::Use(Operand::Place(left)),
    }, Instruction::Assign {
        target: hi,
        value: Rvalue::Use(Operand::Place(right)),
    }, Instruction::Assign {
        target: part,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::Slice),
                        receiver: Some(Operand::Place(source)),
                        ..
                    },
                args: bounds,
                ..
            },
    }, Instruction::Assign {
        target: result,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Host(builtin),
                        receiver: None,
                        ..
                    },
                args: bytes,
                ..
            },
    }, Instruction::Release { place: released }, Instruction::Assign {
        target: matched,
        value: Rvalue::Use(Operand::MovePlace(moved)),
    }] = body.as_slice()
    else {
        return None;
    };
    if source != &data.name
        || left != &start.name
        || right != &end.name
        || !lookups::is_str_from_bytes(*builtin)
        || released != part
        || moved != result
        || !matches!(bytes.as_slice(), [MirArg { value: Operand::Place(p), .. }] if p == part)
        || !matches!(bounds.as_slice(), [
            MirArg { value: Operand::Place(a), .. }, MirArg { value: Operand::Bool(true), .. },
            MirArg { value: Operand::Place(b), .. }, MirArg { value: Operand::Bool(true), .. },
            MirArg { value: Operand::Int(_), .. }, MirArg { value: Operand::Int(_), .. },
        ] if a == lo && b == hi)
    {
        return None;
    }
    let Terminator::Match {
        scrutinee: Operand::Place(scrutinee),
        arms,
        ..
    } = &entry.terminator
    else {
        return None;
    };
    let [ok] = arms.as_slice() else { return None };
    if scrutinee != matched
        || ok.wildcard
        || ok.enum_name.as_deref() != Some("Result")
        || ok.variant_name.as_deref() != Some("Ok")
    {
        return None;
    }
    let path = find(&ok.label)?;
    let Terminator::Goto(target) = &path.terminator else {
        return None;
    };
    if !instructions(path).is_empty() {
        return None;
    }
    let returned = find(target)?;
    let body = instructions(returned);
    let [Instruction::Assign {
        target: payload,
        value:
            Rvalue::VariantPayload {
                scrutinee: Operand::MovePlace(taken),
                variant_name,
                index: 0,
            },
    }, Instruction::Assign {
        target: text,
        value: Rvalue::Use(Operand::MovePlace(name)),
    }, Instruction::Release { place }] = body.as_slice()
    else {
        return None;
    };
    (taken == matched
        && variant_name == "Ok"
        && payload == name
        && place == matched
        && matches!(&returned.terminator, Terminator::Return(Operand::MovePlace(p)) if p == text))
    .then_some(())
}

pub(super) fn decoders(module: &MirModule) -> HashSet<String> {
    module
        .functions
        .iter()
        // Replacing the call must not skip a release in its prologue
        // or epilogue. The validated borrowing set guarantees this.
        .filter(|f| module.borrowing.contains(&f.name) && decoder(f).is_some())
        .map(|f| f.name.clone())
        .collect()
}

/// The call graph treats any occurrence of a function name as a
/// potential escape. For a recognized decoder, the two calls in its
/// entry only read a byte slice and validate UTF-8. If the remaining
/// blocks only unpack the result and return, no call can reenter Aura,
/// even on the error path.
pub(super) fn cannot_reenter(decoder: &MirFunction) -> bool {
    decoder.blocks.iter().all(|block| {
        block.label == decoder.entry
            || (matches!(
                block.terminator,
                Terminator::Goto(_) | Terminator::Match { .. } | Terminator::Return(_)
            ) && instructions(block).iter().all(|inst| {
                matches!(
                    inst,
                    Instruction::Release { .. }
                        | Instruction::Assign {
                            value: Rvalue::Use(_) | Rvalue::VariantPayload { .. },
                            ..
                        }
                )
            }))
    })
}

/// Restrict the borrow to an immediately following append. The compiler
/// can lend the destination field between the two, but may not change
/// the source, release it or pass control to another function.
pub(super) fn appends(function: &MirFunction, decoders: &HashSet<String>) -> HashSet<String> {
    let mut names = HashSet::new();
    if decoders.is_empty() {
        return names;
    }
    let types = function
        .local_types
        .iter()
        .map(|local| (local.name.as_str(), &local.ty))
        .collect::<HashMap<_, _>>();
    let strings = Type::Named("list".into(), vec![Type::named("str")]);
    for block in &function.blocks {
        let all = instructions(block);
        for (i, inst) in all.iter().enumerate() {
            let Instruction::Assign {
                target,
                value:
                    Rvalue::Call {
                        callee: CallTarget::Name(name),
                        args,
                        type_args,
                    },
            } = inst
            else {
                continue;
            };
            if !decoders.contains(name)
                || !type_args.is_empty()
                || !target.starts_with("%t")
                || args.len() != 3
                || !args.iter().all(|arg| {
                    arg.name.is_none()
                        && arg.writeback_place.is_none()
                        && matches!(&arg.value, Operand::Place(p) if !p.contains(['.', '[']))
                })
            {
                continue;
            }
            let Operand::Place(data) = &args[0].value else {
                continue;
            };
            let next = match &all[i + 1..] {
                [Instruction::Lend { place, temp, .. }, next, ..]
                    if place.split('.').next() != Some(data.as_str()) && temp != data =>
                {
                    next
                }
                [next, ..] => next,
                _ => continue,
            };
            let Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                receiver: Some(Operand::Place(list)),
                                ..
                            },
                        ..
                    },
                ..
            } = next
            else {
                continue;
            };
            if str_slots::appended_local(next) == Some(target)
                && types.get(list.as_str()).copied() == Some(&strings)
            {
                names.insert(target.clone());
            }
        }
    }
    if names.is_empty() {
        return names;
    }
    // A second definition or use would require a real owner.
    let mut all = Vec::new();
    for block in &function.blocks {
        for inst in &block.instructions {
            instruction_place_mentions(inst, &mut all);
            if let Instruction::Assign { target, .. } | Instruction::ReadLoan { target, .. } = inst
            {
                all.push(target);
            }
        }
        all.extend(terminator_place_mentions(&block.terminator));
    }
    let mut counts = HashMap::new();
    for p in all {
        *counts.entry(list_snapshots::root(p)).or_insert(0_usize) += 1;
    }
    names.retain(|name| counts.get(name.as_str()) == Some(&2));
    names
}

/// True when every mention of `local` in this call is as an immutable
/// argument. A move, a projection or a writeback needs a real owner.
fn borrowed_argument(module: &MirModule, value: &Rvalue, local: &str) -> bool {
    let Rvalue::Call {
        callee: CallTarget::Name(name),
        args,
        ..
    } = value
    else {
        return false;
    };
    let Some(callee) = module.functions.iter().find(|f| &f.name == name) else {
        return false;
    };
    if !module.borrowing.contains(name) || args.len() != callee.params.len() {
        return false;
    }
    let mut read = false;
    for (arg, param) in args.iter().zip(&callee.params) {
        if arg.writeback_place.as_deref().map(list_snapshots::root) == Some(local) {
            return false;
        }
        if let Operand::Place(p) | Operand::MovePlace(p) = &arg.value {
            if list_snapshots::root(p) == local {
                if p != local
                    || !matches!(arg.value, Operand::Place(_))
                    || arg.name.is_some()
                    || param.passing != MirReceiverKind::Borrow
                {
                    return false;
                }
                read = true;
            }
        }
    }
    read
}

/// Only a fresh byte list and a single read-only string definition
/// qualify. No code can keep an alias of the list to mutate through
/// another name. The region walk below rules out even a release of it
/// before the last use of the decoded bytes.
fn private_reads(
    module: &MirModule,
    f: &MirFunction,
    data: &str,
    temp: &str,
    local: &str,
    call: &Instruction,
    moved: &Instruction,
) -> bool {
    use list_snapshots::root;
    use split_parts::named_places;
    let mut initialized = false;
    let mut read = false;
    for block in &f.blocks {
        if terminator_place_mentions(&block.terminator)
            .iter()
            .any(|p| [data, temp, local].contains(&root(p)))
        {
            return false;
        }
        for (i, inst) in block.instructions.iter().enumerate() {
            if std::ptr::eq(call, inst) || std::ptr::eq(moved, inst) {
                continue;
            }
            let names = named_places(inst);
            let uses = |name| names.iter().any(|p| root(p) == name);
            if uses(temp) {
                return false;
            }
            if uses(data) {
                match inst {
                    Instruction::Release { place } if place == data => (),
                    Instruction::Assign {
                        target,
                        value: Rvalue::Use(Operand::MovePlace(p)),
                    } if target == data && !initialized => {
                        let Some(Instruction::Assign { target, value }) = i
                            .checked_sub(1)
                            .and_then(|prev| block.instructions.get(prev))
                        else {
                            return false;
                        };
                        if p != target
                            || !p.starts_with("%t")
                            || str_slots::str_to_bytes(value).is_none()
                        {
                            return false;
                        }
                        initialized = true;
                    }
                    Instruction::Assign {
                        target,
                        value:
                            Rvalue::Call {
                                callee:
                                    CallTarget::Runtime {
                                        op:
                                            RuntimeOp::List(
                                                ListOp::Len
                                                | ListOp::IndexScalar(_)
                                                | ListOp::IndexScalarUnchecked(_),
                                            ),
                                        receiver: Some(Operand::Place(p)),
                                        ..
                                    },
                                ..
                            },
                    } if p == data && root(target) != data => (),
                    Instruction::Assign { target, value }
                        if root(target) != data && borrowed_argument(module, value, data) =>
                    {
                        ()
                    }
                    _ => return false,
                }
            }
            if uses(local) {
                match inst {
                    Instruction::Release { place } if place == local => (),
                    Instruction::Assign { value, .. }
                        if split_parts::reads_part(inst, local)
                            && (matches!(value, Rvalue::Call {callee: CallTarget::Runtime {
                            op: RuntimeOp::Str(_), receiver: Some(Operand::Place(p)), ..
                        }, ..} if p == local)
                                || borrowed_argument(module, value, local)) =>
                    {
                        read = true
                    }
                    _ => return false,
                }
            }
        }
    }
    initialized && read
}

/// Each path starting just past `local = move temp` ends the borrow at
/// a release of `local`. Stop on any mention of the byte list first.
fn live_through_reads(
    f: &MirFunction,
    block: usize,
    start: usize,
    data: &str,
    local: &str,
) -> bool {
    let mut pending = vec![(block, start)];
    let mut seen = HashSet::new();
    while let Some((index, begin)) = pending.pop() {
        if !seen.insert((index, begin)) {
            continue;
        }
        let block = &f.blocks[index];
        let mut released = false;
        for inst in &block.instructions[begin..] {
            if matches!(inst, Instruction::Release {place} if place == local) {
                released = true;
                break;
            }
            if split_parts::named_places(inst)
                .iter()
                .any(|p| list_snapshots::root(p) == data)
            {
                return false;
            }
        }
        if released {
            continue;
        }
        for next in direct_terminator_successors(&block.terminator) {
            let Some(to) = f.blocks.iter().position(|b| b.label == next) else {
                return false;
            };
            pending.push((to, 0));
        }
    }
    true
}

/// Keep the words returned by a successful decoder for a local read by
/// several branches. The local owns the ordinary result on a miss.
pub(super) fn locals(
    module: &MirModule,
    f: &MirFunction,
    decoders: &HashSet<String>,
    tracked: impl Fn(&str) -> bool,
) -> HashMap<String, String> {
    let mut result = HashMap::new();
    if decoders.is_empty() || !module.borrowing.contains(&f.name) {
        return result;
    }
    for (block, b) in f.blocks.iter().enumerate() {
        for (i, pair) in b.instructions.windows(2).enumerate() {
            let [Instruction::Assign {
                target: temp,
                value:
                    Rvalue::Call {
                        callee: CallTarget::Name(name),
                        args,
                        type_args,
                    },
            }, Instruction::Assign {
                target: local,
                value: Rvalue::Use(Operand::MovePlace(moved)),
            }] = pair
            else {
                continue;
            };
            if !decoders.contains(name)
                || !type_args.is_empty()
                || args.len() != 3
                || !args.iter().all(|arg| {
                    arg.name.is_none()
                        && arg.writeback_place.is_none()
                        && matches!(&arg.value, Operand::Place(p) if !p.contains(['.', '[']))
                })
                || moved != temp
                || !temp.starts_with("%t")
                || local.contains(['.', '['])
                || !tracked(local)
                || f.params.iter().any(|p| p.name == *local)
            {
                continue;
            }
            let Operand::Place(data) = &args[0].value else {
                continue;
            };
            if tracked(data)
                && private_reads(module, f, data, temp, local, &pair[0], &pair[1])
                && live_through_reads(f, block, i + 2, data, local)
            {
                result.insert(local.clone(), temp.clone());
            }
        }
    }
    result
}

impl FunctionCompiler<'_> {
    pub(super) fn defer_decoded_text(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> Result<bool, String> {
        if !self.decoded_temporaries.contains(target) {
            return Ok(false);
        }
        let Rvalue::Call { args, .. } = value else {
            return Ok(false);
        };
        let mut vars = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let Operand::Place(place) = &arg.value else {
                return Ok(false);
            };
            if index > 0
                && !matches!(
                    self.local_type(place)?,
                    DirectType::Scalar(ScalarKind::Int64)
                )
            {
                return Ok(false);
            }
            // A followed loan can be read through its original list. It
            // need not even have a box in the local.
            if (index == 0 && !self.owns_counted_handle(place))
                || self.view_places.contains_key(place)
                || self.loan_locals.contains(place)
                || self.addressed_members.contains_key(place)
            {
                return Ok(false);
            }
            let Some([var]) = self.variables.get(place).map(Vec::as_slice) else {
                return Ok(false);
            };
            vars.push(*var);
        }
        let args = vars
            .into_iter()
            .map(|v| self.builder.use_var(v))
            .collect::<Vec<_>>();
        let ptr = self
            .builder
            .call(self.runtime[RuntimeFn::ByteTextView], &args)
            .results[0];
        let fast = self.builder.create_block();
        let slow = self.builder.create_block();
        let join = self.builder.create_block();
        for _ in 0..3 {
            self.builder.append_block_param(join, types::I64);
        }
        self.builder.brif(ptr, fast, &[], slow, &[]);
        self.builder.switch_to_block(fast);
        self.builder.seal_block(fast);
        let zero = self.builder.iconst(types::I64, 0);
        let len = self.builder.isub(args[2], args[1]);
        self.builder.jump(join, &[zero, ptr, len]);
        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        let ty = self.type_of_place(target)?;
        let decoded = self.compile_rvalue_for_target(value, &ty)?;
        let owner = self.transfer_owned_opaque_value(&decoded);
        let (ptr, len) = self.str_box_words(owner);
        self.builder.jump(join, &[owner, ptr, len]);
        self.builder.switch_to_block(join);
        self.builder.seal_block(join);
        let result = self.builder.block_params(join);
        self.deferred_str_copies.insert(
            target.into(),
            str_slots::ViewArgument {
                owner: result[0],
                ptr: result[1],
                len: result[2],
                released: Some(result[0]),
            },
        );
        Ok(true)
    }
}
