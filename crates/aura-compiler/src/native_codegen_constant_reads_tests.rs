use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction, MirModule, Operand, Rvalue};

use super::{read_once, LOCAL};

const SOURCE: &str = r#"
def loaded() -> list[int64]:
    print("loading")
    return [7, 8]

TABLE: list[int64] = [1, 2, 3, 4]
OTHER: dict[str, int64] = {"a": 1}
PAIR: (int64, int64) = (3, 4)
LOADED = loaded()

def in_loop(n: int64) -> int64:
    mut total = 0
    for i in range(n):
        total += TABLE[i % 4] + TABLE[(i + 1) % 4] + OTHER["a"]
    return total

def tuple_in_loop(n: int64) -> int64:
    mut total = 0
    for i in range(n):
        total += PAIR[1] + i
    return total

def outside(n: int64) -> int64:
    return TABLE[n]

def passed_on(n: int64) -> int64:
    mut total = 0
    for i in range(n):
        total += size(TABLE)
    return total

def at_start(n: int64) -> int64:
    mut total = 0
    for i in range(n):
        total += LOADED[i % 2]
    return total

def size(values: list[int64]) -> int64:
    return values.len()

def main():
    print(in_loop(3) + tuple_in_loop(3) + outside(1) + passed_on(2) + at_start(2))
"#;

fn module() -> MirModule {
    let mut module = lower_source_to_mir(SOURCE).expect("the source lowers");
    read_once(&mut module);
    module
}

fn function<'m>(module: &'m MirModule, name: &str) -> &'m MirFunction {
    module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function is lowered")
}

/// The block and target of each read of a module constant.
fn reads(function: &MirFunction) -> Vec<(&str, &str)> {
    function
        .blocks
        .iter()
        .flat_map(|block| {
            block
                .instructions
                .iter()
                .filter_map(|instruction| match instruction {
                    Instruction::Assign {
                        target,
                        value: Rvalue::ModuleConstant { .. },
                    } => Some((block.label.as_str(), target.as_str())),
                    _ => None,
                })
        })
        .collect()
}

#[test]
fn a_loop_reads_each_compiled_constant_once_where_the_function_begins() {
    let module = module();
    let function = function(&module, "in_loop");
    let reads = reads(function);
    assert_eq!(reads.len(), 2, "{reads:?}");
    for (block, target) in reads {
        assert_eq!(block, function.entry);
        assert!(target.starts_with(LOCAL), "{target}");
        assert!(function
            .local_types
            .iter()
            .any(|local| local.name == target));
        // The box is never freed, so nothing releases it.
        assert!(!function.blocks.iter().any(|block| block
            .instructions
            .iter()
            .any(|instruction| matches!(instruction, Instruction::Release { place } if place == target))));
    }
}

#[test]
fn a_tuple_of_scalars_is_copied_from_the_one_read() {
    let module = module();
    let function = function(&module, "tuple_in_loop");
    let reads = reads(function);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].0, function.entry);
    assert!(function.blocks.iter().any(|block| {
        block.label != function.entry
            && block.instructions.iter().any(|instruction| {
                matches!(instruction, Instruction::Assign { value: Rvalue::Use(Operand::Place(place)), .. } if place == reads[0].1)
            })
    }));
}

#[test]
fn other_reads_stay_where_they_are() {
    let module = module();
    for name in ["outside", "passed_on", "at_start"] {
        let reads = reads(function(&module, name));
        assert_eq!(reads.len(), 1, "{name}");
        assert!(!reads[0].1.starts_with(LOCAL), "{name}");
    }
}
