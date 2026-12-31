//! Lane values as LLVM vectors.
//!
//! A `simd` lane value such as `F32x8` is a plain record of eight floats
//! (ADR-0087), and `a * b + c` is eight products and eight sums. LLVM's SLP
//! pass joins such lanes into vector instructions, from the ends of a
//! function up. It has no reason to keep the lanes in their order: the sum
//! `(l0 + l1) + (l2 + l3)` after a loop makes it carry the total as `l0, l2`
//! and `l1, l3`, and then every pass of the loop reorders what it loads.
//! Generated code also passes a `float32` as a `double`, and a total that a
//! loop carries stays one.
//!
//! This pass gives the lanes their order before LLVM's passes run, in two
//! steps:
//!
//! 1. [`join_results`] rewrites each lane method, a function that returns
//!    two, four, or eight doubles it computes in the same way, to work on
//!    one vector and to return its elements. It runs before LLVM inlines
//!    the method.
//! 2. [`join_phis`] turns the values a loop or a branch hands on lane by
//!    lane into one vector, where a vector instruction takes them all. It
//!    runs after inlining, once the locals are values.
//!
//! Each step computes the same operation on each lane, so every result has
//! the same bits. A module with no lane method is left as it is.

use std::collections::HashMap;

use inkwell::basic_block::BasicBlock;
use inkwell::builder::Builder;
use inkwell::intrinsics::Intrinsic;
use inkwell::module::Module;
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::TargetMachine;
use inkwell::types::{BasicTypeEnum, FloatType, StructType, VectorType};
use inkwell::values::{
    AsValueRef, BasicValue, BasicValueEnum, FunctionValue, InstructionOpcode, InstructionValue,
    PhiValue, VectorValue,
};

/// What makes values of the locals and folds the lanes that a method takes
/// out of a vector and the next puts back, before [`join_phis`] looks.
const PREPARE: &str = "sroa<modify-cfg>,instcombine<no-verify-fixpoint>,simplifycfg";

/// What the symbols of the methods of a lane class of floats hold.
const LANE_CLASSES: [&str; 2] = ["simd_F32x", "simd_F64x"];

/// The deepest expression a lane method joins.
const MAX_DEPTH: usize = 8;

/// The instruction that computes `value`, if one does.
fn computed<'ctx>(value: BasicValueEnum<'ctx>) -> Option<InstructionValue<'ctx>> {
    value.as_instruction_value()
}

fn operand<'ctx>(instruction: InstructionValue<'ctx>, index: u32) -> Option<BasicValueEnum<'ctx>> {
    instruction.get_operand(index)?.value()
}

/// The constant a lane number is.
fn lane_number(value: BasicValueEnum<'_>) -> Option<usize> {
    let BasicValueEnum::IntValue(value) = value else {
        return None;
    };
    usize::try_from(value.get_zero_extended_constant()?).ok()
}

fn is_lane_count(lanes: usize) -> bool {
    matches!(lanes, 2 | 4 | 8)
}

/// Rewrites the lane methods of `module` to work on vectors, and returns
/// whether it has any.
pub(super) fn join_results(
    module: &Module<'_>,
    machine: &TargetMachine,
) -> Result<bool, inkwell::support::LLVMString> {
    let mut joined = false;
    for function in module.get_functions() {
        if returned_lanes(function).is_some() {
            function.run_passes(PREPARE, machine, PassBuilderOptions::create())?;
            joined |= join_result(module, function) == Some(());
        }
    }
    Ok(joined)
}

