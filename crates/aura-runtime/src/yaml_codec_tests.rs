use super::{dump_all, load_all, YamlErrorKind};
use crate::json_codec::JsonValue::{self, Array, Bool, Float, Null, Object, String};

fn object(fields: &[(&str, JsonValue)]) -> JsonValue {
    Object(
        fields
            .iter()
            .map(|(name, value)| ((*name).into(), value.clone()))
            .collect(),
    )
}

#[test]
fn dumps_values_with_yaml_escaping_and_distinct_document_boundaries() {
    let values = vec![
        object(&[
            (
                "null",
                String("😀\n\u{85}\u{2028}\u{2029}\u{feff}\r\t\\\"\u{0}".into()),
            ),
            ("name: #comment", String("on".into())),
            ("a", Float(4.0)),
        ]),
        Array(vec![Null, Float(f64::INFINITY), Float(-0.0)]),
    ];
    let text = dump_all(&values).unwrap();
    assert_eq!(load_all(&text).unwrap(), values);
    let text = dump_all(&[Float(f64::NAN)]).unwrap();
    assert!(matches!(load_all(&text).unwrap().as_slice(), [Float(value)] if value.is_nan()));
    assert_eq!(dump_all(&[]).unwrap(), "");
}

#[test]
fn output_limits_nesting_and_duplicate_keys() {
    use super::MAX_JSON_DEPTH;
    let mut deep = Null;
    for _ in 0..=MAX_JSON_DEPTH {
        deep = Array(vec![deep]);
    }
    assert_eq!(dump_all(&[deep]).unwrap_err().kind, YamlErrorKind::Limit);
    let duplicate_keys = Object(vec![("x".into(), Null), ("x".into(), Bool(true))]);
    assert_eq!(
        dump_all(&[duplicate_keys]).unwrap_err().kind,
        YamlErrorKind::Shape
    );
}

#[test]
fn starting_a_document_respects_output_already_written() {
    use super::{Budget, Encoder, Output, MAX_JSON_OUTPUT_BYTES};

    let mut encoder = Encoder {
        output: Output {
            text: " ".repeat(MAX_JSON_OUTPUT_BYTES - 2),
        },
        budget: Budget::default(),
    };
    let error = encoder.document(&Null).unwrap_err();
    assert_eq!(error.kind, YamlErrorKind::Limit);
    assert!(error.message.contains("output exceeds"));
}
