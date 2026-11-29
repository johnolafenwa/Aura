use std::collections::HashMap;

use super::super::direct_terminator_successors;
use super::{spare_list_plan, SpareListPlan};
use crate::lower_source_to_mir;
use crate::sema::Type;

const FIXTURE: &str = include_str!("../tests/fixtures/run-pass/loops_keep_the_list_they_drop.au");

const OTHERS: &str = r#"
def once(seed: int64) -> int64:
    mut first: list[int64] = []
    first.append(seed)
    second: list[int64] = []
    return first.len() + second.len()

def no_literal(rounds: int64) -> int64:
    mut total = 0
    for round in range(rounds):
        row = [round, round + 1]
        total += row[0]
    return total

def texts(rounds: int64) -> int64:
    mut total = 0
    mut current: list[str] = ["a"]
    for round in range(rounds):
        mut following: list[str] = []
        for text in current:
            following.append(text + "b")
        total += following.len()
        current = following
    return total

def two_types(rounds: int64) -> int64:
    mut total = 0
    mut whole: list[int64] = [1]
    mut parts: list[float64] = [0.5]
    for round in range(rounds):
        mut next_whole: list[int64] = []
        next_whole.append(round)
        mut next_parts: list[float64] = []
        next_parts.append(0.25)
        total += whole.len() + parts.len()
        whole = next_whole
        parts = next_parts
    return total

def main():
    print(once(1) + no_literal(2) + texts(3) + two_types(4))
"#;

fn plan(source: &str, name: &str) -> Option<SpareListPlan> {
    let function = lower_source_to_mir(source)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    let scalars = ["int64", "float64", "bool"];
    let element_of = |local: &str| {
        let ty = function
            .local_types
            .iter()
            .find(|entry| entry.name == local)
            .map(|entry| &entry.ty)?;
        match ty {
            Type::Named(list, args) if list == "list" => match args.as_slice() {
                [element @ Type::Named(scalar, _)] if scalars.contains(&scalar.as_str()) => {
                    Some(element.clone())
                }
                _ => None,
            },
            _ => None,
        }
    };
    let successors = function
        .blocks
        .iter()
        .map(|block| {
            (
                block.label.as_str(),
                direct_terminator_successors(&block.terminator),
            )
        })
        .collect::<HashMap<_, _>>();
    spare_list_plan(&function, element_of, &successors)
}

fn named(name: &str) -> Type {
    Type::Named(name.to_string(), Vec::new())
}

#[test]
fn a_loop_that_drops_a_list_and_makes_an_empty_one_keeps_the_box() {
    for (name, element) in [
        ("steps", "int64"),
        ("halves", "float64"),
        ("flags", "bool"),
        ("kept_elsewhere", "int64"),
        ("leaves_early", "int64"),
        ("trips", "int64"),
    ] {
        let found = plan(FIXTURE, name).unwrap_or_else(|| panic!("{name} has no plan"));
        assert_eq!(found.element, named(element), "{name}: {found:?}");
        assert!(!found.released.is_empty(), "{name}: {found:?}");
    }
}

#[test]
fn only_lists_dropped_in_a_loop_that_makes_one_take_part() {
    // Both lists are released, but outside any loop.
    assert_eq!(plan(OTHERS, "once"), None);
    // The loop drops a list each pass and makes no empty one.
    assert_eq!(plan(OTHERS, "no_literal"), None);
    // A list of `str` keeps boxes or views, which need a drop.
    assert_eq!(plan(OTHERS, "texts"), None);
}

#[test]
fn one_element_type_takes_part_in_a_function() {
    let found = plan(OTHERS, "two_types").expect("a loop drops both lists");
    assert_eq!(found.element, named("int64"), "{found:?}");
    assert!(found.released.contains("whole"), "{found:?}");
    assert!(!found.released.contains("parts"), "{found:?}");
    assert!(!found.released.contains("next_parts"), "{found:?}");
}
