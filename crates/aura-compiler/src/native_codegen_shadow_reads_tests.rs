use std::collections::HashSet;

use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction};

use super::super::element_loans::entry_copy_loans;
use super::{
    node_read_loans, payload_read, shadow_ends, shadow_read_loans, NodePayload, ShadowEnds,
};

const SOURCE: &str = r#"
import json

def cloned(fields: dict[str, json.Value], name: str) -> str:
    match fields.lookup(name):
        case Lookup.Found(value):
            match value:
                case json.Value.String(text):
                    return text.clone()
                case _:
                    return ""
        case Lookup.Missing:
            return ""

def kept(fields: dict[str, json.Value], name: str) -> str:
    match fields.lookup(name):
        case Lookup.Found(value):
            match value:
                case json.Value.String(text):
                    out = text.clone()
                    print(text)
                    return out
                case _:
                    return ""
        case Lookup.Missing:
            return ""

def measured(fields: dict[str, json.Value], name: str) -> int64:
    match fields.lookup(name):
        case Lookup.Found(value):
            match value:
                case json.Value.Array(items):
                    return items.len()
                case _:
                    return 0
        case Lookup.Missing:
            return 0

def main():
    fields = {"a": json.Value.String("x")}
    print(cloned(fields, "a"))
    print(kept(fields, "a"))
    print(measured(fields, "a"))
"#;

fn function(name: &str) -> MirFunction {
    lower_source_to_mir(SOURCE)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
}

fn shadow_reads(name: &str) -> usize {
    let function = function(name);
    let copies = entry_copy_loans(&function, |_| false, |_| false);
    shadow_read_loans(&function, &copies, &HashSet::new()).len()
}

#[test]
fn a_matched_read_whose_payload_is_only_cloned_reads_in_place() {
    assert_eq!(shadow_reads("cloned"), 1);
}

#[test]
fn a_payload_read_by_anything_else_keeps_its_copy() {
    assert_eq!(shadow_reads("kept"), 0);
}

#[test]
fn a_payload_a_method_reads_keeps_its_copy() {
    assert_eq!(shadow_reads("measured"), 0);
}

fn ends(source: &str, name: &str, lent: bool) -> ShadowEnds {
    let function = lower_source_to_mir(source)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    let copies = entry_copy_loans(&function, |_| false, |_| false);
    let reads = shadow_read_loans(&function, &copies, &HashSet::new());
    assert_eq!(reads.len(), 1);
    shadow_ends(&function, &reads, |_| lent)
}

#[test]
fn a_shadow_outlasts_its_loan_until_the_payload_it_holds_is_copied() {
    let ends = ends(SOURCE, "cloned", true);
    assert_eq!(ends.held.len(), 1);
    assert!(ends.owned.is_empty());
    let (end_block, end) = ends.held.iter().next().expect("one end is held");
    let (release_block, release) = ends.after.keys().next().expect("one release ends it");
    assert_eq!(end_block, release_block);
    assert!(end < release);
}

#[test]
fn a_shadow_whose_payload_has_a_box_of_its_own_ends_with_its_loan() {
    assert_eq!(ends(SOURCE, "cloned", false), ShadowEnds::default());
}

#[test]
fn a_payload_read_after_another_release_takes_its_own_box_first() {
    let mut function = function("cloned");
    let copies = entry_copy_loans(&function, |_| false, |_| false);
    let reads = shadow_read_loans(&function, &copies, &HashSet::new());
    let held = shadow_ends(&function, &reads, |_| true).held;
    let (label, end) = held.into_iter().next().expect("its end is held");
    // The release may free the dict that lends the entry.
    let block = function
        .blocks
        .iter_mut()
        .find(|block| block.label == label);
    block.expect("the block should exist").instructions.insert(
        end + 1,
        Instruction::Release {
            place: "fields".to_string(),
        },
    );
    let ends = shadow_ends(&function, &reads, |_| true);
    assert!(ends.held.is_empty() && ends.after.is_empty());
    assert_eq!(ends.owned.len(), 1);
    assert_eq!(ends.owned[0].0, (label, end));
}

const NODE_SOURCE: &str = r#"
import json

def cloned_twice(fields: dict[str, json.Value], name: str) -> str:
    match fields.lookup(name):
        case Lookup.Found(value):
            match value:
                case json.Value.String(text):
                    first = text.clone()
                    return first + text.clone()
                case _:
                    return ""
        case Lookup.Missing:
            return ""

def dumped(fields: dict[str, json.Value], name: str) -> str:
    match fields.lookup(name):
        case Lookup.Found(value):
            match value:
                case json.Value.Object(inner):
                    return f"{inner.len()}"
                case _:
                    return ""
        case Lookup.Missing:
            return ""

def main():
    fields = {"a": json.Value.String("x")}
    print(cloned_twice(fields, "a"))
    print(dumped(fields, "a"))
"#;

fn node_reads(source: &str, name: &str) -> Vec<Vec<NodePayload>> {
    let function = lower_source_to_mir(source)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    let copies = entry_copy_loans(&function, |_| false, |_| false);
    node_read_loans(&function, &copies, &HashSet::new())
        .into_values()
        .map(|read| {
            // Each payload local's one kind of use is the read it makes.
            for (payload, made) in &read.payloads {
                let reads = function
                    .blocks
                    .iter()
                    .flat_map(|block| &block.instructions)
                    .filter_map(|instruction| match instruction {
                        Instruction::Assign { value, .. } => payload_read(value),
                        _ => None,
                    })
                    .filter(|(read, _)| read == payload)
                    .collect::<Vec<_>>();
                assert!(!reads.is_empty(), "{payload}");
                assert!(reads.iter().all(|(_, read)| read == made), "{payload}");
            }
            read.payloads.into_values().collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_string_cloned_once_and_an_array_only_measured_read_their_node() {
    assert_eq!(node_reads(SOURCE, "cloned"), [[NodePayload::Text]]);
    assert_eq!(node_reads(SOURCE, "measured"), [[NodePayload::Len]]);
}

#[test]
fn a_payload_used_another_way_reads_no_node() {
    assert!(node_reads(SOURCE, "kept").is_empty());
    assert!(node_reads(NODE_SOURCE, "cloned_twice").is_empty());
    assert!(node_reads(NODE_SOURCE, "dumped").is_empty());
}

#[test]
fn only_a_clone_or_a_length_of_a_place_is_a_payload_read() {
    let function = function("kept");
    let reads = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign { value, .. } => Some(payload_read(value).map(|(_, read)| read)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        reads.iter().flatten().collect::<Vec<_>>(),
        [&NodePayload::Text]
    );
    assert!(reads.contains(&None));
}