/// The struct of doubles that `function` returns, when it is a method of a
/// `simd` lane class of floats.
fn returned_lanes(function: FunctionValue<'_>) -> Option<StructType<'_>> {
    let name = function.get_name().to_string_lossy();
    if function.count_basic_blocks() == 0 || !LANE_CLASSES.iter().any(|class| name.contains(class))
    {
        return None;
    }
    let BasicTypeEnum::StructType(shape) = function.get_type().get_return_type()? else {
        return None;
    };
    (is_lane_count(shape.count_fields() as usize) && shape.get_field_types_iter().all(is_double))
        .then_some(shape)
}

/// Rewrites `function` when it is one block that computes its lanes in the
/// same way.
fn join_result<'ctx>(module: &Module<'ctx>, function: FunctionValue<'ctx>) -> Option<()> {
    let shape = returned_lanes(function)?;
    let lanes = shape.count_fields() as usize;
    if function.count_basic_blocks() != 1 {
        return None;
    }
    let returned = function.get_first_basic_block()?.get_terminator()?;
    if returned.get_opcode() != InstructionOpcode::Return {
        return None;
    }
    let result = operand(returned, 0)?;
    // The fields, from the chain that puts them in the struct.
    let mut fields = vec![None; lanes];
    let mut inserts = Vec::new();
    let mut chain = result;
    while let Some(insert) = computed(chain) {
        if insert.get_opcode() != InstructionOpcode::InsertValue {
            return None;
        }
        let [index] = insert.get_indices()[..] else {
            return None;
        };
        fields[index as usize].get_or_insert(operand(insert, 1)?);
        inserts.push(insert);
        chain = operand(insert, 0)?;
    }
    let fields = fields.into_iter().collect::<Option<Vec<_>>>()?;
    let tree = Tree::of(&fields, 0)?;
    if !matches!(tree, Tree::Operation(..)) {
        return None;
    }
    let context = function.get_type().get_context();
    let builder = context.create_builder();
    // The last field may be computed after the first insertion, so the
    // vector goes where they all are.
    builder.position_before(&returned);
    let narrow = function.get_name().to_string_lossy().contains("simd_F32x");
    // Lanes of `float32` leave the vector as they are, and become the
    // doubles generated code passes one at a time.
    let widened = match &tree {
        Tree::Operation(operation, operands)
            if operation.get_opcode() == InstructionOpcode::FPExt =>
        {
            Some(&operands[0])
        }
        _ => None,
    };
    let vector = widened.unwrap_or(&tree).build(module, &builder, narrow)?;
    let mut joined = shape.get_undef().into();
    for lane in 0..lanes {
        let number = context.i32_type().const_int(lane as u64, false);
        let mut field = builder.build_extract_element(vector, number, "").ok()?;
        if widened.is_some() {
            field = builder
                .build_float_ext(field.into_float_value(), context.f64_type(), "")
                .ok()?
                .into();
        }
        joined = builder
            .build_insert_value(
                inkwell::values::AggregateValueEnum::StructValue(joined),
                field,
                lane as u32,
                "",
            )
            .ok()?
            .into_struct_value();
    }
    builder.build_return(Some(&joined)).ok()?;
    returned.erase_from_basic_block();
    Some(())
}

fn is_double(ty: BasicTypeEnum<'_>) -> bool {
    matches!(ty, BasicTypeEnum::FloatType(float) if float == float.get_context().f64_type())
}

/// How the lanes of one vector are computed.
enum Tree<'ctx> {
    /// One operation on each lane of the operands.
    Operation(InstructionValue<'ctx>, Vec<Tree<'ctx>>),
    /// Values that have nothing in common but their type.
    Values(Vec<BasicValueEnum<'ctx>>),
}

