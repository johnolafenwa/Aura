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

/// A recognized decoder may have a literal fallback on malformed UTF-8.
/// Analyze both arms once per function, independently of its call sites.
pub(super) type Decoders = HashMap<String, Option<String>>;

pub(super) fn decoders(module: &MirModule) -> Decoders {
    module
        .functions
        .iter()
        // Replacing the call must not skip a release in its prologue
        // or epilogue. The validated borrowing set guarantees this.
        .filter(|f| module.borrowing.contains(&f.name) && decoder(f).is_some())
        .map(|f| (f.name.clone(), error_literal(f).map(str::to_owned)))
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

/// The successful path has already passed `decoder`. On a decode error,
/// require an exact match on the same Result, its release and a literal.
/// A call, effect or computed return must run at the original decoder.
fn error_literal(function: &MirFunction) -> Option<&str> {
    let find = |label: &str| function.blocks.iter().find(|b| b.label == label);
    let Terminator::Match {
        scrutinee: Operand::Place(result),
        otherwise,
        ..
    } = &find(&function.entry)?.terminator
    else {
        return None;
    };
    let test = find(otherwise)?;
    let Terminator::Match {
        scrutinee: Operand::Place(error),
        arms,
        ..
    } = &test.terminator
    else {
        return None;
    };
    let [arm] = arms.as_slice() else { return None };
    if error != result
        || !test.instructions.is_empty()
        || arm.wildcard
        || arm.enum_name.as_deref() != Some("Result")
        || arm.variant_name.as_deref() != Some("Err")
    {
        return None;
    }
    let release = find(&arm.label)?;
    let Terminator::Goto(label) = &release.terminator else {
        return None;
    };
    if !matches!(release.instructions.as_slice(), [Instruction::Release { place }] if place == result)
    {
        return None;
    }
    let body = find(label)?;
    let Terminator::Return(Operand::String(literal)) = &body.terminator else {
        return None;
    };
    body.instructions.is_empty().then_some(literal)
}

pub(super) enum Consumer {
    View,
    AppendOr { receiver: String, fallback: String },
}

/// Restrict the borrow to an immediately following append. The compiler
/// can lend the destination field between the two, but may not change
/// the source, release it or pass control to another function.
pub(super) fn appends(function: &MirFunction, decoders: &Decoders) -> HashMap<String, Consumer> {
    let mut names = HashMap::new();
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
            if !decoders.contains_key(name)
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
                                receiver_place,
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
                let consumer = match (receiver_place, &decoders[name]) {
                    (Some(receiver), Some(literal)) if receiver == list => Consumer::AppendOr {
                        receiver: receiver.clone(),
                        fallback: literal.to_owned(),
                    },
                    _ => Consumer::View,
                };
                names.insert(target.clone(), consumer);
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
    names.retain(|name, _| counts.get(name.as_str()) == Some(&2));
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
                        if root(target) != data && borrowed_argument(module, value, data) => {}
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

/// Keep the words returned by a successful decoder for a local read by
/// several branches. The local owns the ordinary result on a miss.
pub(super) fn locals(
    module: &MirModule,
    f: &MirFunction,
    decoders: &Decoders,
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
            if !decoders.contains_key(name)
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
                && source_stable_until_release(f, block, i + 2, data, local)
            {
                result.insert(local.clone(), temp.clone());
            }
        }
    }
    result
}

pub(super) struct PendingAppend {
    temp: String,
    owner: Val,
    bytes: Val,
    len: Val,
    fallback: (Val, Val),
}

impl FunctionCompiler<'_> {
    /// The append owns validation in this case. Branch to the original
    /// decoder for shared or untyped storage and any endpoint that could
    /// require normalization or a slice diagnostic.
    fn append_slice(&mut self, list: Val, start: Val, end: Val, slow: Blk, fast: Blk) -> Val {
        use list_snapshots::ViewWord;
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let check = self.builder.create_block();
        self.emit_list_access_check(
            list,
            aura_runtime::native_runtime::DirectListAccess::Uint8,
            &layout,
            slow,
            check,
        );
        self.builder.switch_to_block(check);
        self.builder.seal_block(check);
        let len = self.list_view_word(list, ViewWord::Len);
        let data = self.list_view_word(list, ViewWord::Elements);
        // Both negative endpoints compare above every valid list length.
        let ordered = self
            .builder
            .icmp(IntCC::UnsignedLessThanOrEqual, start, end);
        let fits = self.builder.icmp(IntCC::UnsignedLessThanOrEqual, end, len);
        let present = self.builder.icmp_imm(IntCC::NotEqual, data, 0);
        let valid = self.builder.band(ordered, fits);
        let valid = self.builder.band(valid, present);
        self.builder.brif(valid, fast, &[], slow, &[]);
        self.builder.switch_to_block(fast);
        self.builder.seal_block(fast);
        self.builder.iadd(data, start)
    }

    pub(super) fn push_decoded_bytes(&mut self, list: Val, operand: &Operand) -> bool {
        let Some(append) = &self.pending_decoded_append else {
            return false;
        };
        if !matches!(operand, Operand::MovePlace(name) if name == &append.temp) {
            return false;
        }
        self.builder.call(
            self.runtime[RuntimeFn::VecPushBytesOr],
            &[
                list,
                append.bytes,
                append.len,
                append.fallback.0,
                append.fallback.1,
            ],
        );
        let owner = append.owner;
        self.pending_decoded_append = None;
        self.release_view_arguments(vec![owner]);
        true
    }

    pub(super) fn defer_decoded_text(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> Result<bool, String> {
        if !self.decoded_temporaries.contains_key(target) {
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
        // A join or a named string reads an actual str. Only a single
        // append with a literal error arm can consume unvalidated bytes.
        let fallback = match &self.decoded_temporaries[target] {
            Consumer::AppendOr { receiver, fallback }
                if !self.private_joins.contains_key(receiver) =>
            {
                Some(fallback.clone())
            }
            _ => None,
        };
        let fast = self.builder.create_block();
        let slow = self.builder.create_block();
        let join = self.builder.create_block();
        for _ in 0..3 {
            self.builder.append_block_param(join, types::I64);
        }
        let ptr = if fallback.is_some() {
            self.append_slice(args[0], args[1], args[2], slow, fast)
        } else {
            let ptr = self
                .builder
                .call(self.runtime[RuntimeFn::ByteTextView], &args)
                .results[0];
            self.builder.brif(ptr, fast, &[], slow, &[]);
            self.builder.switch_to_block(fast);
            self.builder.seal_block(fast);
            ptr
        };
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
        if let Some(literal) = fallback {
            self.pending_decoded_append = Some(PendingAppend {
                temp: target.to_owned(),
                owner: result[0],
                bytes: result[1],
                len: result[2],
                fallback: self.string_constant(literal.as_bytes())?,
            });
            return Ok(true);
        }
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
