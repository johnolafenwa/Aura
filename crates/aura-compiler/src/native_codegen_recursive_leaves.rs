//! Inline a few terminal arms of a recursive enum walk at its recursive
//! calls. All operands have already been evaluated and are borrowed.
//! Every failed guard takes the original call, including its diagnostics,
//! stack check, cleanup and argument handling.

use super::*;
use classes::SlotKind;

#[derive(Clone)]
pub(super) struct Plan {
    name: String,
    access: i64,
    arms: Vec<Arm>,
}

#[derive(Clone, Copy)]
struct Arm {
    tag: i64,
    offset: i32,
    read: Read,
}

#[derive(Clone, Copy)]
enum Read {
    Number,
    Index(usize),
    Key(usize),
}

/// Require the exact payload, optional local copy, lookup and return.
/// A guard, contract check, effect or other observation ends the prefix.
fn terminal(f: &MirFunction, block: &BasicBlock, payload: &str) -> Option<Read> {
    let Terminator::Return(Operand::Place(result)) = &block.terminator else {
        return None;
    };
    let (key, rest) = match block.instructions.as_slice() {
        [Instruction::Assign {
            target,
            value: Rvalue::Use(Operand::Place(source)),
        }, rest @ ..]
            if source == payload && target.starts_with("%t") =>
        {
            (target.as_str(), rest)
        }
        body => (payload, body),
    };
    if rest.is_empty() && key == result {
        return Some(Read::Number);
    }
    let [Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op,
                        receiver: Some(Operand::Place(collection)),
                        receiver_place: Some(place),
                    },
                args,
                ..
            },
    }, releases @ ..] = rest
    else {
        return None;
    };
    if result != target
        || collection != place
        || !matches!(args.as_slice(), [
        MirArg { value: Operand::Place(p), .. },
        MirArg { value: Operand::Int(_), .. },
        MirArg { value: Operand::Int(_), .. },
    ] if p == key)
        || args.iter().any(|a| a.writeback_place.is_some())
    {
        return None;
    }
    let pos = f.params.iter().position(|p| p.name == *collection)?;
    let Type::Named(name, types) = &f.params[pos].ty else {
        return None;
    };
    match op {
        RuntimeOp::Dict(DictOp::Index)
            if name == "dict"
                && types == &[Type::named("str"), Type::named("int64")]
                && key == payload
                && matches!(releases, [Instruction::Release {place}] if place == payload) =>
        {
            Some(Read::Key(pos))
        }
        RuntimeOp::List(ListOp::IndexScalar(_))
            if name == "list" && types == &[Type::named("int64")] && releases.is_empty() =>
        {
            Some(Read::Index(pos))
        }
        _ => None,
    }
}

