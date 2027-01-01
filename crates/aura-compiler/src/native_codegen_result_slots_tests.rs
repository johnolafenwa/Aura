use std::collections::HashMap;

use crate::lower_source_to_mir;
use crate::mir::{MirModule, MirOwnership};
use crate::sema::Type;

use super::super::{types, validated_for_emission, DirectType, MirClass, ScalarKind};
use super::{called_function, plan, slot_parts, twin_results, ResultSlotPlan};

const SOURCE: &str = r#"
enum Fault:
    Missing(name: str)
    Plain

def scalar(value: int64) -> Result[int64, int64]:
    if value < 0:
        return Result.Err(-value)
    return Result.Ok(value * 2)

def nothing(value: int64) -> Result[None, Fault]:
    if value == 7:
        return Result.Err(Fault.Plain)
    return Result.Ok(None)

def halves(value: float64) -> Result[float64, str]:
    if value < 0.0:
        return Result.Err("negative")
    return Result.Ok(value / 2.0)

def chain(value: int64) -> Result[int64, int64]:
    doubled = try scalar(value)
    return Result.Ok(doubled + 1)

def stored(values: list[Result[int64, int64]], index: int64) -> Result[int64, int64]:
    return values[index]

def printed(value: int64) -> Result[int64, int64]:
    if value == 0:
        return Result.Err(1)
    return Result.Ok(value)

def matched(value: int64) -> int64:
    match scalar(value):
        case Result.Ok(found):
            return found
        case Result.Err(code):
            return code

def unwrapped(value: int64) -> int64:
    match chain(value):
        case Result.Ok(found):
            return found
        case Result.Err(code):
            return -code

def looked(values: list[Result[int64, int64]]) -> int64:
    match stored(values, 0):
        case Result.Ok(found):
            return found
        case Result.Err(code):
            return code

def kept(value: int64) -> list[Result[int64, int64]]:
    return [scalar(value)]

def shown(value: int64) -> str:
    return f"{nothing(value)}"

def called(make: def(value: int64) -> Result[int64, int64], value: int64) -> int64:
    match make(value):
        case Result.Ok(found):
            return found
        case Result.Err(code):
            return code

def main():
    print(matched(1))
    print(unwrapped(2))
    print(looked([scalar(3)]))
    print(kept(4))
    print(shown(5))
    print(called(scalar, 6))
    print(printed(7))
    match halves(8.0):
        case Result.Ok(half):
            print(half)
        case Result.Err(message):
            print(message)
"#;

fn module() -> MirModule {
    let mir = lower_source_to_mir(SOURCE).expect("the source should lower");
    validated_for_emission(&mir).expect("the source should validate")
}

fn classes(module: &MirModule) -> HashMap<String, MirClass> {
    module
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect()
}

fn planned(module: &MirModule) -> ResultSlotPlan {
    let locals = crate::mir::ownership::explicit_locals(module);
    plan(module, &classes(module), &locals)
}

fn slots(plan: &ResultSlotPlan, function: &str) -> usize {
    plan.slots.get(function).map_or(0, Vec::len)
}

#[test]
fn a_function_whose_callers_match_or_unwrap_its_result_gets_a_twin() {
    let plan = planned(&module());
    let mut twins = plan.twins.iter().map(String::as_str).collect::<Vec<_>>();
    twins.sort_unstable();
    assert_eq!(twins, ["chain", "halves", "scalar"]);
    for function in ["scalar", "halves", "chain", "matched", "unwrapped", "main"] {
        assert!(slots(&plan, function) > 0, "`{function}` keeps a slot");
    }
}

#[test]
fn a_result_that_escapes_stays_a_box() {
    let plan = planned(&module());
    // `stored` returns a box it read; `printed` and `nothing` are entered
    // only where the result escapes.
    for function in ["stored", "printed", "nothing"] {
        assert!(!plan.twins.contains(function), "`{function}` has no twin");
    }
    // A result that goes into a list, a format, or comes from a callable
    // is no slot.
    for function in ["kept", "shown", "called", "stored"] {
        assert_eq!(slots(&plan, function), 0, "`{function}` keeps no slot");
    }
    // The caller of a function without a twin still keeps the result in a
    // slot: it unboxes the result.
    assert_eq!(slots(&plan, "looked"), 1);
}

