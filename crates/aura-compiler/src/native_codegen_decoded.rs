//! Eliminate the temporary string between decoding a byte slice and
//! appending it. Only the success path of a known direct callee is
//! replaced. A miss calls it at the original point, before the append.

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

impl FunctionCompiler<'_> {
    pub(super) fn defer_decoded_append(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> Result<bool, String> {
        if !self.decoded_appends.contains(target) {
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
