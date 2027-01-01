use super::*;
use crate::json_codec;
use crate::json_tape::JsonTape;

fn document(source: &str) -> JsonNode {
    let tape = JsonTape::parse(
        source,
        json_codec::MAX_JSON_DEPTH,
        json_codec::MAX_JSON_VALUE_NODES,
    );
    JsonNode::root(tape.unwrap_or_else(|| panic!("{source} parses into a tape")))
}

/// The integers (without the leading word), floats, texts and value count
/// a document gives, in the order the document's shape names them.
type Read = (Vec<i64>, Vec<f64>, Vec<String>, usize);

fn read(source: &str, shape: &str) -> Option<Read> {
    let mut parts = typed_parts(&document(source), shape)?;
    assert_eq!(parts.ints.pop(), Some(1));
    parts.ints.reverse();
    parts.floats.reverse();
    parts.texts.reverse();
    Some((
        parts.ints,
        parts.floats,
        parts.texts.iter().map(|text| text.to_string()).collect(),
        parts.values.len(),
    ))
}

fn ints(source: &str, shape: &str) -> Option<Vec<i64>> {
    read(source, shape).map(|parts| parts.0)
}

#[test]
fn plain_types_take_only_nodes_that_fit() {
    assert_eq!(ints("true", "b"), Some(vec![1]));
    assert_eq!(ints("false", "b"), Some(vec![0]));
    assert_eq!(ints("0", "b"), None);
    assert_eq!(ints("127", "i -128 127"), Some(vec![127]));
    assert_eq!(ints("128", "i -128 127"), None);
    // The parser reads `1.0` as a whole number.
    assert_eq!(ints("1.0", "i -128 127"), Some(vec![1]));
    assert_eq!(ints("1.5", "i -128 127"), None);
    assert_eq!(read("\"é\"", "s").unwrap().2, ["é"]);
    assert_eq!(read("1", "s"), None);
    assert_eq!(read("[1, {}]", "v").unwrap().3, 1);
}

#[test]
fn floats_take_whole_numbers_that_convert_without_rounding() {
    assert_eq!(read("1.5", "d").unwrap().1, [1.5]);
    assert_eq!(read("0", "d").unwrap().1, [0.0]);
    assert_eq!(
        read("-9007199254740992", "d").unwrap().1,
        [-9007199254740992.0]
    );
    assert_eq!(read("9007199254740993", "d"), None);
    assert_eq!(read("16777217", "f"), None);
    assert_eq!(read("16777216", "f").unwrap().1, [16777216.0]);
    assert_eq!(read("1e300", "f"), None);
    assert_eq!(read("1e300", "d").unwrap().1, [1e300]);
    assert_eq!(read("\"1\"", "d"), None);
}