impl<'ctx> Tree<'ctx> {
    fn of(lanes: &[BasicValueEnum<'ctx>], depth: usize) -> Option<Self> {
        if !lanes.iter().all(|lane| lane.is_float_value()) {
            return None;
        }
        Some(match Self::operation(lanes, depth) {
            Some(operation) => operation,
            None => Tree::Values(lanes.to_vec()),
        })
    }

    fn operation(lanes: &[BasicValueEnum<'ctx>], depth: usize) -> Option<Self> {
        use InstructionOpcode::{Call, FAdd, FCmp, FMul, FNeg, FPExt, FPTrunc, FSub, Select};
        if depth == MAX_DEPTH {
            return None;
        }
        let computed = lanes
            .iter()
            .map(|lane| computed(*lane))
            .collect::<Option<Vec<_>>>()?;
        let first = computed[0];
        let opcode = first.get_opcode();
        if computed
            .iter()
            .any(|lane| lane.get_opcode() != opcode || lane.get_type() != first.get_type())
        {
            return None;
        }
        let operands = match opcode {
            FAdd | FSub | FMul => 0..2,
            FCmp if computed
                .iter()
                .all(|lane| lane.get_fcmp_predicate() == first.get_fcmp_predicate()) =>
            {
                0..2
            }
            FNeg | FPExt | FPTrunc => 0..1,
            Select => 0..3,
            // A lane's square root or absolute value.
            Call if lane_intrinsic(first).is_some()
                && computed
                    .iter()
                    .all(|lane| lane_intrinsic(*lane) == lane_intrinsic(first)) =>
            {
                0..1
            }
            _ => return None,
        };
        let operands = operands
            .map(|index| {
                let lanes = computed
                    .iter()
                    .map(|lane| operand(*lane, index))
                    .collect::<Option<Vec<_>>>()?;
                // The conditions of a choice are only ever comparisons.
                match opcode == Select && index == 0 {
                    true => Self::operation(&lanes, depth + 1),
                    false => Tree::of(&lanes, depth + 1),
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Tree::Operation(first, operands))
    }

    fn build(
        &self,
        module: &Module<'ctx>,
        builder: &Builder<'ctx>,
        narrow: bool,
    ) -> Option<VectorValue<'ctx>> {
        use InstructionOpcode::{Call, FAdd, FCmp, FMul, FNeg, FPExt, FPTrunc, FSub, Select};
        let (operation, operands) = match self {
            Tree::Values(lanes) => {
                // A `float32` argument is a double that holds a `float`.
                let arguments = lanes.iter().all(|lane| {
                    computed(*lane).is_none()
                        && matches!(lane, BasicValueEnum::FloatValue(lane) if !lane.is_const())
                });
                if !narrow || !arguments || !is_double(lanes[0].get_type()) {
                    return gather(builder, lanes);
                }
                let float = narrowed(builder, lanes)?;
                let wide = vector_type(module.get_context().f64_type(), lanes.len());
                return builder.build_float_ext(float, wide, "").ok();
            }
            Tree::Operation(operation, operands) => (*operation, operands),
        };
        if let (FPTrunc, [Tree::Values(lanes)]) = (operation.get_opcode(), operands.as_slice()) {
            return narrowed(builder, lanes);
        }
        let operands = operands
            .iter()
            .map(|tree| tree.build(module, builder, narrow))
            .collect::<Option<Vec<_>>>()?;
        let first = operands[0];
        let context = module.get_context();
        let lanes = first.get_type().get_size();
        match operation.get_opcode() {
            FAdd => builder.build_float_add(first, operands[1], ""),
            FSub => builder.build_float_sub(first, operands[1], ""),
            FMul => builder.build_float_mul(first, operands[1], ""),
            FNeg => builder.build_float_neg(first, ""),
            FPExt => builder.build_float_ext(first, context.f64_type().vec_type(lanes), ""),
            FPTrunc => builder.build_float_trunc(first, context.f32_type().vec_type(lanes), ""),
            FCmp => {
                let order = operation.get_fcmp_predicate()?;
                return builder
                    .build_float_compare(order, first, operands[1], "")
                    .ok();
            }
            Select => {
                return Some(
                    builder
                        .build_select(first, operands[1], operands[2], "")
                        .ok()?
                        .into_vector_value(),
                )
            }
            Call => {
                let intrinsic = Intrinsic::find(lane_intrinsic(operation)?)?;
                let function = intrinsic.get_declaration(module, &[first.get_type().into()])?;
                let call = builder.build_call(function, &[first.into()], "").ok()?;
                return Some(call.try_as_basic_value().basic()?.into_vector_value());
            }
            _ => return None,
        }
        .ok()
    }
}

/// The intrinsic of one operand that `call` calls, when each lane of a
/// vector may take it.
fn lane_intrinsic(call: InstructionValue<'_>) -> Option<&'static str> {
    let callee = super::frame_stacks::direct_callee(call)?;
    let name = callee.get_name().to_string_lossy();
    ["llvm.sqrt", "llvm.fabs"].into_iter().find(|intrinsic| {
        name.strip_prefix(intrinsic)
            .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// A vector of `lanes`, which is the vector they were taken from when they
/// are all its elements in their order.
fn gather<'ctx>(
    builder: &Builder<'ctx>,
    lanes: &[BasicValueEnum<'ctx>],
) -> Option<VectorValue<'ctx>> {
    let BasicTypeEnum::FloatType(element) = lanes[0].get_type() else {
        return None;
    };
    if let Some(vector) = taken_from(lanes) {
        return Some(vector);
    }
    let context = element.get_context();
    let mut vector = vector_type(element, lanes.len()).get_undef();
    for (lane, value) in lanes.iter().enumerate() {
        let number = context.i32_type().const_int(lane as u64, false);
        vector = builder
            .build_insert_element(vector, *value, number, "")
            .ok()?;
    }
    Some(vector)
}

/// A vector of `lanes`, doubles that each hold a `float`, as floats. Each
/// lane is made narrower alone, as `join_result` makes the lanes a method
/// returns wider, so the two meet when a method is inlined.
fn narrowed<'ctx>(
    builder: &Builder<'ctx>,
    lanes: &[BasicValueEnum<'ctx>],
) -> Option<VectorValue<'ctx>> {
    let lanes = lanes
        .iter()
        .map(|lane| {
            let lane = lane.into_float_value();
            let float = lane.get_type().get_context().f32_type();
            Some(builder.build_float_trunc(lane, float, "").ok()?.into())
        })
        .collect::<Option<Vec<_>>>()?;
    gather(builder, &lanes)
}

fn vector_type(element: FloatType<'_>, lanes: usize) -> VectorType<'_> {
    element.vec_type(u32::try_from(lanes).expect("a lane value has few lanes"))
}

fn taken_from<'ctx>(lanes: &[BasicValueEnum<'ctx>]) -> Option<VectorValue<'ctx>> {
    let mut from = None;
    for (lane, value) in lanes.iter().enumerate() {
        let extract = computed(*value)?;
        if extract.get_opcode() != InstructionOpcode::ExtractElement
            || lane_number(operand(extract, 1)?)? != lane
        {
            return None;
        }
        let BasicValueEnum::VectorValue(vector) = operand(extract, 0)? else {
            return None;
        };
        if *from.get_or_insert(vector) != vector {
            return None;
        }
    }
    from.filter(|vector| vector.get_type().get_size() as usize == lanes.len())
}

/// Turns the lanes that phis of one block hand to a vector into a phi of
/// vectors, in every function of `module`.
pub(super) fn join_phis(
    module: &Module<'_>,
    machine: &TargetMachine,
) -> Result<(), inkwell::support::LLVMString> {
    for function in module.get_functions() {
        if !holds_vectors(function) {
            continue;
        }
        function.run_passes(PREPARE, machine, PassBuilderOptions::create())?;
        let gathered = function
            .get_basic_block_iter()
            .flat_map(|block| block.get_instructions())
            .filter(|instruction| {
                instruction.get_opcode() == InstructionOpcode::InsertElement
                    && !instruction.get_first_use().is_some_and(|first| {
                        matches!(first.get_user(), inkwell::values::AnyValueEnum::VectorValue(user)
                            if user.as_instruction().is_some_and(
                                |user| user.get_opcode() == InstructionOpcode::InsertElement))
                    })
            })
            .collect::<Vec<_>>();
        if gathered.is_empty() {
            continue;
        }
        let mut joiner = Joiner {
            builder: module.get_context().create_builder(),
            joined: HashMap::new(),
        };
        for last in gathered {
            joiner.join(last);
        }
    }
    Ok(())
}

/// Whether a lane method was inlined into `function`, or it is one.
fn holds_vectors(function: FunctionValue<'_>) -> bool {
    function
        .get_basic_block_iter()
        .flat_map(|block| block.get_instructions())
        .any(|instruction| instruction.get_opcode() == InstructionOpcode::InsertElement)
}

/// The lanes that a chain of insertions ending with `last` puts in a
/// vector that held nothing.
fn gathered_lanes<'ctx>(last: InstructionValue<'ctx>) -> Option<Vec<BasicValueEnum<'ctx>>> {
    let BasicTypeEnum::VectorType(ty) = BasicTypeEnum::try_from(last.get_type()).ok()? else {
        return None;
    };
    let count = ty.get_size() as usize;
    if !is_lane_count(count) {
        return None;
    }
    let mut lanes = vec![None; count];
    let mut at = last;
    for _ in 0..count {
        if at.get_opcode() != InstructionOpcode::InsertElement {
            return None;
        }
        let number = lane_number(operand(at, 2)?)?;
        lanes.get_mut(number)?.get_or_insert(operand(at, 1)?);
        match computed(operand(at, 0)?) {
            Some(before) => at = before,
            None => break,
        }
    }
    lanes.into_iter().collect()
}

struct Joiner<'ctx> {
    builder: Builder<'ctx>,
    /// The vector for each list of phis already joined, and whether it
    /// holds `float` for phis of `double`.
    joined: HashMap<(Vec<usize>, bool), PhiValue<'ctx>>,
}

