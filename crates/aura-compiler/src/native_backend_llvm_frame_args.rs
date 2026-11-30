//! The task's frame stack address handed from a caller to its callee.
//!
//! A function that pushes a frame record asks the runtime for the address
//! of the running task's frame stack (`aura_direct_frame_stack`). Its
//! caller usually holds that address already: it asked for it when it was
//! entered itself. The accessor is a call of about ten instructions, paid
//! by every call of a function with a frame, and a recursive function pays
//! it at every level.
//!
//! [`LlvmModule::frame_stack_takers`] names the functions that read the
//! address on every way to a return, from the bodies as the emitter built
//! them, so every unit of the object knows the same names.
//! [`pass_frame_stacks`] gives each of them a second symbol that holds its
//! body and takes the address as one more argument. The function itself
//! becomes a wrapper that reads the address and calls the body, for the
//! callers that know only the function: the runtime, and a function
//! value. A direct call of the function becomes a call of its body, with
//! the address the calling body took, or with one read just before the
//! call where the caller took none.
//!
//! The handed address is exact. A read just before a call returns what
//! the callee's own first read would return. In a function that calls
//! nothing that switches stacks, every read one activation makes returns
//! the same address (see [`super::frame_stacks`]), so the address such a
//! body took stands in for every read it makes and for a read before any
//! call it makes. A body that does call something that switches stacks
//! keeps its reads, ignores the address it took, and reads before each
//! call. LLVM's passes decide that from the unit's own code, after the
//! helpers marked for inlining are inlined, so the names only say which
//! functions have a body symbol, never whether an address may be reused.
//!
//! A function that returns on some way without a read (its frame is
//! pushed only where it calls out) keeps one symbol: the address would be
//! read for every call of it. A function that calls itself, such as a walk
//! of a tree whose leaves push no frame, gets a body symbol all the same
//! when it reads on some way: most of its calls come from itself, holding
//! the address, and only a call from outside reads one it might not need.

use std::collections::{HashMap, HashSet};

use inkwell::attributes::AttributeLoc;
use inkwell::llvm_sys::core::{
    LLVMBuildCall2, LLVMGetInstructionCallConv, LLVMGetNumArgOperands, LLVMGetOperand,
    LLVMGetTailCallKind, LLVMGlobalGetValueType, LLVMInstructionEraseFromParent,
    LLVMReplaceAllUsesWith, LLVMSetInstructionCallConv, LLVMSetTailCallKind,
};
use inkwell::llvm_sys::prelude::LLVMValueRef;
use inkwell::module::{Linkage, Module};
use inkwell::types::BasicType;
use inkwell::values::{
    AsValueRef, BasicMetadataValueEnum, BasicValueEnum, FunctionValue, InstructionValue,
};
use inkwell::GlobalVisibility;

use super::frame_stacks::{direct_callee, switches_frame_stack};
use super::{op_targets, FunctionIr, LlvmModule, Op};
use crate::runtime_abi::RuntimeFn;

/// What a body's symbol adds to its function's name. No source name holds
/// a dot, so no function of the program has this name.
const BODY_SUFFIX: &str = ".fs";

