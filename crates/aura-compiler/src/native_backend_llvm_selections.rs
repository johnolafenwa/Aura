//! Keep an index choice branchless on x86. LLVM can turn the select
//! in a search back into a branch to shorten its dependency chain.
//! When the choice depends on the order of two data values the branch
//! can cost much more. This is only a cost hint after optimization.
//! Both operands are already computed. No load or check moves.

use inkwell::module::Module;
use inkwell::values::{
    BasicValue, BasicValueEnum, InstructionOpcode as Op, InstructionValue, IntValue,
};
use inkwell::IntPredicate;

fn integer(instruction: InstructionValue<'_>, index: u32) -> Option<IntValue<'_>> {
    match instruction.get_operand(index)?.value()? {
        BasicValueEnum::IntValue(value) if !value.is_const() => Some(value),
        _ => None,
    }
}

fn index_choice(select: InstructionValue<'_>) -> Option<()> {
    let left = integer(select, 1)?;
    let right = integer(select, 2)?;
    if left.get_type().get_bit_width() != 64
        || ![left, right].iter().any(|v| {
            v.as_instruction_value()
                .is_some_and(|i| i.get_opcode() == Op::Phi)
        })
    {
        return None;
    }
    let mut condition = integer(select, 0)?.as_instruction_value()?;
    if condition.get_opcode() == Op::Freeze {
        condition = integer(condition, 0)?.as_instruction_value()?;
    }
    match condition.get_opcode() {
        Op::ICmp => {
            if matches!(
                condition.get_icmp_predicate()?,
                IntPredicate::EQ | IntPredicate::NE
            ) {
                return None;
            }
            integer(condition, 0)?;
            integer(condition, 1)?;
        }
        // A short-circuit lexicographic comparison can become a select
        // between an earlier test and its tie breaker.
        Op::Select if integer(condition, 0)?.as_instruction_value()?.get_opcode() == Op::ICmp => {}
        _ => return None,
    }
    Some(())
}

pub(super) fn mark(module: &Module<'_>) {
    let context = module.get_context();
    let hint = context.metadata_node(&[]);
    let unpredictable = context.get_kind_id("unpredictable");
    let profile = context.get_kind_id("prof");
    for function in module.get_functions() {
        for block in function.get_basic_block_iter() {
            for instruction in block.get_instructions() {
                if instruction.get_opcode() == Op::Select
                    && instruction.get_metadata(profile).is_none()
                    && index_choice(instruction).is_some()
                {
                    instruction
                        .set_metadata(hint, unpredictable)
                        .expect("metadata node");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use inkwell::context::Context;
    use inkwell::memory_buffer::MemoryBuffer;

    #[test]
    fn marks_index_choices_after_numeric_and_lexicographic_comparisons() {
        let context = Context::create();
        let ir = br#"
            define i64 @choose(i64 %a, i64 %b, i64 %c, i64 %d, i64 %other) {
            entry:
                br label %body
            body:
                %index = phi i64 [0, %entry], [%choice, %body]
                %lt = icmp slt i64 %a, %b
                %tie = icmp eq i64 %a, %b
                %low = icmp slt i64 %c, %d
                %le = select i1 %tie, i1 %low, i1 %lt
                %stable = freeze i1 %le
                %numeric = select i1 %lt, i64 %index, i64 %other
                %choice = select i1 %stable, i64 %other, i64 %index
                %flag = select i1 %tie, i64 %index, i64 %other
                %constant = select i1 %lt, i64 0, i64 %index
                %ordinary = select i1 %lt, i64 %c, i64 %d
                %weighted = select i1 %lt, i64 %index, i64 %other, !prof !0
                br i1 %lt, label %body, label %end
            end:
                ret i64 %choice
            }
            !0 = !{!"branch_weights", i32 1, i32 1000}
        "#;
        let module = context
            .create_module_from_ir(MemoryBuffer::create_from_memory_range_copy(ir, "choices"))
            .unwrap();
        super::mark(&module);
        module.verify().unwrap();
        let ir = module.print_to_string().to_string();
        let marked: Vec<_> = ir
            .lines()
            .filter(|line| line.contains("!unpredictable"))
            .map(|line| line.split_whitespace().next().unwrap())
            .collect();
        assert_eq!(marked, ["%numeric", "%choice"], "{ir}");
    }
}