/// The phis that `lanes` are, all of one block.
fn phis_of<'ctx>(lanes: &[BasicValueEnum<'ctx>]) -> Option<Vec<PhiValue<'ctx>>> {
    let phis = lanes
        .iter()
        .map(|lane| {
            computed(*lane)
                .filter(|lane| lane.get_opcode() == InstructionOpcode::Phi)
                .and_then(|lane| PhiValue::try_from(lane).ok())
        })
        .collect::<Option<Vec<_>>>()?;
    let block = phis[0].as_instruction().get_parent()?;
    let distinct = phis
        .iter()
        .enumerate()
        .all(|(at, phi)| !phis[..at].contains(phi));
    (distinct
        && lanes[0].is_float_value()
        && phis
            .iter()
            .all(|phi| phi.as_instruction().get_parent() == Some(block)))
    .then_some(phis)
}

impl<'ctx> Joiner<'ctx> {
    /// Replaces the vector `last` completes when its lanes are phis of one
    /// block.
    fn join(&mut self, last: InstructionValue<'ctx>) -> Option<()> {
        let lanes = gathered_lanes(last)?;
        // A `float32` total is carried as doubles that each hold a `float`.
        let wide = lanes
            .iter()
            .map(|lane| {
                computed(*lane)
                    .filter(|lane| lane.get_opcode() == InstructionOpcode::FPTrunc)
                    .and_then(|lane| operand(lane, 0))
            })
            .collect::<Option<Vec<_>>>();
        let narrow = wide.is_some();
        let phis = phis_of(&wide.unwrap_or(lanes))?;
        let vector = self.vector_of(&phis, narrow)?;
        last.replace_all_uses_with(&vector.as_instruction());
        Some(())
    }

