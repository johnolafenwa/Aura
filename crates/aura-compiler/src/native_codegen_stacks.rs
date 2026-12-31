//! Keep the address, length and capacity of a private scalar stack in
//! registers across control flow. The list still owns its buffer, and the
//! header gets the current length before a read or a runtime operation.
//! Dropping this private list needs only its allocation. The stored
//! length always describes initialized scalars with no destructor.
//!
//! No alias, whole-list operation or mutation other than append and a
//! final-element pop may reach the list. Growth asks the runtime to push
//! and checks the resulting layout and exclusive room before caching it.
//! A zero cached length and capacity always forces a runtime operation.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};
use crate::runtime_ops::ArgDefault;

/// One list literal, followed only by reads and stack operations.
pub(super) fn candidates(function: &MirFunction) -> Vec<String> {
    use super::list_snapshots::root;
    let instructions = || function.blocks.iter().flat_map(|b| &b.instructions);
    let mut names = Vec::new();
    for init in instructions() {
        let Instruction::Assign {
            target: name,
            value:
                Rvalue::VecLiteral {
                    elements,
                    element_type,
                },
        } = init
        else {
            continue;
        };
        if *element_type != Type::named("int64")
            || name.contains('.')
            || function.params.iter().any(|p| &p.name == name)
        {
            continue;
        }
        let mut push = false;
        let mut pop = false;
        let mut tests_empty = false;
        let mut mentions = Vec::new();
        let safe = function.blocks.iter().all(|block| {
            if terminator_place_mentions(&block.terminator)
                .into_iter()
                .any(|place| root(place) == name)
            {
                return false;
            }
            block.instructions.iter().all(|inst| {
                if std::ptr::eq(inst, init)
                    || matches!(inst, Instruction::Release {place} if place == name)
                {
                    return true;
                }
                if matches!(inst, Instruction::Assign {target,..} if root(target) == name) {
                    return false;
                }
                mentions.clear();
                instruction_place_mentions(inst, &mut mentions);
                let count = mentions.iter().filter(|p| root(p) == name).count();
                if count == 0 {
                    return true;
                }
                let Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    op: RuntimeOp::List(op),
                                    receiver: Some(Operand::Place(place)),
                                    receiver_place: Some(base),
                                    ..
                                },
                            args,
                            ..
                        },
                    ..
                } = inst
                else {
                    return false;
                };
                if count != 2 || place != name || base != name {
                    return false;
                }
                match op {
                    ListOp::PushScalar(ScalarElement::Int64) => push = true,
                    ListOp::Pop
                        if matches!(
                            args.as_slice(),
                            [MirArg {
                                value: Operand::Default(ArgDefault::Int64(-1)),
                                ..
                            }]
                        ) =>
                    {
                        pop = true
                    }
                    ListOp::IndexScalar(ScalarElement::Int64)
                    | ListOp::IndexScalarUnchecked(ScalarElement::Int64)
                    | ListOp::Len => {}
                    ListOp::IsEmpty => tests_empty = true,
                    _ => return false,
                }
                true
            })
        });
        // A populated stack needs an initial buffer read and three
        // live words. Only pay for that to avoid an is_empty call.
        // A plain length comparison already reads the list header.
        if safe && pop && push && (elements.is_empty() || tests_empty) {
            names.push(name.clone());
        }
    }
    names
}

#[derive(Clone, Copy)]
pub(super) struct Stack {
    elements: Var,
    len: Var,
    room: Var,
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_stacks(
        &mut self,
        function: &MirFunction,
        fills: &HashMap<&str, fills::Fill<'_>>,
    ) {
        for name in candidates(function) {
            // Bulk filling can bypass the append body altogether.
            if fills.values().any(|fill| fill.list == name) || !self.owns_counted_handle(&name) {
                continue;
            }
            let stack = Stack {
                elements: self.declare_word_var(),
                len: self.declare_word_var(),
                room: self.declare_word_var(),
            };
            self.clear_stack(stack);
            self.scalar_stacks.insert(name, stack);
        }
    }

    pub(super) fn clear_stack(&mut self, stack: Stack) {
        let zero = self.builder.iconst(types::I64, 0);
        for var in [stack.elements, stack.len, stack.room] {
            self.builder.def_var(var, zero);
        }
    }

