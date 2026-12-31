use super::shared_payload_reads;
use crate::lower_source_to_mir;
use crate::mir::{CleanupAction, Instruction, MirFunction};

const SOURCE: &str = r#"
enum Shelf:
    Numbers(items: list[int64], notes: list[str])
    Empty

def size(shelf: Shelf) -> int64:
    match shelf:
        case Shelf.Numbers(items, _):
            return items.len()
        case Shelf.Empty:
            return 0

def push(shelf: mut Shelf, value: int64):
    match mut shelf:
        case Shelf.Numbers(items, _):
            items.append(value)
        case Shelf.Empty:
            pass

def push_in_a_list(shelves: mut list[Shelf], value: int64):
    match mut shelves[0]:
        case Shelf.Numbers(items, _):
            items.append(value)
        case Shelf.Empty:
            pass

def push_until(shelf: mut Shelf, limit: int64):
    match mut shelf:
        case Shelf.Numbers(items, _):
            while items.len() < limit:
                items.append(limit)
        case Shelf.Empty:
            pass

def push_size(shelf: mut Shelf):
    match mut shelf:
        case Shelf.Numbers(items, _):
            items.append(1)
            items.append(size(shelf))
        case Shelf.Empty:
            pass

def main():
    mut shelf = Shelf.Numbers(items=[1], notes=["a"])
    push(shelf, 2)
    push_until(shelf, 4)
    push_size(shelf)
    mut shelves = [Shelf.Empty]
    push_in_a_list(shelves, 3)
    print(size(shelf))
"#;

fn function(name: &str) -> MirFunction {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    module
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
}

#[test]
fn an_arm_that_only_changes_its_payload_shares_the_payloads_box() {
    for name in ["push", "push_until", "push_in_a_list"] {
        assert!(!shared_payload_reads(&function(name)).is_empty(), "{name}");
    }
}

#[test]
fn an_arm_that_reads_the_scrutinee_works_on_a_copy() {
    // `size(shelf)` sees the shelf as it was before the first append.
    assert!(shared_payload_reads(&function("push_size")).is_empty());
    // A match that changes nothing has nothing to share.
    assert!(shared_payload_reads(&function("size")).is_empty());
}

#[test]
fn a_scrutinee_a_cleanup_reaches_is_never_shared() {
    let mut push = function("push");
    push.blocks[0].instructions.insert(
        0,
        Instruction::PushCleanup {
            place: "shelf".to_string(),
            action: CleanupAction::ResourceClose,
            callee: None,
        },
    );
    assert!(shared_payload_reads(&push).is_empty());
}
