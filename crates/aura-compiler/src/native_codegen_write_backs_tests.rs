use super::write_back;
use crate::lower_source_to_mir;
use crate::mir::MirFunction;

const SOURCE: &str = r#"
enum Column:
    Whole(list[int64])
    Pair(list[int64], int64)
    Count(int64)
    Empty

class Holder:
    column: Column

    def put(mut self, number: int64):
        match mut self.column:
            case Column.Whole(values):
                values.append(number)
            case _:
                pass

def add(column: mut Column, number: int64) -> None:
    match mut column:
        case Column.Whole(values):
            values.append(number)
        case Column.Pair(values, total):
            values.append(number)
            total += number
        case Column.Count(total):
            total += number
        case Column.Empty:
            pass

def make(number: int64) -> Column:
    values = [number]
    return Column.Pair(values, number)

def set(column: mut Column, number: int64) -> None:
    values = [number]
    column = Column.Whole(values)

def main() -> None:
    mut column = make(1)
    add(column, 2)
    set(column, 3)
    mut holder = Holder(column=make(4))
    holder.put(5)
    match column:
        case Column.Whole(values):
            print(values)
        case _:
            print("other")
"#;

fn function(name: &str) -> MirFunction {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    module
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("{name} should exist"))
}

/// The variant and the scrutinee of each write back in function `name`.
fn write_backs(name: &str) -> Vec<(String, String)> {
    let mut found = function(name)
        .blocks
        .iter()
        .filter_map(write_back)
        .map(|found| (found.variant.to_string(), found.scrutinee.to_string()))
        .collect::<Vec<_>>();
    found.sort();
    found
}

#[test]
fn an_arm_with_a_boxed_payload_ends_in_a_write_back() {
    let to = |variant: &str, place: &str| (variant.to_string(), place.to_string());
    assert_eq!(
        write_backs("add"),
        [to("Pair", "column"), to("Whole", "column")]
    );
    assert_eq!(write_backs("Holder.put"), [to("Whole", "self.column")]);
}

#[test]
fn a_new_variant_is_no_write_back() {
    for name in ["make", "set", "main"] {
        assert!(write_backs(name).is_empty(), "{name}");
    }
}

#[test]
fn a_block_that_does_more_is_no_write_back() {
    let add = function("add");
    let block = add
        .blocks
        .iter()
        .find(|block| write_back(block).is_some())
        .expect("a write back");
    // Without its last release a reference would be left over, and an
    // instruction after it might see the old variant.
    let mut short = block.clone();
    short.instructions.pop();
    assert!(write_back(&short).is_none());
    let mut long = block.clone();
    long.instructions.push(block.instructions[0].clone());
    assert!(write_back(&long).is_none());
    // A payload whose reference stays is not let go of.
    let mut kept = block.clone();
    let release = kept
        .instructions
        .iter()
        .position(|step| matches!(step, crate::mir::Instruction::Release { .. }))
        .expect("the payload is released");
    kept.instructions.remove(release);
    assert!(write_back(&kept).is_none());
}
