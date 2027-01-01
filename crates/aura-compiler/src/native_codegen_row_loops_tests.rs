use std::collections::HashSet;

use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction, Rvalue, Terminator};

use super::{hold_rows_in, is_row_local, nested_lists, row_find, Program};

const SOURCE: &str = r#"
class Matrix:
    rows: list[list[float64]]
    sums: list[float64]
    size: int64
    total: float64
    name: str

    def eliminate(mut self, i: int64, k: int64, m: float64):
        for j in range(k, self.size):
            left = self.rows[i][j] - m * self.rows[k][j]
            self.rows[i][j] = left

    def dot(self, other: Matrix, i: int64) -> float64:
        mut sum = 0.0
        for k in range(self.size):
            sum += self.rows[i][k] * other.rows[0][k]
        return sum

    def add(mut self, i: int64):
        for j in range(self.size):
            self.sums[j] += self.rows[i][j]

    def replaces(mut self, i: int64):
        for j in range(self.size):
            self.rows[i][j] = 1.0
            self.rows = [[0.0]]

    def renews(mut self, i: int64):
        for j in range(self.size):
            self.rows[i][j] = 1.0
            self = Matrix(rows=[[0.0]], sums=[], size=1, total=0.0, name="")

    def grows(mut self, i: int64):
        for j in range(self.size):
            self.rows[i][j] = 1.0
            self.rows.append([0.0])

    def calls(mut self, i: int64):
        for j in range(self.size):
            self.rows[i][j] = 1.0
            self.replaces(i)

    def totals(mut self, i: int64):
        for j in range(self.size):
            self.rows[i][j] *= 2.0
            self.total += self.rows[i][j]

    def walks(mut self):
        for j in range(3):
            self.total += self.rows[self.size][j]
            self.size += 1

    def names(mut self, i: int64):
        for j in range(self.size):
            self.name = "a"
            self.total += self.rows[i][j]

class Pair:
    left: Matrix
    right: Matrix

    def mix(mut self, i: int64, n: int64):
        for k in range(n):
            self.left.rows[i][k] += self.right.rows[i][k]

def viewed(ms: mut list[Matrix], i: int64, n: int64):
    view mut m = ms[0]
    for j in range(n):
        m.rows[i][j] = 1.0

def eliminate(a: mut list[list[float64]], i: int64, k: int64, m: float64, n: int64):
    for j in range(k, n):
        left = a[i][j] - m * a[k][j]
        a[i][j] = left

def neighbours(g: list[list[int64]], i: int64, n: int64) -> int64:
    mut total = 0
    for j in range(n):
        total += g[i - 1][j] + g[i + 1][j] + g[0][j]
    return total

def product(a: list[list[int64]], b: list[list[int64]], i: int64, j: int64, n: int64) -> int64:
    mut total = 0
    for k in range(n):
        total += a[i][k] * b[k][j]
    return total

def moves(a: mut list[list[int64]], n: int64):
    mut i = 0
    for j in range(n):
        a[i][j] = 1
        i += 1

def mixes(a: mut list[list[int64]], i: int64, n: int64) -> int64:
    mut total = 0
    for j in range(n):
        a[i][j] = 1
        total += a[j][0]
    return total

def grows(a: mut list[list[int64]], i: int64, n: int64):
    for j in range(n):
        a[i].append(j)
        a[i][j] = 1

def views(a: mut list[list[int64]], b: list[list[int64]], i: int64, n: int64):
    view mut row = a[i]
    view other = b[i]
    for j in range(n):
        v = other[j] + row[j]
        row[j] = v

def view_grows(a: mut list[list[int64]], i: int64, n: int64):
    view mut row = a[i]
    for j in range(n):
        row[j] = j
        row.append(j)

def words(a: list[list[str]], i: int64, n: int64) -> int64:
    mut total = 0
    for j in range(n):
        total += len(a[i][j])
    return total

def flat(a: list[int64], n: int64) -> int64:
    mut total = 0
    for j in range(n):
        total += a[j]
    return total

def main():
    mut f = [[1.0]]
    mut a = [[1]]
    eliminate(f, 0, 0, 1.0, 1)
    print(neighbours(a, 0, 0))
    print(product(a, a, 0, 0, 1))
    moves(a, 1)
    print(mixes(a, 0, 1))
    grows(a, 0, 1)
    views(a, [[1]], 0, 1)
    view_grows(a, 0, 1)
    print(words([["a"]], 0, 1))
    print(flat([1], 1))
"#;

fn held(name: &str) -> (MirFunction, MirFunction) {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let before = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
        .clone();
    let mut after = before.clone();
    hold_rows_in(&mut after, &nested_lists(&before, &Program::of(&module)));
    (before, after)
}

