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
fn nesting_is_limited_and_values_at_the_limit_round_trip() {
    let mut value = toml_value("Bool", Value::Bool(true));
    for _ in 0..79 {
        value = toml_value(
            "Array",
            Value::Vec(VecValue::new(Type::named("toml.Value"), vec![value].into())),
        );
    }
    let dumped = host_dumps(vec![document(value.clone())], None).unwrap();
    let ("Ok", output) = variant(&dumped) else {
        panic!("expected a serialized document, got {dumped:?}");
    };
    let reparsed = host_parse(vec![output.clone()], None).unwrap();
    assert_eq!(variant(&reparsed).0, "Ok");

    value = toml_value(
        "Array",
        Value::Vec(VecValue::new(Type::named("toml.Value"), vec![value].into())),
    );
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
    assert!(host_dumps(
        vec![document(toml_value("Table", Value::string("not a table")))],
        None,
    )
    .is_err());
}

#[test]
fn quoted_table_keys_have_no_reserved_date_spelling() {
    let source = concat!(
        "[settings]\r\n",
        "\"$__toml_private_datetime\" = \"text\"\r\n",
        "\"win.path\" = 'C:\\Aura'\r\n",
    );
    let parsed = host_parse(vec![Value::string(source)], None).unwrap();
    let ("Ok", document) = variant(&parsed) else {
        panic!("expected a TOML document, got {parsed:?}");
    };
    let ("Table", settings) = variant(field(document, "settings")) else {
        panic!("expected settings to be a table");
    };
    for (key, expected) in [
        ("$__toml_private_datetime", "text"),
        ("win.path", "C:\\Aura"),
    ] {
        let ("String", Value::String(text)) = variant(field(settings, key)) else {
            panic!("expected a string for {key}");
        };
        assert_eq!(&**text, expected);
    }
    let dumped = host_dumps(vec![document.clone()], None).unwrap();
    let ("Ok", Value::String(dumped)) = variant(&dumped) else {
        panic!("expected serialized TOML, got {dumped:?}");
    };
    let reparsed = host_parse(vec![Value::string(dumped.clone())], None).unwrap();
    assert_eq!(reparsed, parsed);
}

#[test]
fn legacy_string_map_keeps_its_flat_string_contract() {
    use crate::runtime_value::evaluate_host_builtin;

    let flat = evaluate_host_builtin(
        "toml::parse_string_map",
        vec![Value::string("name = \"aura\"")],
    )
    .unwrap();
    let ("Ok", value) = variant(&flat) else {
        panic!("expected the legacy string map");
    };
    assert_eq!(field(value, "name"), &Value::string("aura"));
    let typed =
        evaluate_host_builtin("toml::parse_string_map", vec![Value::string("count = 1")]).unwrap();
    assert_eq!(variant(&typed).0, "Err");
}

#[test]
fn parse_checks_combined_nesting_in_table_paths_and_arrays() {
    let source = format!(
        "[{}leaf]\na = {}true{}",
        "part.".repeat(50),
        "[".repeat(40),
        "]".repeat(40),
    );
    let parsed = host_parse(vec![Value::string(source)], None).unwrap();
    let ("Err", Value::String(error)) = variant(&parsed) else {
        panic!("expected a nesting error, got {parsed:?}");
    };
    assert!(error.contains("nesting"), "{error}");
}

#[test]
fn dumps_rejects_bad_nested_value_metadata() {
    use crate::integer::IntegerValue;

    let array = Value::Vec(VecValue::new(
        Type::named("str"),
        vec![Value::string("not a toml.Value")].into(),
    ));
    let wrong_variant = Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("json.Value"),
        variant_name: RuntimeName::from_static("Bool"),
        payloads: vec![Value::Bool(true)].into(),
    });
    let missing_payload = Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static("toml.Value"),
        variant_name: RuntimeName::from_static("Bool"),
        payloads: Vec::new().into(),
    });
    for bad in [
        toml_value("Array", array),
        toml_value("Int", Value::Int(IntegerValue::from_literal(u128::MAX))),
        wrong_variant,
        missing_payload,
    ] {
        assert!(host_dumps(vec![document(bad)], None).is_err());
    }
    let invalid_metadata = Value::Map(MapValue {
        key_type: SharedType::named("bool"),
        value_type: SharedType::named("toml.Value"),
        entries: Vec::new().into(),
    });
    assert!(host_dumps(vec![invalid_metadata], None).is_err());
    let wrong_key = Value::Map(MapValue {
        key_type: SharedType::named("str"),
        value_type: SharedType::named("toml.Value"),
        entries: vec![(Value::Bool(true), toml_value("Bool", Value::Bool(true)))].into(),
    });
    assert!(host_dumps(vec![wrong_key], None).is_err());
}

#[test]
fn deeply_nested_tables_and_table_arrays_hit_the_same_parse_limit() {
    use std::fmt::Write;

    let tables = format!(
        "[{}level]\n{}leaf = true\n",
        "part.".repeat(50),
        "nested.".repeat(40),
    );
    let mut table_arrays = String::from("[root]\n");
    let mut path = String::from("root");
    for _ in 0..40 {
        path.push_str(".nodes");
        writeln!(table_arrays, "[[{path}]]").unwrap();
    }
    for source in [tables, table_arrays] {
        let parsed = host_parse(vec![Value::string(source)], None).unwrap();
        let ("Err", Value::String(error)) = variant(&parsed) else {
            panic!("expected a nesting error, got {parsed:?}");
        };
        assert!(error.contains("nesting"), "{error}");
    }
}