fn arm(f: &MirFunction, record: &enums::EnumRecord, label: &str) -> Option<(Arm, String)> {
    let block = |name: &str| f.blocks.iter().find(|b| b.label == name);
    let test = block(label)?;
    let Terminator::Match {
        scrutinee: Operand::Place(subject),
        arms,
        otherwise,
    } = &test.terminator
    else {
        return None;
    };
    let [case] = arms.as_slice() else { return None };
    if !test.instructions.is_empty() || subject != &f.params[0].name || case.wildcard {
        return None;
    }
    let variant = case.variant_name.as_deref()?;
    let tag = record.variant_index(variant)?;
    if record.payload_count(tag) != 1 {
        return None;
    }
    let matched = block(&case.label)?;
    let [Instruction::Assign {
        target,
        value:
            Rvalue::VariantPayload {
                scrutinee: Operand::Place(source),
                variant_name,
                index: 0,
            },
    }] = matched.instructions.as_slice()
    else {
        return None;
    };
    let Terminator::Goto(body) = &matched.terminator else {
        return None;
    };
    if source != subject || variant_name != variant || !target.starts_with("%t") {
        return None;
    }
    let read = terminal(f, block(body)?, target)?;
    let ty = match read {
        Read::Number | Read::Index(_) => DirectType::Scalar(ScalarKind::Int64),
        Read::Key(_) => DirectType::Opaque(Type::named("str")),
    };
    if record.payload_type(tag, 0) != &direct_type_to_type(&ty) {
        return None;
    }
    let slot = record.payload_slot(tag, 0, &ty)?;
    match (&slot.kind, read) {
        (SlotKind::Handle, Read::Key(_)) => (),
        (SlotKind::Leaves(words), Read::Number | Read::Index(_)) if matches!(words.as_slice(), [w] if w.kind == ScalarKind::Int64 && w.offset == slot.offset) => {
            ()
        }
        _ => return None,
    }
    Some((
        Arm {
            tag: tag as i64,
            offset: slot.offset,
            read,
        },
        otherwise.clone(),
    ))
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_recursive_leaves(&mut self, f: &MirFunction) -> Result<(), String> {
        if f.receiver.is_some()
            || f.return_type != Type::named("int64")
            || f.params.is_empty()
            || !f
                .params
                .iter()
                .all(|p| p.passing == MirReceiverKind::Borrow)
            || !self
                .function_param_types
                .get(&f.name)
                .is_some_and(|params| params.iter().all(|p| matches!(p, DirectType::Opaque(_))))
        {
            return Ok(());
        }
        let first = DirectType::Opaque(f.params[0].ty.clone());
        let Some(record) = self.enum_record_of(&first)? else {
            return Ok(());
        };
        let mut arms = Vec::new();
        let mut next = f.entry.clone();
        while arms.len() < 3 {
            let Some((leaf, tail)) = arm(f, &record, &next) else {
                break;
            };
            arms.push(leaf);
            next = tail;
        }
        if !arms.is_empty() {
            self.recursive_leaves = Some(Plan {
                name: f.name.clone(),
                access: record.access,
                arms,
            });
        }
        Ok(())
    }

    pub(super) fn call_recursive_leaves(
        &mut self,
        name: &str,
        function: FuncRef,
        args: &[Val],
    ) -> Vec<Val> {
        use aura_runtime::native_runtime::{direct_list_layout, DirectListAccess};

        let Some(plan) = self
            .recursive_leaves
            .as_ref()
            .filter(|p| p.name == name)
            .cloned()
        else {
            return self.builder.call(function, args).results;
        };
        let slow = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(done, types::I64);
        let object = args[0];
        let layout = direct_list_layout();
        let access = self.emit_list_access(object, &layout);
        let typed = self.builder.icmp_imm(IntCC::Equal, access, plan.access);
        let cases = self.builder.create_block();
        self.builder.brif(typed, cases, &[], slow, &[]);
        self.builder.switch_to_block(cases);
        self.builder.seal_block(cases);
        let tag = self.variant_index_of(object);
        let data = self.class_block(object);
        for (i, arm) in plan.arms.iter().enumerate() {
            let next = if i + 1 == plan.arms.len() {
                slow
            } else {
                self.builder.create_block()
            };
            let read = self.builder.create_block();
            let matched = self.builder.icmp_imm(IntCC::Equal, tag, arm.tag);
            self.builder.brif(matched, read, &[], next, &[]);
            self.builder.switch_to_block(read);
            self.builder.seal_block(read);
            let word = self
                .builder
                .load(types::I64, MemFlags::trusted(), data, arm.offset);
            let value = match arm.read {
                Read::Number => word,
                Read::Key(pos) => {
                    let slot = self.builder.create_sized_stack_slot(8, 3);
                    let out = self.builder.stack_addr(types::I64, slot, 0);
                    let call = self.builder.call(
                        self.runtime[RuntimeFn::MapTryInlineWord],
                        &[args[pos], word, out],
                    );
                    let hit = self.builder.create_block();
                    self.builder.brif(call.results[0], hit, &[], slow, &[]);
                    self.builder.switch_to_block(hit);
                    self.builder.seal_block(hit);
                    self.builder.load(types::I64, MemFlags::trusted(), out, 0)
                }
                Read::Index(pos) => {
                    let list = args[pos];
                    let kind = self.emit_list_access(list, &layout);
                    let ok =
                        self.builder
                            .icmp_imm(IntCC::Equal, kind, DirectListAccess::Int64 as i64);
                    let check = self.builder.create_block();
                    self.builder.brif(ok, check, &[], slow, &[]);
                    self.builder.switch_to_block(check);
                    self.builder.seal_block(check);
                    let len =
                        self.builder
                            .load(types::I64, MemFlags::trusted(), list, layout.len_offset);
                    let in_range = self.builder.icmp(IntCC::UnsignedLessThan, word, len);
                    let hit = self.builder.create_block();
                    self.builder.brif(in_range, hit, &[], slow, &[]);
                    self.builder.switch_to_block(hit);
                    self.builder.seal_block(hit);
                    let base = self.class_block(list);
                    let offset = self.builder.imul_imm(word, 8);
                    let address = self.builder.iadd(base, offset);
                    self.builder
                        .load(types::I64, MemFlags::trusted(), address, 0)
                }
            };
            self.builder.jump(done, &[value]);
            if next != slow {
                self.builder.switch_to_block(next);
                self.builder.seal_block(next);
            }
        }
        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        let call = self.builder.call(function, args);
        self.builder.jump(done, &call.results);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        vec![self.builder.block_params(done)[0]]
    }
}
