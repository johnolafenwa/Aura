use crate::lower_source_to_mir;

use super::host_borrowed_operand;

const SOURCE: &str = r#"
import json

def text(docs: dict[int64, json.Value], id: int64) -> str:
    return json.dumps(docs[id])

def absent(docs: dict[int64, json.Value], id: int64) -> bool:
    return json.is_null(docs[id])

def number(docs: dict[int64, json.Value], id: int64) -> int64 | None:
    return json.as_int(docs[id])

def main():
    docs = {1: json.Value.Int(1)}
    print(text(docs, 1))
    print(absent(docs, 1))
    match number(docs, 1):
        case int64 as found:
            print(found)
        case None:
            print("none")
"#;

/// How many instructions of `name` a host builtin borrows an argument in.
fn host_borrows(name: &str) -> usize {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| host_borrowed_operand(instruction).is_some())
        .count()
}

#[test]
fn dumps_and_is_null_read_their_argument_where_it_lies() {
    assert_eq!(host_borrows("text"), 1);
    assert_eq!(host_borrows("absent"), 1);
}

#[test]
fn another_host_builtin_borrows_nothing() {
    assert_eq!(host_borrows("number"), 0);
}

const PUSH_SOURCE: &str = r#"
def appended(index: mut dict[str, list[int64]], key: str, id: int64):
    match mut index.lookup(key):
        case Lookup.Found(ids):
            ids.append(id)
        case Lookup.Missing:
            pass

def appended_twice(index: mut dict[int64, list[float64]], key: int64, weight: float64):
    match mut index.lookup(key):
        case Lookup.Found(weights):
            weights.append(weight)
            weights.append(weight * 2.0)
        case Lookup.Missing:
            pass

def measured(index: mut dict[str, list[int64]], key: str, id: int64) -> int64:
    match mut index.lookup(key):
        case Lookup.Found(ids):
            ids.append(id)
            return ids.len()
        case Lookup.Missing:
            return 0

def cleared(index: mut dict[str, list[int64]], key: str):
    match mut index.lookup(key):
        case Lookup.Found(ids):
            ids.clear()
        case Lookup.Missing:
            pass

def counted(counts: mut dict[str, int64], key: str):
    match mut counts.lookup(key):
        case Lookup.Found(count):
            count += 1
        case Lookup.Missing:
            pass

def read(index: dict[str, list[int64]], key: str) -> int64:
    match index.lookup(key):
        case Lookup.Found(ids):
            return ids.len()
        case Lookup.Missing:
            return 0

def main():
    mut index: dict[str, list[int64]] = {"a": []}
    appended(index, "a", 1)
    print(measured(index, "a", 2))
    cleared(index, "a")
    print(read(index, "a"))
    mut weights: dict[int64, list[float64]] = {1: []}
    appended_twice(weights, 1, 0.5)
    mut counts: dict[str, int64] = {"a": 0}
    counted(counts, "a")
"#;

fn push_loans(name: &str) -> usize {
    let function = lower_source_to_mir(PUSH_SOURCE)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    super::push_entry_loans(&function).len()
}

#[test]
fn an_entry_loan_that_only_appends_scalars_follows_its_entry() {
    assert_eq!(push_loans("appended"), 1);
    assert_eq!(push_loans("appended_twice"), 1);
}

#[test]
fn an_entry_loan_that_reads_or_changes_its_list_another_way_walks_its_path() {
    for name in ["measured", "cleared", "counted", "read"] {
        assert_eq!(push_loans(name), 0, "{name}");
    }
}

const CLONE_SOURCE: &str = r#"
def lookup(name: str, context: dict[str, str]) -> str:
    return context[name].clone()

def pick(names: list[str], index: int64) -> str:
    return names[index].clone()

def main():
    mut context: dict[str, str] = {}
    context["a"] = "b"
    print(lookup("a", context))
    print(pick(["x"], 0))
"#;

#[test]
fn a_clone_of_a_dict_entry_loan_reads_it_where_it_lies() {
    let mir = lower_source_to_mir(CLONE_SOURCE).expect("the source should lower");
    let function = |name: &str| {
        mir.functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist")
    };
    let dict = |source: &str| source == "context";
    // The clone is the loan's one read, later in its block, and it only
    // borrows the found value while it copies it.
    let copies = super::entry_copy_loans(function("lookup"), dict, |_| false);
    assert_eq!(copies.values().collect::<Vec<_>>(), [&true], "{copies:?}");
    let shadows = super::shadow_entry_copy_loans(
        function("lookup"),
        &copies,
        &std::collections::HashSet::new(),
        |_| Vec::new(),
    );
    assert_eq!(shadows.len(), 1, "{shadows:?}");
    // A list element's clone keeps its own path, as does a dict's when the
    // caller does not say the source is a dict.
    assert!(super::entry_copy_loans(function("pick"), dict, |_| false).is_empty());
    assert!(super::entry_copy_loans(function("lookup"), |_| false, |_| false).is_empty());
}

