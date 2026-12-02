use super::*;
use crate::json_codec::JsonValue;

fn payload(value: &Value, expected: &str) -> Value {
    let Value::EnumVariant(variant) = value else {
        panic!("expected a result, got {value:?}");
    };
    assert_eq!(variant.variant_name.as_str(), expected);
    variant.payloads.get(0).unwrap().into_owned()
}

#[test]
fn load_and_dump_use_the_runtime_json_type() {
    let source = Value::string("enabled: true\nretries: 0o12");
    let parsed = payload(&host_load(vec![source], None).unwrap(), "Ok");
    assert_eq!(
        runtime_value_to_json(&parsed).unwrap(),
        JsonValue::Object(vec![
            ("enabled".into(), JsonValue::Bool(true)),
            ("retries".into(), JsonValue::Int(10)),
        ]),
    );
    let output = payload(&host_dump(vec![parsed], None).unwrap(), "Ok");
    assert!(matches!(output, Value::String(text) if text.contains("\"enabled\": true")));
}

#[test]
fn stream_calls_preserve_document_order_and_count() {
    let parsed = payload(
        &host_load_all(vec![Value::string("---\ntrue\n---\nnull")], None).unwrap(),
        "Ok",
    );
    let dumped = payload(&host_dump_all(vec![parsed], None).unwrap(), "Ok");
    assert_eq!(dumped, Value::string("---\ntrue\n---\nnull\n"));

    for source in ["", "---\ntrue\n---\nnull"] {
        let error = payload(
            &host_load(vec![Value::string(source)], None).unwrap(),
            "Err",
        );
        assert!(matches!(error, Value::String(text) if text.contains("one document")));
    }
    assert!(host_load(vec![Value::Bool(false)], None).is_err());
    assert!(host_dump_all(vec![], None).is_err());
}

#[test]
fn reports_parser_errors_and_checks_host_argument_metadata() {
    for call in [host_load, host_load_all] {
        let error = payload(&call(vec![Value::string("key: [")], None).unwrap(), "Err");
        assert!(matches!(error, Value::String(text) if text.starts_with("YAML at ")));
        assert!(call(vec![Value::Bool(false)], None).is_err());
    }
    assert!(host_dump(vec![], None).is_err());
    assert!(host_dump(vec![Value::Bool(false)], None).is_err());
    let wrong_list = Value::Vec(VecValue::new(Type::named("str"), Vec::new().into()));
    assert!(host_dump_all(vec![wrong_list], None).is_err());
}

#[test]
fn document_dumps_report_escaped_output_over_the_limit() {
    use crate::json_codec::MAX_JSON_OUTPUT_BYTES;

    let value = json_value_to_runtime(JsonValue::String(
        "\u{1}".repeat(MAX_JSON_OUTPUT_BYTES / 6 + 1),
    ))
    .unwrap();
    let documents = Value::Vec(VecValue::new(
        Type::named("json.Value"),
        vec![value.clone()].into(),
    ));

    for dumped in [
        host_dump(vec![value], None),
        host_dump_all(vec![documents], None),
    ] {
        let error = payload(&dumped.unwrap(), "Err");
        assert!(matches!(error, Value::String(text) if text.contains("output exceeds")));
    }
}