#[test]
fn containers_give_a_count_and_then_their_items() {
    assert_eq!(ints("[3, 4]", "l 1\ni 0 9"), Some(vec![2, 3, 4]));
    assert_eq!(ints("[3, 40]", "l 1\ni 0 9"), None);
    assert_eq!(
        ints("[[1], [], [2, 3]]", "l 1\nl 2\ni 0 9"),
        Some(vec![3, 1, 1, 0, 2, 2, 3])
    );
    assert_eq!(ints("{}", "l 1\ni 0 9"), None);
    let (counts, _, keys, _) = read(r#"{"a": 1, "b": 2}"#, "m 1\ni 0 9").unwrap();
    assert_eq!(
        (counts, keys),
        (vec![2, 1, 2], vec!["a".into(), "b".into()])
    );
    assert_eq!(ints(r#"{"a": -1}"#, "m 1\ni 0 9"), None);
    assert_eq!(ints("[]", "m 1\ni 0 9"), None);
    assert_eq!(ints("[7, true]", "t 1 2\ni 0 9\nb"), Some(vec![7, 1]));
    assert_eq!(ints("[7]", "t 1 2\ni 0 9\nb"), None);
    assert_eq!(ints("[7, 8]", "t 1 2\ni 0 9\nb"), None);
    assert_eq!(ints("7", "t 1\ni 0 9"), None);
}

#[test]
fn unions_name_the_member_that_fits() {
    assert_eq!(ints("null", "o 1\ni 0 9"), Some(vec![0]));
    assert_eq!(ints("5", "o 1\ni 0 9"), Some(vec![1, 5]));
    assert_eq!(ints("50", "o 1\ni 0 9"), None);
    let shape = "u 1 2 3 4 5 n\nb\ni 0 9\ns\nl 2\nm 2";
    assert_eq!(ints("true", shape), Some(vec![0, 1]));
    assert_eq!(ints("4", shape), Some(vec![1, 4]));
    assert_eq!(ints("\"x\"", shape), Some(vec![2]));
    assert_eq!(ints("[4]", shape), Some(vec![3, 1, 4]));
    assert_eq!(ints("{}", shape), Some(vec![4, 0]));
    assert_eq!(ints("null", shape), Some(vec![5]));
    assert_eq!(ints("1.5", shape), None);
    // A whole number is a float member's when no member is an integer.
    let (member, floats, ..) = read("4", "u 1 2\ns\nd").unwrap();
    assert_eq!((member, floats), (vec![1], vec![4.0]));
    assert_eq!(read("4", "u 1 2\ns\nb"), None);
    assert_eq!(read("null", "u 1 2\ns\nd"), None);
    // Members of these kinds are never tried by their tag.
    assert_eq!(read("1", "u 1 2 3\nv\no 3\nu 1 2"), None);
}

#[test]
fn class_fields_come_in_declared_order() {
    let shape = "c a 1 r b 2 d\ni 0 9\ns";
    assert_eq!(ints(r#"{"b": "x", "a": 1}"#, shape), Some(vec![1, 1]));
    assert_eq!(ints(r#"{"a": 1}"#, shape), Some(vec![1, 0]));
    assert_eq!(ints(r#"{"b": "x"}"#, shape), None);
    assert_eq!(ints(r#"{"a": 1, "c": 1}"#, shape), None);
    assert_eq!(ints(r#"{"a": 1, "b": "x", "c": 1}"#, shape), None);
    assert_eq!(ints(r#"{"a": "x"}"#, shape), None);
    assert_eq!(ints("[1]", shape), None);
}

#[test]
fn a_class_may_have_more_fields_than_fit_on_the_stack() {
    let names = (0..20).map(|field| format!("f{field}"));
    let shape = names
        .clone()
        .map(|name| format!(" {name} 1 r"))
        .collect::<String>();
    let entries = names
        .rev()
        .enumerate()
        .map(|(at, name)| format!("\"{name}\": {at}"))
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        ints(&format!("{{{entries}}}"), &format!("c{shape}\ni 0 99")),
        Some((0..20).rev().collect())
    );
}

#[test]
fn enums_are_read_by_name_or_by_their_type_entry() {
    assert_eq!(ints("\"Low\"", "w High Low"), Some(vec![1]));
    assert_eq!(ints("\"Mid\"", "w High Low"), None);
    assert_eq!(ints("1", "w High Low"), None);
    let shape = "e | Dot | Box w 1 h 1\ni 0 9";
    assert_eq!(ints(r#"{"type": "Dot"}"#, shape), Some(vec![0]));
    assert_eq!(
        ints(r#"{"h": 2, "type": "Box", "w": 1}"#, shape),
        Some(vec![1, 1, 2])
    );
    assert_eq!(ints(r#"{"type": "Dot", "w": 1}"#, shape), None);
    assert_eq!(ints(r#"{"type": "Ring"}"#, shape), None);
    assert_eq!(ints(r#"{"type": 1}"#, shape), None);
    assert_eq!(ints(r#"{"w": 1}"#, shape), None);
    assert_eq!(ints("[]", shape), None);
    // An enum with and one without payloads fit a union by their JSON kind.
    let either = "u 1 2\nw High Low\ne | Dot";
    assert_eq!(ints("\"High\"", either), Some(vec![0, 0]));
    assert_eq!(ints(r#"{"type": "Dot"}"#, either), Some(vec![1, 0]));
}

#[test]
fn a_malformed_shape_reads_nothing() {
    for shape in [
        "",
        "x",
        "b 1",
        "i 1",
        "i a 2",
        "i 1 b",
        "l",
        "l x",
        "l 1",
        "m 1",
        "o 1",
        "t 1",
        "t x",
        "u 1",
        "u x",
        "u x n",
        "c a",
        "c a x r",
        "c a 1 r",
        "e",
        "e | A b",
        "e | A b x",
        "e | A b 1",
        "e | | A",
    ] {
        assert_eq!(read("1", shape), None, "{shape}");
    }
}

#[test]
fn a_thread_keeps_the_shapes_it_used_last() {
    for high in 0..KEPT_SHAPES as i64 + 4 {
        assert_eq!(ints("0", &format!("i 0 {high}")), Some(vec![0]));
        assert_eq!(ints("0", "i 0 0"), Some(vec![0]));
    }
    SHAPES.with_borrow(|kept| {
        assert_eq!(kept.len(), KEPT_SHAPES);
        assert_eq!(&*kept[0].0, "i 0 0");
        assert!(!kept.iter().any(|(text, _)| **text == *"i 0 1"));
    });
}

fn lengths(value: &Value) -> Vec<usize> {
    let Value::Tuple(parts) = value else {
        panic!("the parts are a tuple");
    };
    parts
        .elements
        .iter()
        .map(|part| match part {
            Value::Vec(part) => part.elements.len(),
            other => panic!("{other:?} is a list"),
        })
        .collect()
}

#[test]
fn the_host_call_gives_four_lists_and_checks_its_arguments() {
    let shape = |text: &str| Value::String(Text::from(text));
    let value = {
        let array = document(r#"[[1, 2.5, "x", null]]"#);
        array.value_at(array.index() + 1)
    };
    let fits = typed_parts_value(&value, &shape("t 1 2 3 4\ni 0 9\nd\ns\nv")).unwrap();
    assert_eq!(lengths(&fits), [2, 1, 1, 1]);
    let differs = typed_parts_value(&value, &shape("b")).unwrap();
    assert_eq!(lengths(&differs), [0, 0, 0, 0]);
    // A document held as a tree of values is left to the other decoder.
    let tree = Value::EnumVariant(EnumVariantValue {
        enum_name: "json.Value".into(),
        variant_name: "Null".into(),
        payloads: VariantPayloads::default(),
    });
    assert_eq!(
        lengths(&typed_parts_value(&tree, &shape("v")).unwrap()),
        [0; 4]
    );
    let error = typed_parts_value(&Value::Unit, &shape("v")).unwrap_err();
    assert_eq!(error.code, "AU4001");
    assert!(typed_parts_value(&value, &Value::Unit).is_err());
}