const BLOCK_SOURCE: &str = r#"
class Job:
    id: int64
    rank: int64
    done: bool
    title: str

def priority(job: Job) -> int64:
    return job.rank * 1000 + job.id

def done(job: Job) -> bool:
    if job.done:
        return true
    return job.done

def length(job: Job) -> int64:
    return job.title.byte_len()

def relay(job: Job) -> int64:
    return priority(job)

def rank_of(job: Job) -> int64:
    return job.rank

def main():
    mut jobs: list[Job] = []
    for i in range(4):
        jobs.append(Job(id=i, rank=i % 2, done=false, title="t"))
    jobs.sort(key=priority)
    mut total = 0
    for i in range(jobs.len()):
        total += priority(jobs[i]) + length(jobs[i])
    if done(jobs[0]):
        total += rank_of(jobs[1])
    print(total)
"#;

/// A parameter whose function reads only its scalar fields, in an
/// assignment, a branch, or a return, takes an element's bytes; one read
/// for a text field, or passed on, does not. A loan passed only to such
/// parameters is lent the element's bytes, with the fields they read.
#[test]
fn block_params_read_only_scalar_fields() {
    use super::{block_params, block_passed_loans, native_element_loans, BlockParam};
    use crate::mir::{Instruction, Rvalue};
    let module = lower_source_to_mir(BLOCK_SOURCE).expect("the source should lower");
    let classes = module
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect();
    let params = block_params(&module, &classes);
    let param = |fields: &[&str]| BlockParam {
        class: "Job".to_string(),
        fields: fields.iter().map(|field| field.to_string()).collect(),
    };
    assert_eq!(
        params.get(&("priority".to_string(), 0)),
        Some(&param(&["id", "rank"]))
    );
    assert_eq!(
        params.get(&("done".to_string(), 0)),
        Some(&param(&["done"]))
    );
    assert_eq!(
        params.get(&("rank_of".to_string(), 0)),
        Some(&param(&["rank"]))
    );
    for name in ["length", "relay", "main"] {
        assert!(
            !params.keys().any(|(function, _)| function == name),
            "{name}"
        );
    }
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let (uses, _) = native_element_loans(
        main,
        // Every parameter here is borrowed.
        |instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Call { args, .. },
                ..
            } => args.iter().map(|arg| &arg.value).collect(),
            _ => Vec::new(),
        },
        |_| true,
        |_| false,
    );
    let mut passed = block_passed_loans(main, &uses, &params)
        .into_values()
        .map(|param| param.fields)
        .collect::<Vec<_>>();
    passed.sort();
    // The key sort's loan and `priority(jobs[i])`, `done(jobs[0])`, and
    // `rank_of(jobs[1])`; the loan passed to `length` is not.
    assert_eq!(
        passed,
        [
            vec!["done".to_string()],
            vec!["id".to_string(), "rank".to_string()],
            vec!["id".to_string(), "rank".to_string()],
            vec!["rank".to_string()],
        ]
    );
}

/// A read-only loan of a whole element of a local list, passed on as it
/// is, lends the element's box. A loan of a place inside the element, one
/// another selection begins on, and one the caller turns away do not.
#[test]
fn box_lending_loans_lend_whole_elements_of_local_lists() {
    use super::{box_lending_loans, native_element_loans};
    use crate::mir::{Instruction, Rvalue};
    let source = include_str!("../tests/fixtures/run-pass/loops_lend_boxes_of_shared_lists.au");
    let module = lower_source_to_mir(source).expect("the source should lower");
    let lending = |name: &str, boxed: bool| {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist");
        let (uses, _) = native_element_loans(
            function,
            // Every parameter here is borrowed.
            |instruction| match instruction {
                Instruction::Assign {
                    value: Rvalue::Call { args, .. },
                    ..
                } => args.iter().map(|arg| &arg.value).collect(),
                _ => Vec::new(),
            },
            |_| true,
            |_| false,
        );
        box_lending_loans(function, &uses, |_, _| boxed).len()
    };
    assert_eq!(lending("lends", true), 1);
    assert_eq!(lending("held", true), 2);
    assert_eq!(lending("row_weight", true), 1);
    assert_eq!(lending("lends", false), 0);
    // `counters[pick].name` selects a place inside the element.
    assert_eq!(lending("named", true), 0);
    // `row[pick]` begins on the loan of `rows[pick]`.
    assert_eq!(lending("nested", true), 0);
}