/// Each row the function finds: its list, its index, and whether the loop
/// writes it.
fn finds(function: &MirFunction) -> Vec<(String, String, bool)> {
    let mut found = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign { target, value } if is_row_local(target) => row_find(value),
            _ => None,
        })
        .map(|(list, index, written)| {
            let index = match index {
                crate::mir::Operand::Int(value) => value.to_string(),
                crate::mir::Operand::Place(place) => place.clone(),
                other => panic!("a row is found at a place or a number: {other:?}"),
            };
            (list.to_string(), index, written)
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}

/// The function has no copy of a loop.
fn is_left_alone(name: &str) {
    let (before, after) = held(name);
    assert_eq!(format!("{before:?}"), format!("{after:?}"), "{name}");
}

#[test]
fn a_loop_that_keeps_to_two_rows_has_a_copy_on_row_locals() {
    let (before, after) = held("eliminate");
    let row = |index: &str, written| ("a".to_string(), index.to_string(), written);
    assert_eq!(finds(&after), [row("i", true), row("k", false)]);
    let copies = after
        .blocks
        .iter()
        .filter(|block| block.label.ends_with("#rows"))
        .collect::<Vec<_>>();
    assert!(!copies.is_empty());
    for block in &copies {
        for instruction in &block.instructions {
            // The copy names no list of lists and frees no row.
            assert!(
                !super::mentioned_roots(instruction).contains("a"),
                "{instruction:?}"
            );
            assert!(
                !matches!(
                    instruction,
                    Instruction::Release { .. }
                        | Instruction::BeginElementLoan { .. }
                        | Instruction::Lend { .. }
                ),
                "{instruction:?}"
            );
        }
    }
    // The loop as written stays, for rows that are not ready.
    for block in &before.blocks {
        let kept = after
            .blocks
            .iter()
            .find(|other| other.label == block.label)
            .expect("each block stays");
        assert_eq!(
            format!("{:?}", kept.instructions),
            format!("{:?}", block.instructions)
        );
    }
    // Each block that finds a row goes on only when the row is ready.
    let header = "eliminate_for_iter_0";
    for block in after.blocks.iter().filter(|b| b.label.contains("#row")) {
        if block.label.ends_with("#rows") {
            continue;
        }
        let Terminator::Branch { else_label, .. } = &block.terminator else {
            panic!("{block:?}");
        };
        assert_eq!(else_label, header);
    }
}

#[test]
fn a_row_beside_another_is_found_at_a_sum_of_its_own() {
    let (_, after) = held("neighbours");
    let found = finds(&after);
    assert_eq!(found.len(), 3);
    assert!(found.contains(&("g".to_string(), "0".to_string(), false)));
    let sums = after
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| {
            matches!(instruction, Instruction::Assign { target, value: Rvalue::Binary { .. } }
                if is_row_local(target))
        })
        .count();
    assert_eq!(sums, 2);
}

#[test]
fn a_row_at_the_counter_is_still_read_each_pass() {
    let (_, after) = held("product");
    assert_eq!(finds(&after), [("a".to_string(), "i".to_string(), false)]);
}

#[test]
fn a_view_begun_before_the_loop_is_a_row_at_the_index_it_began_at() {
    let (_, after) = held("views");
    let found = finds(&after);
    let lists = found
        .iter()
        .map(|(list, _, written)| (list.as_str(), *written))
        .collect::<Vec<_>>();
    assert_eq!(lists, [("a", true), ("b", false)]);
    for (_, index, _) in &found {
        let assigned = after
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter(|instruction| {
                matches!(instruction, Instruction::Assign { target, .. } if target == index)
            })
            .count();
        assert_eq!(assigned, 1, "{index}");
    }
    let views = HashSet::from(["row", "other"]);
    for block in after.blocks.iter().filter(|b| b.label.ends_with("#rows")) {
        for instruction in &block.instructions {
            assert!(super::mentioned_roots(instruction).is_disjoint(&views));
        }
    }
}

#[test]
fn a_loop_that_may_move_or_change_a_row_is_left_alone() {
    // The index changes, a row is written while others of the list are read
    // at the counter, or a row grows.
    is_left_alone("moves");
    is_left_alone("mixes");
    is_left_alone("grows");
    is_left_alone("view_grows");
    // Rows of strings and flat lists have copies of their own.
    is_left_alone("words");
    is_left_alone("flat");
}

#[test]
fn a_row_in_a_field_is_found_through_the_object() {
    let row = |list: &str, index: &str, written| (list.to_string(), index.to_string(), written);
    let (_, after) = held("Matrix.eliminate");
    assert_eq!(
        finds(&after),
        [row("self.rows", "i", true), row("self.rows", "k", false)]
    );
    for block in after.blocks.iter().filter(|b| b.label.ends_with("#rows")) {
        for instruction in &block.instructions {
            assert!(
                !super::named_places(instruction).contains(&"self.rows"),
                "{instruction:?}"
            );
        }
    }
    let (_, after) = held("Matrix.dot");
    assert_eq!(
        finds(&after),
        [row("other.rows", "0", false), row("self.rows", "i", false)]
    );
    // Another list of the object may change beside it.
    let (_, after) = held("Matrix.add");
    assert_eq!(finds(&after), [row("self.rows", "i", false)]);
    // So may a number of it.
    let (_, after) = held("Matrix.totals");
    assert_eq!(finds(&after), [row("self.rows", "i", true)]);
    let (_, after) = held("Pair.mix");
    assert_eq!(
        finds(&after),
        [
            row("self.left.rows", "i", true),
            row("self.right.rows", "i", false)
        ]
    );
}

#[test]
fn a_loop_that_may_change_the_object_of_a_row_is_left_alone() {
    is_left_alone("Matrix.replaces");
    is_left_alone("Matrix.renews");
    is_left_alone("Matrix.grows");
    is_left_alone("Matrix.calls");
    is_left_alone("Matrix.names");
    // The index is a field that the loop changes.
    is_left_alone("Matrix.walks");
    // What a view shows is not the function's own.
    is_left_alone("viewed");
}
