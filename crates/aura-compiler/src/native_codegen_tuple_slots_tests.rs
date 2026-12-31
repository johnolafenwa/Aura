use std::collections::{HashMap, HashSet};

use super::super::result_slots::plan;
use super::super::tests::{emit_unoptimized_object, object_function_referenced_symbols};
use super::super::{emit_host_object, validated_for_emission};
use super::*;
use crate::lower_source_to_mir;
use crate::mir::MirOwnership;

const SOURCE: &str = include_str!("../tests/fixtures/run-pass/pairs_of_optionals.au");

fn module(source: &str) -> MirModule {
    let mir = lower_source_to_mir(source).expect("the source should lower");
    validated_for_emission(&mir).expect("the source should validate")
}

fn planned(module: &MirModule) -> ResultSlotPlan {
    let classes = module
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect();
    let locals = crate::mir::ownership::explicit_locals(module);
    plan(module, &classes, &locals)
}

fn slots(plan: &ResultSlotPlan, function: &str) -> usize {
    plan.tuples.get(function).map_or(0, Vec::len)
}

fn optional(member: &str) -> Type {
    crate::sema::optional_type(Type::named(member))
}

#[test]
fn a_function_whose_callers_take_its_tuple_apart_gets_a_twin() {
    let plan = planned(&module(SOURCE));
    for function in ["split", "parse", "forward", "pick", "first_word"] {
        assert!(plan.twins.contains(function), "`{function}` has a twin");
        assert!(slots(&plan, function) > 0, "`{function}` keeps a slot");
    }
    assert!(slots(&plan, "insert") > 0);
}

#[test]
fn a_tuple_that_escapes_stays_a_box() {
    let source = r#"
def pair(value: int64) -> (str, int64):
    return (f"n{value}", value)

def kept(value: int64) -> list[(str, int64)]:
    return [pair(value)]

def shown(value: int64) -> str:
    return f"{pair(value)}"

def through(make: def(value: int64) -> (str, int64)) -> int64:
    text, number = make(3)
    return number + len(text)

def numbers(value: int64) -> (int64, int64):
    return (value, value + 1)

def main():
    print(kept(1))
    print(shown(2))
    print(through(pair))
    low, high = numbers(4)
    print(low + high)
"#;
    let module = module(source);
    let plan = planned(&module);
    // Every caller of `pair` keeps the tuple whole, and `numbers` returns
    // words without a slot.
    assert!(plan.twins.is_empty(), "{:?}", plan.twins);
    for function in ["kept", "shown", "through", "numbers"] {
        assert_eq!(slots(&plan, function), 0, "`{function}` keeps no slot");
    }
}

#[test]
fn a_module_that_states_no_ownership_has_no_tuple_slots() {
    let mut module = module(SOURCE);
    module.ownership = MirOwnership::Implicit;
    let plan = planned(&module);
    assert!(plan.tuples.is_empty() && plan.twins.is_empty());
}

#[test]
fn a_slot_holds_up_to_eight_words_with_a_box_among_them() {
    let classes = HashMap::new();
    let holds = |elements: Vec<Type>| slot_elements(&Type::Tuple(elements), &classes).is_some();
    let int64 = || Type::named("int64");
    let text = || Type::named("str");
    assert!(holds(vec![text(), int64()]));
    assert!(holds(vec![optional("str"), Type::Unit]));
    // Numbers alone are words already.
    assert!(!holds(vec![int64(), int64()]));
    assert!(!holds(vec![optional("int64"), int64()]));
    // `str | None` takes its tag and its payload: four of them fit.
    assert!(holds(vec![optional("str"); 4]));
    assert!(!holds(vec![
        optional("str"),
        optional("str"),
        optional("str"),
        optional("str"),
        int64()
    ]));
    assert!(!holds(vec![text(), Type::TypeParam("T".to_string())]));
    assert!(slot_elements(&text(), &classes).is_none());
}

#[test]
fn a_local_used_whole_is_no_slot_and_neither_is_what_moves_into_it() {
    let module = module(
        r#"
def both(flag: bool) -> int64:
    first = ("a", 1)
    second = first
    text, number = second
    third = ("b", 2)
    print(third)
    return number + len(text)

def main():
    print(both(true))
"#,
    );
    let function = module
        .functions
        .iter()
        .find(|function| function.name == "both")
        .expect("`both` lowers");
    let pair = Type::Tuple(vec![Type::named("str"), Type::named("int64")]);
    let candidates = function
        .local_types
        .iter()
        .filter(|local| local.ty == pair)
        .map(|local| (local.name.as_str(), &local.ty))
        .collect::<HashMap<_, _>>();
    let chosen = |candidates| {
        function_slots(function, candidates, |_, index| index == 0, |_| None)
            .0
            .into_iter()
            .collect::<HashSet<_>>()
    };
    let slots = chosen(candidates.clone());
    assert!(
        slots.contains("first") && slots.contains("second"),
        "{slots:?}"
    );
    assert!(!slots.contains("third"), "{slots:?}");
    // Without one end of a move, the other is no slot either.
    let mut one_end = candidates;
    one_end.remove("second");
    assert!(!chosen(one_end).contains("first"));
}

#[test]
fn a_tree_split_builds_no_tuple_around_its_halves() {
    let mir = lower_source_to_mir(SOURCE).expect("the source should lower");
    let object = emit_unoptimized_object(&mir).expect("the source should emit");
    let symbols = object_function_referenced_symbols(&object, "aura_result_aura_fn_split");
    // The runtime still builds a union where the node is shared and keeps its
    // fields in a map, so only the tuple's own calls are gone altogether.
    for callee in ["aura_direct_tuple_new", "aura_direct_tuple_take"] {
        assert!(
            !symbols.iter().any(|symbol| symbol.contains(callee)),
            "`split` calls `{callee}`: {symbols:?}"
        );
    }
    emit_host_object(&mir).expect("the source should emit optimized");
}