#[test]
fn a_module_that_states_no_ownership_has_no_slots() {
    let mut module = module();
    module.ownership = MirOwnership::Implicit;
    let plan = planned(&module);
    assert!(plan.slots.is_empty() && plan.twins.is_empty());
}

fn named(name: &str) -> Type {
    Type::Named(name.to_string(), Vec::new())
}

fn result(ok: Type, err: Type) -> Type {
    Type::Named("Result".to_string(), vec![ok, err])
}

#[test]
fn a_slot_holds_scalars_and_single_boxes_only() {
    let classes = HashMap::new();
    let int64 = || named("int64");
    assert!(slot_parts(&result(int64(), named("str")), &classes).is_some());
    assert!(slot_parts(&result(Type::Unit, named("float64")), &classes).is_some());
    // An optional payload keeps the union's tag and payload words.
    let union = crate::sema::optional_type(int64());
    let (ok, _) = slot_parts(&result(union, named("str")), &classes).expect("a slot holds it");
    assert_eq!(
        twin_results(&ok, &DirectType::Scalar(ScalarKind::Unit)).len(),
        3
    );
    let text = crate::sema::optional_type(named("str"));
    assert!(slot_parts(&result(text, named("str")), &classes).is_some());
    // A callable member is not held.
    let callable = Type::Function {
        params: vec![crate::sema::FunctionParamContract {
            keyword_only: false,
            name: String::new(),
            ty: int64(),
            passing: crate::ast::ReceiverKind::Value,
            has_default: false,
        }],
        return_type: Box::new(int64()),
    };
    let union = crate::sema::optional_type(callable);
    assert!(slot_parts(&result(union, named("str")), &classes).is_none());
    assert!(slot_parts(&result(int64(), Type::TypeParam("T".to_string())), &classes).is_none());
    assert!(slot_parts(&int64(), &classes).is_none());
    assert!(slot_parts(&Type::Unit, &classes).is_none());
    assert!(slot_parts(
        &Type::Named("Lookup".to_string(), vec![named("str")]),
        &classes
    )
    .is_none());
    assert!(slot_parts(
        &Type::Named("Other".to_string(), vec![int64(), int64()]),
        &classes
    )
    .is_none());
}

#[test]
fn a_twin_returns_the_tag_and_the_payload_words() {
    let classes = HashMap::new();
    let words = |ok: Type, err: Type| {
        let (ok, err) = slot_parts(&result(ok, err), &classes).expect("a slot holds the result");
        twin_results(&ok, &err)
    };
    // Two payloads of one 64-bit word share it.
    assert_eq!(
        words(named("int64"), named("int64")),
        [types::I64, types::I64]
    );
    assert_eq!(
        words(named("int64"), named("str")),
        [types::I64, types::I64]
    );
    // `None` takes no word.
    assert_eq!(words(Type::Unit, named("str")), [types::I64, types::I64]);
    assert_eq!(words(Type::Unit, Type::Unit), [types::I64]);
    assert_eq!(
        words(named("float64"), named("int64")),
        [types::I64, types::F64, types::I64]
    );
}

#[test]
fn only_a_call_that_names_a_function_runs_a_known_function() {
    use crate::mir::{CallTarget, Operand, Rvalue};
    let call = Rvalue::Call {
        callee: CallTarget::Name("scalar".to_string()),
        args: Vec::new(),
        type_args: Default::default(),
    };
    assert_eq!(called_function(&call), Some("scalar"));
    assert_eq!(called_function(&Rvalue::Use(Operand::Unit)), None);
}

const PLAIN: &str = r#"
enum Error:
    Invalid(message: str)

copy class Stamp:
    seconds: int64
    offset: int64

    def shifted(self, minutes: int64) -> Result[Stamp, Error]:
        if minutes > 1439:
            return Result.Err(Error.Invalid(message="far"))
        return Result.Ok(Stamp(seconds=self.seconds, offset=minutes))

copy class Window:
    start: Stamp
    end: Stamp

class Labelled:
    label: int64 | None

def checked(seconds: int64, offset: int64) -> Result[Stamp, Error]:
    if seconds < 0:
        return Result.Err(Error.Invalid(message="early"))
    return Result.Ok(Stamp(seconds=seconds, offset=offset))

def from_unix(seconds: int64) -> Result[Stamp, Error]:
    if seconds > 1000000:
        return Result.Err(Error.Invalid(message="late"))
    return checked(seconds, 0)

