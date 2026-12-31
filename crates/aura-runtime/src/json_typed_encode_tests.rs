use std::collections::BTreeMap;
use std::sync::Arc;

use aura_core::types::Type;

use super::*;
use crate::integer::IntegerValue;
use crate::json_codec;
use crate::json_tape::JsonTape;
use crate::runtime_value::{
    json_dumps_runtime, optional_absent, InstanceFields, MapValue, SharedType, TupleValue, VecValue,
};

fn int(number: i64) -> Value {
    Value::Int(IntegerValue::from_i64(number))
}

fn list(elements: Vec<Value>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named("json.Value"),
        elements: elements.into_iter().collect(),
        str_view: Default::default(),
    })
}

fn dict(entries: Vec<(Value, Value)>) -> Value {
    Value::Map(MapValue {
        key_type: SharedType::named("str"),
        value_type: SharedType::named("json.Value"),
        entries: entries.into_iter().collect(),
    })
}

fn variant(enum_name: &str, name: &str, payloads: Vec<Value>) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: enum_name.into(),
        variant_name: name.into(),
        payloads: VariantPayloads::Values(payloads),
    })
}

fn json(name: &str, payloads: Vec<Value>) -> Value {
    variant("json.Value", name, payloads)
}

fn instance(fields: Vec<(&str, Value)>) -> Value {
    let fields = fields
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect::<BTreeMap<_, _>>();
    Value::Instance(InstanceValue {
        class_name: "Thing".into(),
        fields: InstanceFields::Map(fields),
    })
}

fn parsed(source: &str) -> JsonNode {
    let tape = JsonTape::parse(
        source,
        json_codec::MAX_JSON_DEPTH,
        json_codec::MAX_JSON_VALUE_NODES,
    );
    JsonNode::root(tape.unwrap_or_else(|| panic!("{source} parses into a tape")))
}

/// The text of the document `value` gives, or `None` when it gives none.
fn text(value: &Value, shape: &str) -> Option<String> {
    let document = encoded(value, shape)?.into_value();
    Some(json_dumps_runtime(&document, None).unwrap_or_else(|error| panic!("{error:?}")))
}

fn member(index: usize, payload: Value) -> Value {
    let union_type = Arc::new(Type::named("int64 | str | None"));
    crate::runtime_value::shared_union_value(union_type, index, payload)
}

#[test]
fn plain_values_are_written_as_they_are() {
    assert_eq!(text(&Value::Bool(true), "b").unwrap(), "true");
    assert_eq!(text(&int(-5), "i -128 127").unwrap(), "-5");
    assert_eq!(text(&Value::Float(-0.0), "d").unwrap(), "-0.0");
    assert_eq!(
        text(&Value::Float(0.1), "f").unwrap(),
        "0.10000000149011612"
    );
    assert_eq!(text(&Value::string("é\n"), "s").unwrap(), "\"é\\n\"");
    // A float without a JSON number, and a value of another type.
    assert_eq!(text(&Value::Float(f64::NAN), "d"), None);
    assert_eq!(text(&Value::Float(f64::INFINITY), "f"), None);
    assert_eq!(text(&Value::Unit, "b"), None);
    // A shape no line describes.
    assert_eq!(text(&Value::Unit, "?"), None);
}

