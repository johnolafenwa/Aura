use super::read_plain_loans;
use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction};

const SOURCE: &str = r#"
copy class Point:
    x: int64
    y: float64

copy class Wide:
    a: int64
    b: int64
    c: int64
    d: int64
    e: int64
    f: int64
    g: int64
    h: int64
    i: int64

enum Light:
    Red
    Timed(int64)

class Named:
    name: str

def number(values: list[int64], at: int64) -> int64:
    view found = values[at]
    return found + found

def point(values: list[Point], at: int64) -> float64:
    view found = values[at]
    return found.y

def light(values: list[Light], at: int64) -> int64:
    view found = values[at]
    match found:
        case Light.Red:
            return 0
        case Light.Timed(seconds):
            return seconds

def text(values: list[str], at: int64) -> int64:
    view found = values[at]
    return found.byte_len()

def object(values: list[Named], at: int64) -> int64:
    view found = values[at]
    return found.name.byte_len()

def wide(values: list[Wide], at: int64) -> int64:
    view found = values[at]
    return found.i

def changed(values: mut list[int64], at: int64) -> None:
    view mut found = values[at]
    found += 1

def main() -> None:
    mut values = [1, 2]
    changed(values, 0)
    print(number(values, 0))
    print(point([Point(x=1, y=2.0)], 0))
    print(light([Light.Timed(3)], 0))
    print(text(["a"], 0))
    print(object([Named(name="b")], 0))
    print(wide([Wide(a=1, b=2, c=3, d=4, e=5, f=6, g=7, h=8, i=9)], 0))
"#;

fn loans(function: &MirFunction) -> usize {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|step| matches!(step, Instruction::BeginElementLoan { .. }))
        .count()
}

/// The element loans of function `name` as lowered. The loans of numbers
/// become loans that only read the element, which end where they begin.
fn long_loans(name: &str) -> (usize, usize) {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let mut rewritten = module.clone();
    read_plain_loans(&mut rewritten);
    let of = |module: &crate::mir::MirModule| {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist")
            .clone();
        let long = function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter(|step| {
                matches!(step, Instruction::BeginElementLoan { loan, .. }
                    if !loan.starts_with(super::LOAN_PREFIX))
            })
            .count();
        assert!(loans(&function) >= long);
        long
    };
    (of(&module), of(&rewritten))
}

#[test]
fn a_loan_of_numbers_reads_them_where_it_begins() {
    for name in ["number", "point", "light"] {
        let (before, after) = long_loans(name);
        assert!(before > 0, "{name}");
        assert_eq!(after, 0, "{name}");
    }
}

#[test]
fn other_loans_stay() {
    // A box is not copied, a large record costs more to copy than to lend,
    // and a change has to reach the list.
    for name in ["text", "object", "wide", "changed"] {
        let (before, after) = long_loans(name);
        assert!(before > 0, "{name}");
        assert_eq!(after, before, "{name}");
    }
}
