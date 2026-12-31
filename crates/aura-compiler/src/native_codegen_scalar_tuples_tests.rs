use std::collections::{HashMap, HashSet};

use super::plan;
use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction};
use crate::sema::Type;

const SOURCE: &str = r#"
def updated(totals: mut dict[int64, (int64, int64)], key: int64):
    match mut totals.lookup(key):
        case Lookup.Found(entry):
            entry = (entry[0] + 1, entry[1])
        case Lookup.Missing:
            totals[key] = (1, 0)

def replaced(key: int64) -> int64:
    mut totals: dict[int64, (int64, int64)] = {}
    totals[key] = (1, 2)
    entry = totals[key]
    totals[key] = (entry[0], 5)
    return entry[0]

def returned(key: int64) -> (int64, int64):
    pair = (key, 1)
    return pair

def shown(key: int64) -> str:
    pair = (key, 1)
    return f"{pair}"

def keyed(places: dict[(int64, int64), (int64, int64)], x: int64) -> int64:
    key = (x, 1)
    found = places[key]
    return found[1]

def counted(counts: mut dict[(int64, int64), int64], x: int64) -> bool:
    key = (x, x + 1)
    match mut counts.lookup(key):
        case Lookup.Found(count):
            count += 1
        case Lookup.Missing:
            counts[key] = 1
    return (x, 2) in counts

def wide(seen: set[(int64, int64, int64, int64, int64, int64, int64, int64, int64)], x: int64) -> bool:
    key = (x, 1, 2, 3, 4, 5, 6, 7, 8)
    return key in seen

def main():
    mut counts: dict[(int64, int64), int64] = {}
    print(counted(counts, 1))
    print(wide({(1, 1, 2, 3, 4, 5, 6, 7, 8)}, 1))
    mut totals: dict[int64, (int64, int64)] = {}
    updated(totals, 1)
    print(replaced(2) + returned(1)[0] + keyed({(1, 1): (2, 3)}, 1))
    print(shown(3))
"#;

fn function(name: &str) -> MirFunction {
    lower_source_to_mir(SOURCE)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
}

/// The plan of `name` with every tuple local but the loans as a candidate.
fn planned(name: &str) -> (HashMap<String, Vec<bool>>, HashSet<String>, usize) {
    let function = function(name);
    let loans = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan { loan, .. } => Some(loan),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let candidates = function
        .local_types
        .iter()
        .filter_map(|local| match &local.ty {
            Type::Tuple(elements) if !loans.contains(&local.name) => {
                Some((local.name.clone(), elements.len()))
            }
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let count = candidates.len();
    let (locals, loans) = plan(&function, candidates);
    (locals, loans, count)
}

#[test]
fn an_entry_that_is_read_and_replaced_by_element_needs_no_box() {
    let (locals, loans, _) = planned("updated");
    assert!(!locals.is_empty());
    assert_eq!(loans.len(), 1, "{loans:?}");
}

#[test]
fn an_indexed_entry_reads_only_the_elements_that_are_used() {
    let (locals, loans, _) = planned("replaced");
    assert_eq!(locals.get("entry"), Some(&vec![true, false]));
    // Each stored tuple is written whole.
    assert!(locals.values().any(|read| read == &vec![true, true]));
    assert!(loans.is_empty());
}

#[test]
fn a_tuple_that_leaves_the_function_or_is_shown_keeps_its_box() {
    for name in ["returned", "shown"] {
        let (locals, _, candidates) = planned(name);
        assert!(candidates > 0);
        assert!(locals.is_empty(), "{name}: {locals:?}");
    }
}

#[test]
fn a_tuple_used_as_a_key_is_held_as_words() {
    let (locals, _, _) = planned("keyed");
    assert_eq!(locals.get("key"), Some(&vec![true, true]));
    let (locals, loans, _) = planned("counted");
    assert!(locals.len() >= 2, "{locals:?}");
    assert!(locals.values().all(|read| read == &vec![true, true]));
    assert!(loans.is_empty(), "{loans:?}");
}

#[test]
fn a_key_of_more_words_than_the_runtime_reads_keeps_its_box() {
    let (locals, _, candidates) = planned("wide");
    assert!(candidates > 0);
    assert!(locals.is_empty(), "{locals:?}");
}
