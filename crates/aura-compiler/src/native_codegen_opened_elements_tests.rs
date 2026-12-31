use super::super::nested_reads::tests::emitted;
use super::super::view_locals::is_view_local;
use crate::mir::Instruction;

const CLASSES: &str = "\
class Inner:
    name: str
    tags: list[str]

class Job:
    id: int64
    inner: Inner
    name: str

class Data:
    jobs: list[list[Job]]
    pairs: list[list[(int64, float64)]]
    rows: list[list[float64]]

def longer(names: mut list[list[str]]) -> int64:
    names.append([])
    return 1

";

fn work(params: &str, body: &str) -> Vec<Instruction> {
    let source = format!("{CLASSES}def work({params}, i: int64) -> int64:\n{body}\n");
    emitted(&source, "work")
}

/// The projections of the element loans in `instructions`.
fn projections(instructions: &[Instruction]) -> Vec<&str> {
    instructions
        .iter()
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan { projection, .. }
            | Instruction::ReborrowElement { projection, .. } => Some(projection.as_str()),
            _ => None,
        })
        .collect()
}

fn views(instructions: &[Instruction]) -> usize {
    instructions
        .iter()
        .filter(|instruction| {
            matches!(instruction, Instruction::ReadLoan { target, .. } if is_view_local(target))
        })
        .count()
}

#[test]
fn a_text_in_an_element_is_read_in_the_element() {
    let found = work("jobs: list[Job]", "    return jobs[i].inner.name.len()");
    assert_eq!(projections(&found), [""]);
}

#[test]
fn a_list_in_an_element_is_reached_through_the_element() {
    let found = work("jobs: list[Job]", "    return jobs[i].inner.tags[0].len()");
    assert_eq!(projections(&found), ["", ""]);
}

#[test]
fn a_collection_in_an_element_is_viewed() {
    let found = work("d: Data", "    return d.jobs[1][i].id");
    assert_eq!(views(&found), 1);
    let found = work("d: Data", "    return d.pairs[1][i][0]");
    assert_eq!(views(&found), 1);
}

#[test]
fn a_row_of_numbers_keeps_its_own_form() {
    let found = work("d: Data", "    return d.rows[1][i] as int64");
    assert_eq!(views(&found), 0);
}

#[test]
fn a_list_that_a_call_changes_is_not_viewed() {
    let found = work(
        "names: mut list[list[str]]",
        "    first = names[1].len()\n    return first + longer(names)",
    );
    assert_eq!(views(&found), 0);
}

#[test]
fn a_field_of_an_entry_is_read_in_the_entry() {
    let found = work("jobs: dict[int64, Job]", "    return jobs[i].id");
    assert_eq!(projections(&found), [""]);
    let found = work(
        "jobs: dict[int64, Job]",
        "    return jobs[i].inner.name.len()",
    );
    assert_eq!(projections(&found), [""]);
}
