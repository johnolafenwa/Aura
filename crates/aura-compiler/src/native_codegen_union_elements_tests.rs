use super::handed_over;
use crate::lower_source_to_mir;
use crate::native_codegen::tests::{emit_unoptimized_object, object_function_referenced_symbols};

const SOURCE: &str = r#"
copy class Point:
    x: int64
    y: int64

def length(cells: list[int64 | str | Point]) -> int64:
    mut total = 0
    for cell in cells:
        match cell:
            case str as text:
                total += text.byte_len()
            case int64 as number:
                total += number
            case Point as point:
                total += point.x + point.y
    return total

def last(cells: list[int64 | str]) -> str:
    mut found = ""
    for cell in cells:
        match cell:
            case str as text:
                found = text.clone()
            case int64 as number:
                found = f"{number}"
    return found

def emptied(cells: mut list[int64 | str]) -> int64:
    mut total = 0
    mut index = 0
    while index < cells.len():
        cell: int64 | str = cells[index].clone()
        cells[index] = 0
        match cell:
            case str as text:
                total += text.byte_len()
            case int64 as number:
                total += number
        index += 1
    return total

def main() -> None:
    print(length([1, "two", Point(x=1, y=2)]))
    print(last([1, "two"]))
    mut cells: list[int64 | str] = [1, "two"]
    print(emptied(cells))
"#;

/// Whether the generated code of `function` lends the unions of a list.
fn lends(function: &str) -> bool {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let object = emit_unoptimized_object(&module).expect("the source should compile");
    // Mach-O symbol names carry a leading underscore.
    object_function_referenced_symbols(&object, &format!("aura_fn_{function}"))
        .iter()
        .any(|symbol| symbol.ends_with("aura_direct_union_lend_word"))
}

#[test]
fn a_match_reads_its_element_where_the_list_keeps_it() {
    for name in ["length", "last"] {
        assert!(lends(name), "{name}");
    }
}

#[test]
fn a_payload_given_to_an_owner_hands_its_union_over() {
    use crate::mir::Instruction;
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let mut length = module
        .functions
        .into_iter()
        .find(|function| function.name == "length")
        .expect("length should exist");
    assert!(handed_over(&length, |_| true).is_empty());
    let (at, loan, source) = length
        .blocks
        .iter()
        .enumerate()
        .find_map(|(at, block)| {
            block.instructions.iter().find_map(|step| match step {
                Instruction::BeginLoan { loan, source, .. } => {
                    Some((at, loan.clone(), source.clone()))
                }
                _ => None,
            })
        })
        .expect("the arm views its payload");
    let root = source.split('.').next().expect("a root").to_string();
    // Another reference to the view, or to the payload itself.
    for place in [loan, source] {
        let mut changed = length.clone();
        changed.blocks[at]
            .instructions
            .push(Instruction::Retain { place });
        assert!(handed_over(&changed, |_| false).contains(root.as_str()));
    }
    // One to the whole union is a reference of its own.
    length.blocks[at].instructions.push(Instruction::Retain {
        place: root.clone(),
    });
    assert!(!handed_over(&length, |_| true).contains(root.as_str()));
}