    /// Cache a confined int64 buffer only when no other list shares it.
    /// Read the actual header after the call, never a loop's view of it.
    pub(super) fn reload_stack(&mut self, stack: Stack, list: Val) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let flags = MemFlags::trusted_in;
        let access = self
            .builder
            .uload32(flags(AliasClass::BoxAccess), list, layout.access_offset);
        let room = self
            .builder
            .uload32(flags(AliasClass::BoxRoom), list, layout.capacity_offset);
        let len = self.builder.load(
            types::I64,
            flags(AliasClass::BoxLen),
            list,
            layout.len_offset,
        );
        let elements = self.builder.load(
            types::I64,
            flags(AliasClass::BoxElements),
            list,
            layout.elements_offset,
        );
        let (wanted, _) = scalar_list_slot(ScalarElement::Int64);
        let typed = self.builder.icmp_imm(IntCC::Equal, access, wanted as i64);
        let zero = self.builder.iconst(types::I64, 0);
        let room = self.builder.select(typed, room, zero);
        let held = self.builder.icmp_imm(IntCC::NotEqual, room, 0);
        let len = self.builder.select(held, len, zero);
        self.builder.def_var(stack.elements, elements);
        self.builder.def_var(stack.room, room);
        self.builder.def_var(stack.len, len);
    }

    /// Only nonzero room makes the cached length authoritative.
    pub(super) fn stack_len(&mut self, stack: Stack, list: Val) -> Val {
        let len = self.builder.use_var(stack.len);
        let held = self.builder.use_var(stack.room);
        let slow = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(done, types::I64);
        self.builder.set_cold_block(slow);
        self.builder.brif(held, done, &[len], slow, &[]);
        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        let len = self
            .builder
            .call(self.runtime[RuntimeFn::VecLen], &[list])
            .results[0];
        self.builder.jump(done, &[len]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        self.builder.block_params(done)[0]
    }

    pub(super) fn publish_stack(&mut self, stack: Stack, list: Val) {
        let held = self.builder.use_var(stack.room);
        let store = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.brif(held, store, &[], done, &[]);
        self.builder.switch_to_block(store);
        self.builder.seal_block(store);
        let len = self.builder.use_var(stack.len);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        self.builder.store(
            MemFlags::trusted_in(AliasClass::BoxLen),
            len,
            list,
            layout.len_offset,
        );
        self.builder.jump(done, &[]);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
    }

    pub(super) fn push_stack(
        &mut self,
        stack: Stack,
        list: Val,
        bits: Val,
        function: FuncRef,
        words: &[Val],
    ) {
        let len = self.builder.use_var(stack.len);
        let room = self.builder.use_var(stack.room);
        let full = self
            .builder
            .icmp(IntCC::UnsignedGreaterThanOrEqual, len, room);
        let grow = self.builder.create_block();
        let push = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.set_cold_block(grow);
        self.builder.brif(full, grow, &[], push, &[]);

        self.builder.switch_to_block(push);
        self.builder.seal_block(push);
        let elements = self.builder.use_var(stack.elements);
        let item = self.scalar_list_element(elements, len, 8);
        self.store_list_element(ScalarElement::Int64, bits, item);
        let next = self.builder.iadd_imm(len, 1);
        self.builder.def_var(stack.len, next);
        self.builder.jump(done, &[]);

        self.builder.switch_to_block(grow);
        self.builder.seal_block(grow);
        self.publish_stack(stack, list);
        self.builder.call(function, words);
        self.reload_stack(stack, list);
        self.builder.jump(done, &[]);

        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
    }

    pub(super) fn pop_stack(&mut self, stack: Stack, list: Val) -> Val {
        let len = self.builder.use_var(stack.len);
        let pop = self.builder.create_block();
        let slow = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.append_block_param(done, types::I64);
        self.builder.set_cold_block(slow);
        self.builder.brif(len, pop, &[], slow, &[]);

        self.builder.switch_to_block(pop);
        self.builder.seal_block(pop);
        let last = self.builder.iadd_imm(len, -1);
        let elements = self.builder.use_var(stack.elements);
        let item = self.scalar_list_element(elements, last, 8);
        let bits = self.load_list_element(ScalarElement::Int64, item);
        self.builder.def_var(stack.len, last);
        self.builder.jump(done, &[bits]);

        self.builder.switch_to_block(slow);
        self.builder.seal_block(slow);
        self.publish_stack(stack, list);
        // Empty stacks retain the ordinary diagnostic. For an uncached
        // stack the room stays zero until the next successful push.
        let kind = self
            .builder
            .iconst(types::I64, ScalarKind::Int64.direct_kind_word());
        let bits = self
            .builder
            .call(self.runtime[RuntimeFn::VecPopScalar], &[list, kind])
            .results[0];
        self.builder.jump(done, &[bits]);

        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        self.builder.block_params(done)[0]
    }
}