#[test]
fn containers_keep_their_order() {
    assert_eq!(
        text(&list(vec![int(3), int(1)]), "l 1\ni 0 9").unwrap(),
        "[3,1]"
    );
    assert_eq!(text(&list(vec![Value::Unit]), "l 1\ni 0 9"), None);
    let counts = dict(vec![
        (Value::string("b"), int(1)),
        (Value::string("a"), int(2)),
    ]);
    let document = encoded(&counts, "m 1\ni 0 9").unwrap();
    assert_eq!(document.str_at_index(1), Some("b"));
    assert_eq!(text(&counts, "m 1\ni 0 9").unwrap(), r#"{"a":2,"b":1}"#);
    assert_eq!(text(&dict(vec![(int(1), int(1))]), "m 1\ni 0 9"), None);
    let pair = Value::Tuple(TupleValue {
        element_types: vec![Type::named("int64"), Type::named("str")].into(),
        elements: vec![int(4), Value::string("x")],
    });
    assert_eq!(text(&pair, "t 1 2\ni 0 9\ns").unwrap(), "[4,\"x\"]");
    assert_eq!(text(&pair, "t 1\ni 0 9"), None);
}

#[test]
fn unions_are_written_as_the_member_they_hold() {
    let optional = "o 1\ni 0 9";
    let absent = optional_absent(Type::named("int64"));
    assert_eq!(text(&member(0, int(7)), optional).unwrap(), "7");
    assert_eq!(text(&absent, optional).unwrap(), "null");
    let either = "u 1 2 n\ni 0 9\ns";
    assert_eq!(
        text(&member(1, Value::string("x")), either).unwrap(),
        "\"x\""
    );
    assert_eq!(text(&member(2, Value::Unit), either).unwrap(), "null");
    assert_eq!(text(&member(2, Value::Unit), "u 1 2\ni 0 9\ns"), None);
    assert_eq!(text(&member(0, Value::Bool(true)), either), None);
    // Two enums may share a variant's name, so neither is chosen.
    let level = variant("Level", "Low", Vec::new());
    assert_eq!(text(&member(0, level), "u 1 2\nw Low\ne | Low"), None);
}

#[test]
fn classes_and_enums_are_written_by_name() {
    let point = instance(vec![("x", int(1)), ("y", Value::Bool(false))]);
    let shape = "c y 1 r x 2 d\nb\ni 0 9";
    let document = encoded(&point, shape).unwrap();
    assert_eq!(document.str_at_index(1), Some("y"));
    assert_eq!(text(&point, shape).unwrap(), r#"{"x":1,"y":false}"#);
    // A field that was moved out.
    assert_eq!(text(&instance(vec![("x", int(1))]), shape), None);

    let low = variant("Level", "Low", Vec::new());
    assert_eq!(text(&low, "w High Low").unwrap(), "\"Low\"");
    assert_eq!(text(&low, "w High"), None);
    let moved = variant("Event", "Moved", vec![int(2)]);
    let events = "e | Started | Moved by 1\ni 0 9";
    assert_eq!(text(&moved, events).unwrap(), r#"{"by":2,"type":"Moved"}"#);
    assert_eq!(text(&low, events), None);
    assert_eq!(text(&variant("Event", "Moved", Vec::new()), events), None);
}

#[test]
fn a_json_value_is_copied_from_a_tape_or_a_tree() {
    let outer = parsed(r#"["skipped", {"k": [1, "é", {"d": 1.5}], "z": null}, true]"#);
    let inner = outer.value_at(outer.index() + 2);
    let both = list(vec![inner.clone(), inner]);
    assert_eq!(
        text(&both, "l 1\nv").unwrap(),
        r#"[{"k":[1,"é",{"d":1.5}],"z":null},{"k":[1,"é",{"d":1.5}],"z":null}]"#
    );
    let tree = json(
        "Object",
        vec![dict(vec![
            (Value::string("n"), json("Null", Vec::new())),
            (Value::string("b"), json("Bool", vec![Value::Bool(true)])),
            (
                Value::string("a"),
                json(
                    "Array",
                    vec![list(vec![
                        json("Int", vec![int(3)]),
                        json("Float", vec![Value::Float(0.5)]),
                        json("String", vec![Value::string("s")]),
                    ])],
                ),
            ),
        ])],
    );
    assert_eq!(
        text(&tree, "v").unwrap(),
        r#"{"a":[3,0.5,"s"],"b":true,"n":null}"#
    );
    assert_eq!(
        text(&json("Float", vec![Value::Float(f64::NAN)]), "v"),
        None
    );
    assert_eq!(
        text(
            &json("Object", vec![dict(vec![(int(1), Value::Unit)])]),
            "v"
        ),
        None
    );
    assert_eq!(text(&Value::Unit, "v"), None);
}

#[test]
fn a_value_nested_too_deeply_gives_no_document() {
    let nested = |depth: usize| (0..depth).fold(list(Vec::new()), |inner, _| list(vec![inner]));
    let tree = |depth: usize| {
        (0..depth).fold(json("Null", Vec::new()), |inner, _| {
            json("Array", vec![list(vec![inner])])
        })
    };
    assert!(text(&nested(MAX_DEPTH), "l 0").is_some());
    assert_eq!(text(&nested(MAX_DEPTH + 1), "l 0"), None);
    assert!(text(&tree(MAX_DEPTH), "v").is_some());
    assert_eq!(text(&tree(MAX_DEPTH + 1), "v"), None);
    // The builder starts over after a document it did not finish.
    assert_eq!(text(&int(1), "i 0 9").unwrap(), "1");
}

#[test]
fn the_host_call_gives_an_optional_document_and_checks_its_shape() {
    let shape = Value::string("i 0 9");
    let present = encoded_value(&int(1), &shape).unwrap();
    let Value::Union(present) = &present else {
        panic!("an optional is a union");
    };
    assert!(matches!(&*present.payload, Value::EnumVariant(_)));
    let absent = encoded_value(&Value::Unit, &shape).unwrap();
    assert_eq!(absent, optional_absent(Type::named("json.Value")));
    assert_eq!(encoded_value(&int(1), &int(1)).unwrap_err().code, "AU4001");
}
