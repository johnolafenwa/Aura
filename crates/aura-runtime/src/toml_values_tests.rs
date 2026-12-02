use super::toml_values::{host_dumps, host_parse};
use crate::runtime_value::{EnumVariantValue, MapValue, RuntimeName, SharedType, Value, VecValue};
use aura_core::types::Type;

fn variant(value: &Value) -> (&str, &Value) {
    let Value::EnumVariant(value) = value else {
        panic!("expected an enum variant, got {value:?}");
    };
    (&value.variant_name, value.payloads.borrowed(0).unwrap())
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    let Value::Map(value) = value else {
        panic!("expected a table, got {value:?}");
    };
    value.entries.value_of_str(name).unwrap()
}

#[test]
fn round_trip_preserves_all_toml_types() {
    let source = r#"
name = "pico"
enabled = true
minimum = -9223372036854775808
float = -0.0
special = inf
date = 2026-12-02
time = 08:30:00.125
local = 2026-12-02T08:30:00
offset = 2026-12-02T08:30:00+02:00
mixed = [1, "two", false]

[[boards]]
name = "arm"
"#;
    let parsed = host_parse(vec![Value::string(source)], None).unwrap();
    let ("Ok", document) = variant(&parsed) else {
        panic!("expected a TOML document, got {parsed:?}");
    };
    for (key, expected) in [
        ("name", "String"),
        ("enabled", "Bool"),
        ("minimum", "Int"),
        ("float", "Float"),
        ("special", "Float"),
        ("date", "Date"),
        ("time", "Time"),
        ("local", "LocalDateTime"),
        ("offset", "OffsetDateTime"),
        ("mixed", "Array"),
        ("boards", "Array"),
    ] {
        assert_eq!(variant(field(document, key)).0, expected, "{key}");
    }
    let output = host_dumps(vec![document.clone()], None).unwrap();
    let ("Ok", Value::String(output)) = variant(&output) else {
        panic!("expected serialized TOML, got {output:?}");
    };
    let actual = toml::from_str::<toml::Table>(output).unwrap();
    let expected = toml::from_str::<toml::Table>(source).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(
        actual.get("float").unwrap().as_float().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
}

#[test]
fn parse_errors_are_returned_as_values() {
    let parsed = host_parse(vec![Value::string("a = [\r\n")], None).unwrap();
    let ("Err", Value::String(error)) = variant(&parsed) else {
        panic!("expected a parse error, got {parsed:?}");
    };
    assert!(error.contains("line"), "{error}");
}

fn toml_value(name: &'static str, value: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("toml.Value"),
        variant_name: RuntimeName::from_static(name),
        payloads: vec![value].into(),
    })
}

fn document(value: Value) -> Value {
    Value::Map(MapValue {
        key_type: SharedType::named("str"),
        value_type: SharedType::named("toml.Value"),
        entries: vec![(Value::string("entry"), value)].into(),
    })
}

#[test]
fn invalid_date_tags_and_values_are_rejected() {
    for text in ["2026-02-30", "2026-12-02T08:00:00", "abc"] {
        let value = document(toml_value("Date", Value::string(text)));
        let dumped = host_dumps(vec![value], None).unwrap();
        let ("Err", Value::String(error)) = variant(&dumped) else {
            panic!("expected a date error, got {dumped:?}");
        };
        assert!(error.contains("Date"), "{error}");
    }
}

#[test]
fn excessive_nesting_is_rejected_before_serializing() {
    let mut value = toml_value("Bool", Value::Bool(true));
    for _ in 0..128 {
        value = toml_value(
            "Array",
            Value::Vec(VecValue::new(Type::named("toml.Value"), vec![value].into())),
        );
    }
    let dumped = host_dumps(vec![document(value)], None).unwrap();
    let ("Err", Value::String(error)) = variant(&dumped) else {
        panic!("expected a nesting error, got {dumped:?}");
    };
    assert!(error.contains("nesting"), "{error}");
}

#[test]
fn malformed_host_arguments_are_diagnostics() {
    assert!(host_parse(vec![], None).is_err());
    assert!(host_parse(vec![Value::Bool(true)], None).is_err());
    assert!(host_dumps(vec![], None).is_err());
    assert!(host_dumps(vec![Value::Bool(true)], None).is_err());
    assert!(host_dumps(vec![document(Value::Bool(true))], None).is_err());
    assert!(
        host_dumps(
            vec![document(toml_value("Table", Value::string("not a table")))],
            None,
        )
        .is_err()
    );
}
