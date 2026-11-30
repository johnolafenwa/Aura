use crate::lower_source_to_mir;

use super::safepoints_never_yield;
use crate::ast::BinaryOp;
use crate::mir::{Instruction, Operand, Rvalue};

const SOURCE: &str = r#"
def mix(value: int64) -> int64:
    mut x = value
    for _ in range(16):
        x = (x * 31 + 7) % 1000003
    return x

def two(value: int64) -> int64:
    mut x = value
    for _ in range(3000):
        x = (x + 1) % 97
    for _ in range(3000):
        x = (x + 3) % 97
    return x

def nested(value: int64) -> int64:
    mut x = value
    for i in range(4):
        for j in range(4):
            x += i * j
    return x

def by_parameter(value: int64, n: int64) -> int64:
    mut x = value
    for _ in range(n):
        x += 1
    return x

def from_parameter(value: int64, k: int64) -> int64:
    mut x = value
    for i in range(k, 10):
        x += i
    return x

def empty(value: int64) -> int64:
    mut x = value
    for i in range(10, 3):
        x += i
    return x

def over_list(values: list[int64]) -> int64:
    mut x = 0
    for value in values:
        x += value
    return x

def main():
    print(mix(1))
    print(two(1))
    print(nested(1))
    print(by_parameter(1, 5))
    print(from_parameter(1, 5))
    print(empty(1))
    print(over_list([1, 2]))
"#;

fn function(name: &str) -> crate::mir::MirFunction {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let function = module
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    assert!(
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::Safepoint)),
        "{name} has a loop safepoint"
    );
    function
}

fn never_yields(name: &str, limit: u64) -> bool {
    safepoints_never_yield(&function(name), limit)
}

#[test]
fn a_loop_counted_to_a_small_constant_never_yields() {
    assert!(never_yields("mix", 4096));
    // Its 16 passes, plus the header's last test and a way in past it.
    assert!(never_yields("mix", 19));
    assert!(!never_yields("mix", 16));
    // Each loop runs once per call, but together they pass 6000 times.
    assert!(!never_yields("two", 4096));
    assert!(never_yields("two", 7000));
}

#[test]
fn a_loop_without_a_constant_count_may_yield() {
    // The inner loop runs once for each pass of the outer one.
    assert!(!never_yields("nested", 4096));
    // A bound or a start the caller passes, and a loop over a list.
    assert!(!never_yields("by_parameter", 4096));
    assert!(!never_yields("from_parameter", 4096));
    assert!(!never_yields("over_list", 4096));
}

#[test]
fn a_loop_whose_counter_does_not_step_may_yield() {
    // The same loop, with the counter's step made zero or turned into a
    // step back, would run for ever.
    for (op, step) in [(BinaryOp::Add, 0), (BinaryOp::Sub, 1)] {
        let mut mix = function("mix");
        let mut found = false;
        for instruction in mix
            .blocks
            .iter_mut()
            .flat_map(|block| &mut block.instructions)
        {
            if let Instruction::Assign {
                value: Rvalue::Binary {
                    op: stepped, right, ..
                },
                target,
            } = instruction
            {
                if target.starts_with("%t")
                    && *stepped == BinaryOp::Add
                    && matches!(right, Operand::Int(1))
                {
                    *stepped = op;
                    *right = Operand::Int(step);
                    found = true;
                }
            }
        }
        assert!(found, "the loop steps its counter");
        assert!(!safepoints_never_yield(&mix, 4096), "{op:?} {step}");
    }
}

/// `function` with `edit` applied to the assignment of `target`.
fn edited(name: &str, target: &str, edit: impl Fn(&mut Rvalue)) -> crate::mir::MirFunction {
    let mut function = function(name);
    let mut found = false;
    for instruction in function
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.instructions)
    {
        if let Instruction::Assign {
            target: place,
            value,
        } = instruction
        {
            if place == target {
                edit(value);
                found = true;
            }
        }
    }
    assert!(found, "{name} assigns {target}");
    function
}

#[test]
fn the_bound_counts_each_way_a_safepoint_is_reached() {
    // A loop that never runs its body passes its safepoint at most twice.
    assert!(never_yields("empty", 3));
    assert!(!never_yields("empty", 2));
    // A safepoint outside the loop counts once.
    let mut mix = function("mix");
    mix.blocks[0].instructions.push(Instruction::Safepoint);
    assert!(safepoints_never_yield(&mix, 20));
    assert!(!safepoints_never_yield(&mix, 19));
    // The bound written in the compare, and the step written first.
    let literal = edited("mix", "%t5", |value| {
        if let Rvalue::Binary { right, .. } = value {
            *right = Operand::Int(16);
        }
    });
    assert!(safepoints_never_yield(&literal, 19));
    let swapped = edited("mix", "%t2", |value| {
        if let Rvalue::Binary { left, right, .. } = value {
            if matches!(right, Operand::Int(1)) {
                std::mem::swap(left, right);
            }
        }
    });
    assert!(safepoints_never_yield(&swapped, 19));
}

#[test]
fn a_counter_the_loop_sets_otherwise_may_yield() {
    // The counter set from another local, or replaced by a copy.
    let from_other = edited("mix", "%t2", |value| {
        if let Rvalue::Binary { left, right, .. } = value {
            if matches!(right, Operand::Int(1)) {
                *left = Operand::Place("x".to_string());
            }
        }
    });
    assert!(!safepoints_never_yield(&from_other, 4096));
    let copied = edited("mix", "%t2", |value| {
        if matches!(
            value,
            Rvalue::Binary {
                right: Operand::Int(1),
                ..
            }
        ) {
            *value = Rvalue::Use(Operand::Place("x".to_string()));
        }
    });
    assert!(!safepoints_never_yield(&copied, 4096));
    // A bound set from the parameter.
    let passed = edited("mix", "%t1", |value| {
        *value = Rvalue::Use(Operand::Place("value".to_string()));
    });
    assert!(!safepoints_never_yield(&passed, 4096));
    // The condition replaced after the compare.
    let mut mix = function("mix");
    let header = mix
        .blocks
        .iter_mut()
        .find(|block| block.label == "mix_for_iter_0")
        .expect("the loop has a header");
    header.instructions.push(Instruction::Assign {
        target: "%t5".to_string(),
        value: Rvalue::Use(Operand::Bool(true)),
    });
    assert!(!safepoints_never_yield(&mix, 4096));
}
