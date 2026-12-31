use std::collections::HashMap;

use super::{direct_enum, names, register};
use crate::lower_source_to_mir;
use crate::mir::{MirClass, MirModule};
use crate::sema::Type;

const SOURCE: &str = r#"
copy class Point:
    x: int64
    y: float64

enum Light:
    Red
    Timed(int64, bool)
    At(Point)

enum Label:
    Name(str)
    Number(int64)

enum Tree:
    Leaf(int64)
    Node(list[Tree])

enum Outer:
    Lit(Light)
    Off

enum Around:
    Named(Label)
    Off

def lookup(key: int64) -> Result[int64, Light]:
    if key < 0:
        return Result.Err(Light.Red)
    return Result.Ok(key)

def named(key: int64) -> Result[str, Light]:
    if key < 0:
        return Result.Err(Light.Timed(key, true))
    return Result.Ok("name")

def step(key: int64) -> Result[int64, Light]:
    found = try lookup(key)
    return Result.Ok(found + 1)

def main() -> None:
    print(Outer.Lit(Light.At(Point(x=1, y=2.0))) == Outer.Off)
    print(Around.Named(Label.Name("a")) == Around.Named(Label.Number(2)))
    match Tree.Node([Tree.Leaf(1)]):
        case Tree.Leaf(value):
            print(value)
        case Tree.Node(children):
            print(children.len())
    match step(4):
        case Result.Ok(value):
            print(value)
        case Result.Err(_):
            print("error")
    match named(-1):
        case Result.Ok(value):
            print(value)
        case Result.Err(_):
            print("error")
"#;

fn lowered() -> MirModule {
    lower_source_to_mir(SOURCE).expect("the source should lower")
}

fn classes(module: &MirModule) -> HashMap<String, MirClass> {
    let mut classes = module
        .classes
        .iter()
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    register(module, &mut classes);
    classes
}

#[test]
fn enums_of_numbers_are_kept_in_words() {
    let module = lowered();
    let classes = classes(&module);
    let result = |ok: &str| {
        Type::Named(
            "Result".to_string(),
            vec![Type::named(ok), Type::named("Light")],
        )
    };
    for ty in [Type::named("Light"), Type::named("Outer"), result("int64")] {
        assert!(direct_enum(&ty, &classes).is_some(), "{ty}");
    }
    // One payload in a box keeps the whole enum in one, at any depth.
    for ty in [
        Type::named("Label"),
        Type::named("Tree"),
        Type::named("Around"),
        result("str"),
    ] {
        assert!(direct_enum(&ty, &classes).is_none(), "{ty}");
    }
    let names = names(&module);
    assert!(
        names.contains("Light") && !names.contains("Label"),
        "{names:?}"
    );
}

#[test]
fn a_viewed_payload_keeps_its_enum_in_a_box() {
    let module = lower_source_to_mir(
        r#"
enum Meter:
    Count(int64)
    Off

def bump(meter: mut Meter) -> None:
    match mut meter:
        case Meter.Count(total):
            total += 1
        case Meter.Off:
            pass

def main() -> None:
    mut meter = Meter.Count(1)
    bump(meter)
    print(meter == Meter.Count(2))
"#,
    )
    .expect("the source should lower");
    let meter = Type::named("Meter");
    assert!(direct_enum(&meter, &classes(&module)).is_some());

    // The same module, with an instruction that names the payload's place.
    let mut viewed = module;
    let bump = viewed
        .functions
        .iter_mut()
        .find(|function| function.name == "bump")
        .expect("bump should exist");
    bump.blocks[0]
        .instructions
        .push(crate::mir::Instruction::Release {
            place: "meter.__variant_payload_Count_0".to_string(),
        });
    assert!(direct_enum(&meter, &classes(&viewed)).is_none());
}

#[test]
fn an_enum_of_numbers_inside_another_enum_is_read_where_it_lies() {
    use crate::native_codegen::tests::{
        emit_unoptimized_object, object_function_referenced_symbols,
    };
    let source = include_str!("../tests/fixtures/run-pass/enums_of_numbers_in_collections.au");
    let module = lower_source_to_mir(source).expect("the fixture should lower");
    let object = emit_unoptimized_object(&module).expect("the fixture should compile");
    // Mach-O symbol names carry a leading underscore.
    let calls = |name: &str, callee: &str| {
        object_function_referenced_symbols(&object, name)
            .iter()
            .any(|symbol| symbol.ends_with(callee))
    };
    // The operator of `Expr.Binary` takes no box, in or out.
    for boxing in ["aura_direct_box_plain", "aura_direct_box_enum"] {
        assert!(!calls("aura_fn_evaluate", boxing), "{boxing}");
        assert!(!calls("aura_fn_code", boxing), "{boxing}");
    }
    // A set keeps values, so its keys are boxed with one copy.
    assert!(calls("aura_fn_set_of", "aura_direct_box_enum"));
    // A loop over a set of numbers reads each without a box.
    assert!(calls("aura_fn_sets", "aura_direct_set_index_scalar"));
    assert!(!calls("aura_fn_sets", "aura_direct_set_index_option"));
}
