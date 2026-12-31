use super::{check_lanes_in, is_missed, lane_test, tested_lane};
use crate::ast::BinaryOp;
use crate::lower_source_to_mir;
use crate::mir::{ArithmeticTrap, BasicBlock, Instruction, MirFunction, Rvalue, Terminator};

const SOURCE: &str = r#"
from simd import F32x8, F64x2

class Row:
    weights: list[float32]

    def lanes(self, at: int64) -> F32x8:
        return F32x8.load(self.weights, at)

def dot(xs: list[float64], ys: list[float64], at: int64) -> float64:
    return (F64x2.load(xs, at) * F64x2.load(ys, at)).sum()

def fill(xs: mut list[float32], at: int64):
    F32x8.splat(1.0).store(xs, at)

def neighbors(xs: list[float64], i: int64) -> float64:
    return xs[i] + xs[i + 1]

def main():
    mut xs: list[float32] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]
    fill(xs, 0)
    print(Row(weights=xs.copy()).lanes(0).sum())
    print(dot([1.0, 2.0], [3.0, 4.0], 0))
    print(neighbors([1.0, 2.0], 0))
"#;

/// `name` of `SOURCE`, before and after the pass.
fn checked(name: &str) -> (MirFunction, MirFunction) {
    let written = lower_source_to_mir(SOURCE)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    let mut tested = written.clone();
    check_lanes_in(&mut tested);
    (written, tested)
}

fn values(block: &BasicBlock) -> impl Iterator<Item = &Rvalue> {
    block
        .instructions
        .iter()
        .filter_map(|instruction| super::assigned(instruction).map(|(_, value)| value))
}

/// The number of lanes and whether it writes, for each test of `function`,
/// with the accesses each side of its branch makes.
fn tests(function: &MirFunction) -> Vec<(i64, bool, usize, usize)> {
    let named = |label: &str| {
        function
            .blocks
            .iter()
            .find(|block| block.label == label)
            .expect("the block should exist")
    };
    let mut found = Vec::new();
    for block in &function.blocks {
        for value in values(block) {
            let Rvalue::Call { args, .. } = value else {
                continue;
            };
            let Some(test) = lane_test(args) else {
                continue;
            };
            let Terminator::Branch {
                then_label,
                else_label,
                ..
            } = &block.terminator
            else {
                panic!("a test ends its block: {block:?}");
            };
            assert_eq!(test.label, else_label);
            let [lanes, each] = [named(then_label), named(else_label)];
            assert!(
                matches!((&lanes.terminator, &each.terminator),
                    (Terminator::Goto(one), Terminator::Goto(other)) if one == other),
                "both sides go on to the same block: {block:?}"
            );
            let tested = values(lanes).filter_map(tested_lane).collect::<Vec<_>>();
            for (number, access) in tested.iter().enumerate() {
                assert_eq!((access.lane, access.first), (number as i64, test.first));
                assert_eq!(access.stored.is_some(), test.writes);
            }
            let missed = values(each)
                .filter(|value| matches!(value, Rvalue::Call { args, .. } if is_missed(args)))
                .count();
            found.push((test.lanes, test.writes, tested.len(), missed));
        }
    }
    found
}

#[test]
fn each_load_and_store_tests_its_lanes_once() {
    let (_, dot) = checked("dot");
    assert_eq!(tests(&dot), vec![(2, false, 2, 2), (2, false, 2, 2)]);
    let (_, fill) = checked("fill");
    assert_eq!(tests(&fill), vec![(8, true, 8, 8)]);
}

#[test]
fn a_list_in_a_field_is_lent_once_to_the_test() {
    let (written, tested) = checked("Row.lanes");
    assert_eq!(tests(&tested), vec![(8, false, 8, 8)]);
    let lends = |function: &MirFunction| {
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter(|instruction| matches!(instruction, Instruction::Lend { .. }))
            .count()
    };
    // One for the test, and one for each access that runs when it fails.
    assert_eq!((lends(&written), lends(&tested)), (8, 9));
}

#[test]
fn only_the_sums_of_the_tested_lanes_drop_their_overflow_check() {
    let (_, dot) = checked("dot");
    for block in &dot.blocks {
        for value in values(block) {
            if let Rvalue::Binary {
                op: BinaryOp::Add,
                trap,
                ..
            } = value
            {
                assert_eq!(
                    *trap == ArithmeticTrap::None,
                    block.label.ends_with("%lanes"),
                    "{block:?}"
                );
            }
        }
    }
}

#[test]
fn reads_that_only_happen_to_be_neighbors_stay_as_written() {
    let (written, tested) = checked("neighbors");
    assert_eq!(tests(&tested), Vec::new());
    assert_eq!(written.blocks.len(), tested.blocks.len());
}
