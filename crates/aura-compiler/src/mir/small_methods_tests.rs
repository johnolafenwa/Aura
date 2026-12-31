use super::*;

const QUEUES: &str = r#"
from collections import Deque

class Item:
    name: str

class Meter:
    total: float64
    count: int64
    items: list[Item]

    def add(mut self, value: float64):
        self.total = self.total + value

    def full(self) -> bool:
        return self.items.len() > 3

    def keep(mut self, item: own Item):
        self.items.append(item)

    def ignore(self, item: own Item) -> int64:
        return 1

    def next(mut self) -> int64:
        self.count += 1
        return self.count

    def half(self, by: int64) -> int64:
        return self.count // by

class Hall:
    meter: Meter
    recent: Deque[int64]

def small(hall: mut Hall):
    hall.recent.push_back(3)
    hall.meter.add(1.5)
    hall.meter.keep(Item("a"))
    print(hall.meter.full())
    print(hall.recent.len())

def kept(hall: mut Hall):
    print(hall.meter.next())
    print(hall.meter.half(2))
    print(hall.meter.ignore(Item("b")))

def through_a_view(hall: mut Hall):
    view mut meter = hall.meter
    meter.add(2.0)

def main():
    mut hall = Hall(Meter(0.0, 0, []), Deque[int64]())
    small(hall)
    kept(hall)
    through_a_view(hall)
    print(f"{hall.meter.total} {hall.meter.count} {hall.meter.items.len()}")
"#;

fn method_calls(module: &MirModule, function: &str) -> Vec<String> {
    module
        .functions
        .iter()
        .find(|candidate| candidate.name == function)
        .expect("the module has the function")
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee: CallTarget::Member { field, .. },
                        ..
                    },
                ..
            } => Some(field.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_method_of_one_line_that_cannot_fail_runs_in_its_caller() {
    let module = crate::lower_source_to_mir(QUEUES).expect("the source lowers");
    assert!(method_calls(&module, "small").is_empty());
}

#[test]
fn a_method_that_can_fail_or_leaves_a_value_to_free_is_called() {
    let module = crate::lower_source_to_mir(QUEUES).expect("the source lowers");
    assert_eq!(
        method_calls(&module, "kept"),
        ["next", "half", "ignore"].map(String::from)
    );
    // The place a view names is not one a method's fields can be read from.
    assert_eq!(method_calls(&module, "through_a_view"), ["add".to_string()]);
}

#[test]
fn a_debug_build_keeps_every_call() {
    let program = crate::check_source(QUEUES).expect("the source checks");
    let debug = lower_with_source_locations(&program);
    assert_eq!(method_calls(&debug, "small").len(), 5);
    let kept = keeping_small_calls(|| lower(&program));
    assert_eq!(method_calls(&kept, "small").len(), 5);
}

#[test]
fn an_empty_enter_method_is_called() {
    let module = crate::lower_source_to_mir(
        r#"
class Guard:
    name: str

    def __enter__(mut self):
        pass

    def __exit__(mut self):
        print(self.name)

def main():
    with guard = Guard("g"):
        print("inside")
"#,
    )
    .expect("the source lowers");
    assert!(method_calls(&module, "main").contains(&"__enter__".to_string()));
}