impl LlvmModule {
    /// The names of the functions that get a body symbol: each one with a
    /// body that calls nothing that switches stacks by name and, on every
    /// way from its entry to a return, calls the accessor or another such
    /// function, or that calls itself and does so on some way. A way that
    /// ends in a trap may call neither.
    pub(super) fn frame_stack_takers(&self) -> HashSet<String> {
        let accessor = RuntimeFn::FrameStack.symbol();
        let mut takes = vec![false; self.functions.len()];
        // A call of a taker counts as a read, so the search runs until a
        // round finds no more.
        loop {
            let mut changed = false;
            for (index, decl) in self.functions.iter().enumerate() {
                let Some(body) = decl.body.as_ref().filter(|_| !takes[index]) else {
                    continue;
                };
                let callee = |inst: &u32| match &body.insts[*inst as usize].op {
                    Op::Call(callee, _) => Some(body.func_refs[callee.0 as usize].0 as usize),
                    _ => None,
                };
                let switches = body.layout.iter().any(|block| {
                    body.blocks[*block as usize]
                        .insts
                        .iter()
                        .filter_map(callee)
                        .any(|callee| switches_frame_stack(&self.functions[callee].name))
                });
                let reads = |block: u32| {
                    body.blocks[block as usize]
                        .insts
                        .iter()
                        .filter_map(callee)
                        .any(|callee| takes[callee] || self.functions[callee].name == accessor)
                };
                // A function that calls itself is mostly entered from
                // itself, on a way that reads, so its leaves take the
                // address their caller holds and only a call from outside
                // reads where the function might not have.
                let calls_itself = || {
                    body.layout.iter().any(|block| {
                        body.blocks[*block as usize]
                            .insts
                            .iter()
                            .filter_map(callee)
                            .any(|callee| callee == index)
                    })
                };
                let reads_somewhere = || body.layout.iter().any(|block| reads(*block));
                if !switches
                    && (body.reads_on_every_way(&reads) || (calls_itself() && reads_somewhere()))
                {
                    takes[index] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.functions
            .iter()
            .zip(takes)
            .filter(|(_, takes)| *takes)
            .map(|(decl, _)| decl.name.clone())
            .collect()
    }
}

impl FunctionIr {
    /// Whether every way from the entry to a return passes a block that
    /// `reads` holds for.
    fn reads_on_every_way(&self, reads: &dyn Fn(u32) -> bool) -> bool {
        let mut pending = self.layout.first().copied().into_iter().collect::<Vec<_>>();
        let mut seen = pending.iter().copied().collect::<HashSet<_>>();
        while let Some(block) = pending.pop() {
            if reads(block) {
                continue;
            }
            let last = self.blocks[block as usize]
                .insts
                .last()
                .expect("a block of the layout ends in a terminator");
            let op = &self.insts[*last as usize].op;
            if matches!(op, Op::Return(_)) {
                return false;
            }
            for target in op_targets(op) {
                if seen.insert(target.0) {
                    pending.push(target.0);
                }
            }
        }
        !self.layout.is_empty()
    }
}

/// Gives every function of `module` that `takers` names a body symbol
/// that takes the frame stack address, and makes every direct call of
/// such a function a call of its body (see the module documentation).
/// Returns how many calls hand over an address their caller took.
pub(super) fn pass_frame_stacks(module: &Module<'_>, takers: &HashSet<String>) -> usize {
    let Some(accessor) = module.get_function(RuntimeFn::FrameStack.symbol()) else {
        return 0;
    };
    let mut callers = Vec::new();
    let mut functions = Vec::new();
    let mut function = module.get_first_function();
    while let Some(current) = function {
        if takers.contains(&*current.get_name().to_string_lossy()) {
            functions.push(current);
        } else if current.count_basic_blocks() > 0 {
            callers.push((current, None));
        }
        function = current.get_next_function();
    }
    let mut body_of = HashMap::new();
    for function in functions {
        let body = declare_body(module, function, accessor);
        body_of.insert(function.as_value_ref(), body);
        if function.count_basic_blocks() > 0 {
            let keeps_stack = !switches(function);
            split(module, function, body, accessor, keeps_stack);
            callers.push((body, body.get_last_param().filter(|_| keeps_stack)));
        }
    }
    let builder = module.get_context().create_builder();
    let mut handed = 0;
    for (caller, address) in callers {
        let calls = caller
            .get_basic_block_iter()
            .flat_map(|block| block.get_instructions())
            .filter_map(|instruction| {
                let callee = direct_callee(instruction)?;
                Some((instruction, *body_of.get(&callee.as_value_ref())?))
            })
            .collect::<Vec<_>>();
        handed += usize::from(address.is_some()) * calls.len();
        for (call, callee) in calls {
            builder.position_before(&call);
            let address = address.unwrap_or_else(|| read(&builder, accessor));
            hand_over(&builder, call, callee, address);
        }
    }
    handed
}

/// Whether `function` calls, by name, something that switches stacks.
fn switches(function: FunctionValue<'_>) -> bool {
    function
        .get_basic_block_iter()
        .flat_map(|block| block.get_instructions())
        .filter_map(direct_callee)
        .any(|callee| switches_frame_stack(&callee.get_name().to_string_lossy()))
}

/// A read of the frame stack address where the builder stands.
fn read<'ctx>(
    builder: &inkwell::builder::Builder<'ctx>,
    accessor: FunctionValue<'ctx>,
) -> BasicValueEnum<'ctx> {
    builder
        .build_call(accessor, &[], "")
        .expect("the builder stands in a block")
        .try_as_basic_value()
        .expect_basic("the accessor returns the address")
}

/// The places of a function's attributes: the function, the result, and
/// each of `params` parameters.
fn attribute_places(params: u32) -> impl Iterator<Item = AttributeLoc> {
    [AttributeLoc::Function, AttributeLoc::Return]
        .into_iter()
        .chain((0..params).map(AttributeLoc::Param))
}

/// Declares the body symbol of `function`: its signature with the frame
/// stack address as one more parameter, its convention and attributes,
/// and its linkage, hidden where other units see it.
fn declare_body<'ctx>(
    module: &Module<'ctx>,
    function: FunctionValue<'ctx>,
    accessor: FunctionValue<'ctx>,
) -> FunctionValue<'ctx> {
    let signature = function.get_type();
    let address_type = accessor
        .get_type()
        .get_return_type()
        .expect("the accessor returns the address");
    let mut params = signature.get_param_types();
    params.push(address_type.into());
    let body_type = match signature.get_return_type() {
        Some(result) => result.fn_type(&params, false),
        None => module.get_context().void_type().fn_type(&params, false),
    };
    let name = format!("{}{BODY_SUFFIX}", function.get_name().to_string_lossy());
    let linkage = match function.get_linkage() {
        local @ (Linkage::Internal | Linkage::AvailableExternally) => local,
        _ => Linkage::External,
    };
    let body = module.add_function(&name, body_type, Some(linkage));
    if linkage != Linkage::Internal {
        body.as_global_value()
            .set_visibility(GlobalVisibility::Hidden);
    }
    body.set_call_conventions(function.get_call_conventions());
    for place in attribute_places(function.count_params()) {
        for attribute in function.attributes(place) {
            body.add_attribute(place, attribute);
        }
    }
    body
}