/// A callable value borrows an argument its contract borrows, unless it
/// changes what it captures. The loan of a sort whose key captures a value
/// is followed, with the reference its call takes.
#[test]
fn callable_values_borrow_the_loans_they_are_passed() {
    use super::{native_element_loans, value_borrowed_operands};
    use crate::mir::{Instruction, Operand};
    let module = lower_source_to_mir(
        r#"
class Row:
    rank: int64
    name: str

def main():
    mut rows = [Row(rank=2, name="b"), Row(rank=1, name="a")]
    offset = len(rows)
    rows.sort(key=lambda row: row.rank + offset)
    print(rows[0].name)
"#,
    )
    .expect("the source should lower");
    let main = module
        .functions
        .iter()
        .find(|function| function.name == "main")
        .expect("main should lower");
    let local_type = |name: &str| {
        main.local_types
            .iter()
            .find(|local| local.name == name)
            .map(|local| &local.ty)
    };
    let borrowed = main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .flat_map(|instruction| value_borrowed_operands(instruction, local_type))
        .collect::<Vec<_>>();
    let [Operand::Place(loan)] = borrowed[..] else {
        panic!("one loan passed to the key: {borrowed:?}");
    };
    assert!(main
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .any(|instruction| matches!(
            instruction,
            Instruction::BeginElementLoan { loan: begun, .. } if begun == loan
        )));
    let (uses, _) = native_element_loans(
        main,
        |instruction| value_borrowed_operands(instruction, local_type),
        |_| false,
        |_| false,
    );
    assert!(uses.contains_key(loan));
    // With no type to say what the callee borrows, nothing is followed.
    let (uses, _) = native_element_loans(main, |_| Vec::new(), |_| false, |_| false);
    assert!(!uses.contains_key(loan));
}

/// A branch that tests a field through a view reads it in the element: a
/// loan that may change the element is still followed, and so is one that
/// only reads it.
#[test]
fn a_branch_that_tests_a_field_follows_the_loan() {
    let module = lower_source_to_mir(include_str!(
        "../tests/fixtures/run-pass/element_view_fields_tested_in_place.au"
    ))
    .expect("the source should lower");
    for (name, mutable) in [("Memory.sweep", true), ("Memory.living", false)] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the method should exist");
        let (uses, _) = super::native_element_loans(function, |_| Vec::new(), |_| false, |_| false);
        let [usage] = uses.values().collect::<Vec<_>>()[..] else {
            panic!("{name}: one loan is followed, found {uses:?}");
        };
        assert_eq!(usage.mutable, mutable, "{name}");
        assert_eq!(usage.projects, mutable, "{name}");
    }
}

/// The loans of a loop over the elements of a list it may change move the
/// list into boxes at once, and a loan begun outside a loop, or one that only
/// reads, does not.
#[test]
fn loans_that_change_elements_in_a_loop_settle_their_lists() {
    let module = lower_source_to_mir(
        r#"
class Item:
    name: str
    count: int64

def every(rows: mut list[list[Item]]):
    for row in mut rows:
        for item in mut row:
            item.count += 1

def one(items: mut list[Item], i: int64):
    view mut item = items[i]
    item.count += 1

def total(items: list[Item]) -> int64:
    mut sum = 0
    for i in range(items.len()):
        view item = items[i]
        sum += item.count
    return sum

def main():
    mut rows = [[Item(name="a", count=1)]]
    every(rows)
    one(rows[0], 0)
    print(total(rows[0]))
"#,
    )
    .expect("the source should lower");
    let module = super::super::validated_for_emission(&module).expect("the module validates");
    let settles = |name: &str| {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist");
        let (uses, _) = super::native_element_loans(function, |_| Vec::new(), |_| false, |_| false);
        assert!(!uses.is_empty(), "{name}: no loan is followed");
        uses.values().map(|usage| usage.settles).collect::<Vec<_>>()
    };
    assert_eq!(settles("every"), [true, true]);
    assert_eq!(settles("one"), [false]);
    assert_eq!(settles("total"), [false]);
}

const TRAIT_OBJECTS: &str = r#"
trait Event:
    def cost(self) -> int64

class Click:
    x: int64

class Close:
    reason: str

impl Event for Click:
    def cost(self) -> int64:
        return self.x

impl Event for Close:
    def cost(self) -> int64:
        return self.reason.byte_len()

def clicks(events: list[dyn Event]) -> int64:
    mut total = 0
    for event in events:
        match event:
            case Click as click:
                total += click.x
            case _:
                total += event.cost()
    return total