    /// The phi of vectors that holds what `phis` hold.
    fn vector_of(&mut self, phis: &[PhiValue<'ctx>], narrow: bool) -> Option<PhiValue<'ctx>> {
        let key = (
            phis.iter()
                .map(|phi| phi.as_value_ref() as usize)
                .collect::<Vec<_>>(),
            narrow,
        );
        if let Some(joined) = self.joined.get(&key) {
            return Some(*joined);
        }
        let block = phis[0].as_instruction().get_parent()?;
        let from_all = |block: BasicBlock<'ctx>| {
            phis.iter()
                .all(|phi| phi.get_incomings().any(|(_, from)| from == block))
        };
        if !phis[0].get_incomings().all(|(_, block)| from_all(block)) {
            return None;
        }
        let BasicTypeEnum::FloatType(wide) = phis[0].as_basic_value().get_type() else {
            return None;
        };
        let context = wide.get_context();
        let element = if narrow { context.f32_type() } else { wide };
        self.builder
            .position_before(&block.get_first_instruction()?);
        let joined = self
            .builder
            .build_phi(vector_type(element, phis.len()), "lanes")
            .ok()?;
        self.joined.insert(key, joined);
        let mut from = Vec::<(BasicBlock<'ctx>, VectorValue<'ctx>)>::new();
        for index in 0..phis[0].count_incoming() {
            let (_, block) = phis[0].get_incoming(index)?;
            let vector = match from.iter().find(|(before, _)| *before == block) {
                Some((_, vector)) => *vector,
                None => {
                    let lanes = phis
                        .iter()
                        .map(|phi| {
                            phi.get_incomings()
                                .find(|(_, from)| *from == block)
                                .map(|(value, _)| value)
                        })
                        .collect::<Option<Vec<_>>>()?;
                    self.arriving(&lanes, block, element, narrow)?
                }
            };
            from.push((block, vector));
        }
        for (block, vector) in &from {
            joined.add_incoming(&[(vector, *block)]);
        }
        self.take_lanes(phis, joined, narrow)?;
        Some(joined)
    }

    /// The vector of `lanes` at the end of `block`.
    fn arriving(
        &mut self,
        lanes: &[BasicValueEnum<'ctx>],
        block: BasicBlock<'ctx>,
        element: FloatType<'ctx>,
        narrow: bool,
    ) -> Option<VectorValue<'ctx>> {
        if let Some(phis) = phis_of(lanes) {
            let joined = self.vector_of(&phis, narrow)?;
            return Some(joined.as_basic_value().into_vector_value());
        }
        self.builder.position_before(&block.get_terminator()?);
        if !narrow {
            return gather(&self.builder, lanes);
        }
        let floats = lanes
            .iter()
            .map(|lane| {
                computed(*lane)
                    .filter(|lane| lane.get_opcode() == InstructionOpcode::FPExt)
                    .and_then(|lane| operand(lane, 0))
                    .filter(|lane| lane.get_type() == element.into())
            })
            .collect::<Option<Vec<_>>>();
        if let Some(lanes) = floats {
            return gather(&self.builder, &lanes);
        }
        narrowed(&self.builder, lanes)
    }

    /// Gives every other use of `phis` the lanes of `joined`, so that the
    /// phis go away.
    fn take_lanes(
        &mut self,
        phis: &[PhiValue<'ctx>],
        joined: PhiValue<'ctx>,
        narrow: bool,
    ) -> Option<()> {
        let block = joined.as_instruction().get_parent()?;
        let after = block
            .get_instructions()
            .find(|instruction| instruction.get_opcode() != InstructionOpcode::Phi)?;
        self.builder.position_before(&after);
        let vector = joined.as_basic_value().into_vector_value();
        let context = vector.get_type().get_context();
        for (lane, phi) in phis.iter().enumerate() {
            let number = context.i32_type().const_int(lane as u64, false);
            let mut value = self
                .builder
                .build_extract_element(vector, number, "")
                .ok()?;
            if narrow {
                value = self
                    .builder
                    .build_float_ext(value.into_float_value(), context.f64_type(), "")
                    .ok()?
                    .into();
            }
            phi.as_instruction()
                .replace_all_uses_with(&value.as_instruction_value()?);
        }
        Some(())
    }
}

#[cfg(test)]
#[path = "native_backend_llvm_lanes_tests.rs"]
mod lanes_tests;
