use super::super::nested_reads::tests::emitted;
use super::is_view_local;
use crate::mir::Instruction;

const CLASSES: &str = "\
class Point:
    x: int64

class Data:
    flat: list[float64]
    names: list[list[str]]
    table: dict[str, list[float64]]
    points: list[Point]

";

/// How often `body` fills a view local, and reads a loan into another one.
fn reads(body: &str) -> (usize, usize) {
    let source = format!("{CLASSES}def work(d: mut Data, n: int64) -> float64:\n{body}\n");
    let mut found = (0, 0);
    for instruction in emitted(&source, "work") {
        if let Instruction::ReadLoan { target, .. } = instruction {
            if is_view_local(&target) {
                found.0 += 1;
            } else {
                found.1 += 1;
            }
        }
    }
    found
}

#[test]
fn a_view_read_in_a_loop_is_held_once() {
    let source = "    view c = d.flat\n    mut t = 0.0\n    for i in range(n):\n        t += c[i]\n    return t";
    assert_eq!(reads(source), (1, 0));
}

#[test]
fn a_view_of_an_element_or_an_entry_is_held_once() {
    let row = "    view c = d.names[1]\n    mut t = 0.0\n    for i in range(n):\n        if c[i] == \"a\":\n            t += 1.0\n    return t";
    assert_eq!(reads(row), (1, 0));
    let entry = "    view c = d.table[\"a\"]\n    mut t = 0.0\n    for i in range(n):\n        t += c[i]\n    return t";
    assert_eq!(reads(entry), (1, 0));
}

#[test]
fn an_element_viewed_through_a_view_starts_from_the_held_one() {
    let source = "    view c = d.points\n    mut t = 0.0\n    for i in range(n):\n        view p = c[i]\n        t += p.x as float64\n    return t";
    assert_eq!(reads(source), (1, 0));
}

#[test]
fn a_view_read_once_where_it_begins_is_not_held() {
    assert_eq!(reads("    view c = d.flat\n    return c[0]").0, 0);
}

#[test]
fn a_mutable_view_is_not_held() {
    let source =
        "    view mut c = d.flat\n    for i in range(n):\n        c[i] = 1.0\n    return 0.0";
    assert_eq!(reads(source).0, 0);
}

#[test]
fn a_view_on_the_way_to_a_returned_one_is_not_held() {
    // The caller gets the path to the returned place, step by step.
    let source = "class Box:\n    values: list[int64]\n\nclass Shelf:\n    boxes: list[Box]\n\ndef deep(shelves: list[Shelf]) -> view int64 from shelves:\n    return view shelves[1].boxes[0].values[1]\n\ndef main():\n    print(1)\n";
    let held = emitted(source, "deep")
        .iter()
        .filter(|instruction| matches!(instruction, Instruction::ReadLoan { target, .. } if is_view_local(target)))
        .count();
    assert_eq!(held, 0);
}