def span(seconds: int64) -> Result[Window, Error]:
    start = try from_unix(seconds)
    return Result.Ok(Window(start=start, end=try start.shifted(5)))

def run(n: int64) -> Result[int64, Error]:
    mut total = 0
    for i in range(n):
        start = try (try from_unix(i)).shifted(i % 7)
        found = try span(i)
        total += start.seconds + start.offset + found.end.offset
    return Result.Ok(total)

def main():
    match run(10):
        case Result.Ok(total):
            print(total)
        case Result.Err(Error.Invalid(message)):
            print(message)
"#;

#[test]
fn a_result_of_a_plain_class_travels_as_the_class_words() {
    let mir = lower_source_to_mir(PLAIN).expect("the source should lower");
    let module = validated_for_emission(&mir).expect("the source should validate");
    let plan = planned(&module);
    let mut twins = plan.twins.iter().map(String::as_str).collect::<Vec<_>>();
    twins.sort_unstable();
    assert_eq!(
        twins,
        ["Stamp.shifted", "checked", "from_unix", "run", "span"]
    );
    let classes = classes(&module);
    // A class of numbers, or of such classes, is its words.
    let (ok, err) =
        slot_parts(&result(named("Stamp"), named("str")), &classes).expect("a slot holds it");
    assert_eq!(twin_results(&ok, &err).len(), 4);
    let (ok, err) =
        slot_parts(&result(named("Window"), named("str")), &classes).expect("a slot holds it");
    assert_eq!(twin_results(&ok, &err).len(), 6);
    // A class with a union field keeps the union's words, which a slot
    // does not take apart.
    assert!(matches!(
        super::super::direct_type(&named("Labelled"), &classes),
        Some(DirectType::PlainClass(_))
    ));
    assert!(slot_parts(&result(named("Labelled"), named("str")), &classes).is_none());
}

const LOOKUPS: &str = r#"
copy class Point:
    x: int64
    y: float64

def found(values: list[Point], index: int64) -> Lookup[Point]:
    if index == 9:
        return Lookup.Missing
    return values.get(index)

def named(values: list[str], index: int64) -> Lookup[str]:
    return values.get(index)

def kept(values: list[Point]) -> list[Lookup[Point]]:
    return [found(values, 1)]

def x_of(values: list[Point], index: int64) -> int64:
    match found(values, index):
        case Lookup.Found(point):
            return point.x
        case Lookup.Missing:
            return -1

def number(values: list[int64]) -> int64:
    match values.get(0):
        case Lookup.Found(value) if value > 3:
            return value
        case _:
            return 0

def length(values: list[str]) -> int64:
    match named(values, 0):
        case Lookup.Found(value):
            return value.len()
        case Lookup.Missing:
            return 0

def main():
    points = [Point(x=1, y=2.0)]
    print(x_of(points, 0))
    print(kept(points).len())
    print(number([4]))
    print(length(["a"]))
"#;

#[test]
fn a_lookup_of_numbers_is_kept_as_words() {
    let mir = lower_source_to_mir(LOOKUPS).expect("the source should lower");
    let module = validated_for_emission(&mir).expect("the source should validate");
    let plan = planned(&module);
    assert!(plan.twins.contains("found"));
    for function in ["found", "x_of", "number"] {
        assert!(slots(&plan, function) > 0, "`{function}` keeps a slot");
    }
    // A `Lookup` of a box is a lookup slot's, and one in a list is a box.
    assert!(!plan.twins.contains("named"));
    for function in ["named", "length", "kept"] {
        assert_eq!(slots(&plan, function), 0, "`{function}` keeps no slot");
    }
}

#[test]
fn a_lookup_travels_as_its_tag_and_its_payload() {
    let none = HashMap::new();
    let lookup = |payload| Type::Named("Lookup".to_string(), vec![payload]);
    let (found, missing) = slot_parts(&lookup(Type::named("float64")), &none).expect("words");
    assert_eq!(found, DirectType::Scalar(ScalarKind::Float64));
    assert_eq!(missing, DirectType::Scalar(ScalarKind::Unit));
    assert_eq!(twin_results(&found, &missing), [types::I64, types::F64]);
    for boxed in [Type::named("str"), Type::Unit, Type::TypeParam("T".into())] {
        assert!(slot_parts(&lookup(boxed), &none).is_none());
    }
}
