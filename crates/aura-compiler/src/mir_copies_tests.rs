use super::{body_only_borrows, borrowed_element_method, lendable_loop_element};
use crate::ast::Item;
use crate::sema::Type;

fn named(name: &str, args: Vec<Type>) -> Type {
    Type::Named(name.to_string(), args)
}

fn text() -> Type {
    named("str", Vec::new())
}

/// Whether the body of each function in `source` only borrows `x`, in order.
fn borrows(source: &str, element: &Type) -> Vec<(String, bool)> {
    let module = crate::parser::parse(source).expect("the cases should parse");
    module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(function) => Some((
                function.name.clone(),
                body_only_borrows(&function.body, "x", element),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn lendable_elements_are_text_and_collections() {
    assert!(lendable_loop_element(&text()));
    assert!(lendable_loop_element(&named("list", vec![text()])));
    assert!(lendable_loop_element(&named("set", vec![text()])));
    assert!(lendable_loop_element(&named("dict", vec![text(), text()])));
    assert!(!lendable_loop_element(&named("int64", Vec::new())));
    assert!(!lendable_loop_element(&named("list", Vec::new())));
    assert!(!lendable_loop_element(&Type::Tuple(vec![text()])));
    let dict = named("dict", vec![text(), text()]);
    assert!(borrowed_element_method(&dict, "get", 1));
    assert!(borrowed_element_method(&dict, "len", 0));
    assert!(!borrowed_element_method(&text(), "get", 1));
    assert!(!borrowed_element_method(&text(), "upper", 0));
}

#[test]
fn only_comparisons_len_and_get_borrow_the_binding() {
    let source = r#"
def compare_and_measure():
    if x == "a" or (x) != y:
        pass
    assert x.len() > 0, f"{n}"
    while n < x.len():
        break
    return x.get("k")

def statements_without_the_binding():
    total = [1, 2][0] + {"a": 1}["a"]
    view v = items
    a, b = pair
    for item in items:
        continue
    with open_thing() as handle:
        pass
    match n:
        case 1 if n > 0:
            pass
    other.field = 1
    other[n] = 2
    print(-n, n as float64, n is None, items[1:2], (1, 2), {1}, f"{n:>4}")
    print(lambda value: value, [value for value in items], 1 if flag else 2)
    print(1 < n < 3, n in items, 1.5, true, 2s)
    return

def passes_the_binding():
    use(x)

def assigns_the_binding():
    x = "b"

def writes_through_the_binding():
    x.field = 1

def indexes_through_the_binding():
    x[0] = 1

def views_the_binding():
    view v = x

def destructures_into_the_binding():
    x, y = pair

def loops_into_the_binding():
    for x in items:
        pass

def manages_into_the_binding():
    with thing() as x:
        pass

def captures_the_binding():
    f = lambda value: x

def comprehends_the_binding():
    f = [x for y in items]

def calls_another_method():
    print(x.upper())

def orders_the_binding():
    print(x < "b")
"#;
    let results = borrows(source, &named("dict", vec![text(), text()]));
    let expected = [
        ("compare_and_measure", true),
        ("statements_without_the_binding", true),
        ("passes_the_binding", false),
        ("assigns_the_binding", false),
        ("writes_through_the_binding", false),
        ("indexes_through_the_binding", false),
        ("views_the_binding", false),
        ("destructures_into_the_binding", false),
        ("loops_into_the_binding", false),
        ("manages_into_the_binding", false),
        ("captures_the_binding", false),
        ("comprehends_the_binding", false),
        ("calls_another_method", false),
        ("orders_the_binding", false),
    ];
    for ((name, borrowed), (expected_name, expected_borrowed)) in results.iter().zip(expected) {
        assert_eq!(name, expected_name);
        assert_eq!(*borrowed, expected_borrowed, "{name}");
    }
    assert_eq!(results.len(), expected.len());
}

#[test]
fn a_shared_callable_loop_binding_is_lent_only_for_direct_calls() {
    let mut callable = crate::sema::CallableType {
        task: false,
        call_kind: crate::sema::ClosureCallKind::Repeatable,
        params: vec![],
        return_type: Type::Unit,
    };
    let source = "def call():\n    x()\n\ndef save():\n    f = x\n";
    let outcomes = borrows(source, &Type::Callable(Box::new(callable.clone())));
    assert_eq!(
        outcomes,
        vec![("call".into(), true), ("save".into(), false)]
    );
    callable.call_kind = crate::sema::ClosureCallKind::MutableRepeatable;
    assert!(!borrows(source, &Type::Callable(Box::new(callable)))[0].1);
}

#[test]
fn an_empty_list_a_branch_releases_unread_is_made_only_on_the_other_branch() {
    use crate::mir::{Instruction, Rvalue};
    let source = r#"
def other(code: int64) -> list[uint8]:
    return [1, (code % 256) as uint8]

def pick(code: int64) -> list[uint8]:
    mut entry: list[uint8] = []
    if code < 256:
        entry.append(code as uint8)
    elif code < 512:
        entry = other(code)
    else:
        entry = other(7)
    return entry

def kept(code: int64) -> list[uint8]:
    mut entry: list[uint8] = []
    if code < 256:
        entry.append(code as uint8)
    print(entry.len())
    return entry

def main():
    print(pick(3))
    print(pick(300))
    print(kept(4))
"#;
    let module = crate::lower_source_to_mir(source).expect("the cases lower");
    let empty_literals = |name: &str| {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function lowers");
        function
            .blocks
            .iter()
            .map(|block| {
                block
                    .instructions
                    .iter()
                    .filter(|instruction| {
                        matches!(
                            instruction,
                            Instruction::Assign {
                                value: Rvalue::VecLiteral { elements, .. },
                                ..
                            } if elements.is_empty()
                        )
                    })
                    .count()
            })
            .collect::<Vec<_>>()
    };
    // `pick` makes its empty list where it appends, in the branch's block.
    let pick = empty_literals("pick");
    assert_eq!(pick.iter().sum::<usize>(), 1);
    assert_eq!(pick[0], 0, "the entry block no longer makes the list");
    // `kept` reads the list after the `if`, so it keeps it in the entry.
    assert_eq!(empty_literals("kept")[0], 1);
}

#[test]
fn a_member_read_only_compared_is_compared_where_the_field_lies() {
    use crate::mir::{Instruction, Operand, Rvalue};
    let source = r#"
class Node:
    tag: str
    depth: int64

def find(nodes: list[Node], name: str) -> int64:
    mut k = nodes.len() - 1
    while k >= 0:
        if nodes[k].tag == name:
            return k
        k -= 1
    return -1

def label(nodes: list[Node]) -> str:
    return nodes[0].tag + "!"

def shown(nodes: list[Node]) -> bool:
    print(nodes[0].tag)
    return nodes[0].tag != ""

def deep(nodes: list[Node]) -> bool:
    return nodes[0].depth == 3

def main():
    nodes = [Node(tag="p", depth=3)]
    print(find(nodes, "p"))
    print(label(nodes))
    print(shown(nodes))
    print(deep(nodes))
"#;
    let module = crate::lower_source_to_mir(source).expect("the cases lower");
    let function = |name: &str| {
        module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function lowers")
    };
    let members = |name: &str| {
        function(name)
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter(|instruction| {
                matches!(
                    instruction,
                    Instruction::Assign {
                        value: Rvalue::Member { .. },
                        ..
                    }
                )
            })
            .count()
    };
    // `find` compares the field of the element it read, and releases the
    // element after the comparison.
    assert_eq!(members("find"), 0);
    let block = function("find")
        .blocks
        .iter()
        .find(|block| {
            block.instructions.iter().any(|instruction| {
                matches!(instruction, Instruction::Assign {
                    value: Rvalue::Binary { left: Operand::Place(place), .. },
                    ..
                } if place.ends_with(".tag"))
            })
        })
        .expect("the comparison reads the field");
    let compare = block
        .instructions
        .iter()
        .position(|instruction| {
            matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Binary { .. },
                    ..
                }
            )
        })
        .expect("the block compares");
    let Instruction::Assign {
        value: Rvalue::Binary {
            left: Operand::Place(read),
            ..
        },
        ..
    } = &block.instructions[compare]
    else {
        unreachable!("found above");
    };
    let element = read.trim_end_matches(".tag");
    assert!(
        matches!(&block.instructions[compare + 1], Instruction::Release { place } if place == element),
        "{:?}",
        block.instructions
    );
    // A read that is concatenated, printed, or of a scalar field keeps its
    // `Member` read; the comparison in `shown` reads a second element read
    // of its own and goes in place.
    assert_eq!(members("label"), 1);
    assert_eq!(members("shown"), 1);
    assert_eq!(members("deep"), 1);
}

#[test]
fn a_viewed_key_is_copied_once_for_its_test_and_its_entry() {
    use crate::mir::{Instruction, Operand};
    let source = r#"
def counted(rows: list[list[str]]) -> dict[str, int64]:
    mut totals: dict[str, int64] = {}
    for row in rows:
        view name = row[0]
        match mut totals.lookup(name):
            case Lookup.Found(total):
                total += 1
            case Lookup.Missing:
                totals[name.clone()] = 1
    return totals

def main():
    print(f"{counted([["a"], ["b"], ["a"]])}")
"#;
    let module = crate::lower_source_to_mir(source).expect("the case lowers");
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "counted")
        .expect("the function lowers");
    let text_copies = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::ReadLoan { target, .. } => Some(target),
            _ => None,
        })
        .filter(|target| {
            function
                .local_types
                .iter()
                .any(|local| local.name == **target && local.ty == text())
        })
        .collect::<Vec<_>>();
    let [key] = &text_copies[..] else {
        panic!("one copy of the key should be left: {text_copies:?}");
    };
    // The entry's loan reads that copy, and each side releases it.
    let releases = function
        .blocks
        .iter()
        .filter(|block| {
            block.instructions.iter().any(
                |instruction| matches!(instruction, Instruction::Release { place } if place == *key),
            )
        })
        .count();
    assert_eq!(releases, 2);
    assert!(function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| matches!(
            instruction,
            Instruction::BeginElementLoan { selector: Operand::Place(place), .. } if place == *key
        )));
}

/// The marker of a debug build's match arm does not hide the second read
/// of the key.
#[test]
fn a_debug_build_keeps_the_same_tested_keys() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/run-pass/dict_str_keys_lent_from_a_list.au");
    let reads = |module: crate::mir::MirModule| {
        module
            .functions
            .iter()
            .find(|function| function.name == "count_views")
            .expect("the function lowers")
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter(|instruction| matches!(instruction, crate::mir::Instruction::ReadLoan { .. }))
            .count()
    };
    let normal = crate::lower_path_to_mir(&path).expect("the fixture lowers");
    let debug = crate::lower_path_to_mir_with_source_locations(&path).expect("the fixture lowers");
    assert_eq!(reads(debug), reads(normal));
}