/// Moves the blocks of `function` to `body`, its body symbol, and leaves
/// `function` as a wrapper that reads the frame stack address and calls
/// `body`. With `keeps_stack`, the body calls nothing that switches
/// stacks, and the address it takes replaces every read it makes.
fn split<'ctx>(
    module: &Module<'ctx>,
    function: FunctionValue<'ctx>,
    body: FunctionValue<'ctx>,
    accessor: FunctionValue<'ctx>,
    keeps_stack: bool,
) {
    let context = module.get_context();
    for block in function.get_basic_blocks() {
        block
            .remove_from_function()
            .expect("the block is in the function");
        body.append_existing_basic_block(block);
    }
    let address = body.get_last_param().expect("the body takes the address");
    for (old, new) in function.get_param_iter().zip(body.get_param_iter()) {
        replace_uses(old.as_value_ref(), new);
    }
    let reads = body
        .get_basic_block_iter()
        .flat_map(|block| block.get_instructions())
        .filter(|instruction| keeps_stack && direct_callee(*instruction) == Some(accessor))
        .collect::<Vec<_>>();
    for read in reads {
        replace_uses(read.as_value_ref(), address);
        read.erase_from_basic_block();
    }

    let builder = context.create_builder();
    builder.position_at_end(context.append_basic_block(function, "entry"));
    let mut arguments = function
        .get_param_iter()
        .map(BasicMetadataValueEnum::from)
        .collect::<Vec<_>>();
    arguments.push(read(&builder, accessor).into());
    let call = builder
        .build_call(body, &arguments, "")
        .expect("the builder is in the entry block");
    call.set_call_convention(body.get_call_conventions());
    call.set_tail_call(true);
    let result = call.try_as_basic_value().basic();
    builder
        .build_return(result.as_ref().map(|value| value as _))
        .expect("the builder is in the entry block");
}

/// Makes every use of `old` a use of `new`.
fn replace_uses(old: LLVMValueRef, new: BasicValueEnum<'_>) {
    // SAFETY: both are live values of one module and of one type: a
    // parameter and the parameter that takes its place, or a call of the
    // accessor and the parameter of the type it returns.
    unsafe { LLVMReplaceAllUsesWith(old, new.as_value_ref()) }
}

/// Puts a call of `callee` with the arguments of `call` and `address`
/// where the builder stands, with the convention and tail kind of
/// `call`, and removes `call`. A lowered direct call has no attributes of
/// its own: LLVM reads its callee's, which the body has too.
fn hand_over<'ctx>(
    builder: &inkwell::builder::Builder<'ctx>,
    call: InstructionValue<'ctx>,
    callee: FunctionValue<'ctx>,
    address: BasicValueEnum<'ctx>,
) {
    let old = call.as_value_ref();
    // SAFETY: `old` is a live call instruction, so its first operands are
    // its arguments, and `callee` takes those and the address. The new
    // call has the type of the old one, whose uses it takes over before
    // the old one is removed.
    unsafe {
        let count = LLVMGetNumArgOperands(old);
        let mut arguments = (0..count)
            .map(|index| LLVMGetOperand(old, index))
            .collect::<Vec<_>>();
        arguments.push(address.as_value_ref());
        let new = LLVMBuildCall2(
            builder.as_mut_ptr(),
            LLVMGlobalGetValueType(callee.as_value_ref()),
            callee.as_value_ref(),
            arguments.as_mut_ptr(),
            count + 1,
            c"".as_ptr(),
        );
        LLVMSetInstructionCallConv(new, LLVMGetInstructionCallConv(old));
        LLVMSetTailCallKind(new, LLVMGetTailCallKind(old));
        LLVMReplaceAllUsesWith(old, new);
        LLVMInstructionEraseFromParent(old);
    }
}

#[cfg(test)]
#[path = "native_backend_llvm_frame_args_tests.rs"]
mod tests;