def kept(events: list[dyn Event]) -> dyn Event:
    for event in events:
        match event:
            case Click as click:
                return Click(x=click.x)
            case _:
                pass
    return Click(x=0)

def named(events: dict[str, dyn Event], name: str) -> int64:
    return events[name].cost()

def main():
    print(clicks([Click(x=1), Close(reason="a")]))
    print(named({"a": Click(x=1)}, "a"))
    print(kept([]).cost())
"#;

/// Whether `instruction` calls a method of a trait, on what receiver.
fn trait_receiver(instruction: &crate::mir::Instruction) -> Option<&crate::mir::Operand> {
    match instruction {
        crate::mir::Instruction::Assign {
            value:
                crate::mir::Rvalue::Call {
                    callee: crate::mir::CallTarget::TraitMember { object, .. },
                    ..
                },
            ..
        } => Some(object),
        _ => None,
    }
}

#[test]
fn a_trait_object_matched_on_by_its_class_is_read_where_its_list_keeps_it() {
    let module = lower_source_to_mir(TRAIT_OBJECTS).expect("the source should lower");
    for name in ["clicks", "kept"] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist");
        let (uses, _) = super::native_element_loans(
            function,
            |instruction| trait_receiver(instruction).into_iter().collect(),
            |_| false,
            |_| false,
        );
        assert_eq!(uses.len(), 1, "{name}: {uses:?}");
        assert!(
            uses.values().all(|usage| usage.lends && !usage.mutable),
            "{name}: {uses:?}"
        );
    }
}

#[test]
fn a_method_called_on_a_dict_entry_reads_it_where_it_lies() {
    let module = lower_source_to_mir(TRAIT_OBJECTS).expect("the source should lower");
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "named")
        .expect("the function should exist");
    let dict = |source: &str| source == "events";
    let copies = super::entry_copy_loans(function, dict, |instruction| {
        trait_receiver(instruction).is_some()
    });
    assert_eq!(copies.len(), 1, "{copies:?}");
    let shadows = |borrows: bool| {
        super::shadow_entry_copy_loans(
            function,
            &copies,
            &std::collections::HashSet::new(),
            |instruction| {
                trait_receiver(instruction)
                    .filter(|_| borrows)
                    .into_iter()
                    .collect()
            },
        )
    };
    assert_eq!(shadows(true).len(), 1);
    // A call that does not borrow its receiver reads a copy.
    assert!(shadows(false).is_empty());
    // Nor is the entry held for a call that may do more than read it.
    assert!(super::entry_copy_loans(function, dict, |_| false).is_empty());
}

#[test]
fn a_counter_that_starts_at_its_step_takes_a_zero_entry_on_a_miss() {
    let source = include_str!("../tests/fixtures/run-pass/text_counter_updates.au");
    let seeded = |source: &str| {
        let module = lower_source_to_mir(source).expect("the source should lower");
        let bump = module
            .functions
            .iter()
            .find(|function| function.name == "bump")
            .expect("the function should exist");
        super::fused_entry_probes(bump)
            .values()
            .filter(|probe| probe.zero_seeded)
            .count()
    };
    assert_eq!(seeded(source), 1);
    // A miss that starts somewhere else can't add to zero.
    assert_eq!(
        seeded(&source.replace("counts[key] = 3", "counts[key] = 4")),
        0
    );
}

/// A loan that is only written puts the new box into its slot. One that is
/// also read whole, or only read, does not.
#[test]
fn a_loan_that_is_only_written_replaces_its_place() {
    let module = lower_source_to_mir(
        r#"
enum Value:
    Undefined
    Text(value: str)

class Binding:
    name: str
    current: Value

class Frame:
    bindings: list[Binding]

def write(frames: mut list[Frame], frame: int64, slot: int64, value: own Value):
    frames[frame].bindings[slot].current = value

def name(frames: list[Frame], frame: int64, slot: int64) -> str:
    view binding = frames[frame].bindings[slot]
    return binding.name.clone()

def main():
    mut frames = [Frame(bindings=[Binding(name="a", current=Value.Undefined)])]
    write(frames, 0, 0, Value.Text("b"))
    print(name(frames, 0, 0))
"#,
    )
    .expect("the source should lower");
    let module = super::super::validated_for_emission(&module).expect("the module validates");
    for (name, count) in [("write", 1), ("name", 0)] {
        let function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the function should exist");
        let (uses, _) = super::native_element_loans(function, |_| Vec::new(), |_| false, |_| false);
        let replacing = uses.values().filter(|usage| usage.replaces).count();
        assert_eq!(replacing, count, "{name}: {uses:?}");
    }
}
