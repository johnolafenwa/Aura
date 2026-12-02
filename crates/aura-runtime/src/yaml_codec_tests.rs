use super::{dump_all, load_all, YamlError, YamlErrorKind};
use crate::json_codec::JsonValue::{self, Array, Bool, Float, Int, Null, Object, String};

fn object(fields: &[(&str, JsonValue)]) -> JsonValue {
    Object(
        fields
            .iter()
            .map(|(name, value)| ((*name).into(), value.clone()))
            .collect(),
    )
}

#[test]
fn resolves_yaml_12_core_values_in_document_order() {
    let documents = load_all(
        "title: |\r\n  Aura\r\nflags: [True, FALSE, yes, OFF]\r\n\
         count: 0o12\r\nhex: 0x2a\r\npositive: +12\r\nempty:\r\n\
         label: 'null'\r\nnumber: 1e+3\r\ndate: 2026-12-02\r\n\
         explicit: !!str 20\r\n---\r\n[~ , !!int '003', .25, -.Inf]\r\n",
    )
    .unwrap();
    assert_eq!(
        documents,
        vec![
            object(&[
                ("title", String("Aura\n".into())),
                (
                    "flags",
                    Array(vec![
                        Bool(true),
                        Bool(false),
                        String("yes".into()),
                        String("OFF".into())
                    ])
                ),
                ("count", Int(10)),
                ("hex", Int(42)),
                ("positive", Int(12)),
                ("empty", Null),
                ("label", String("null".into())),
                ("number", Float(1000.0)),
                ("date", String("2026-12-02".into())),
                ("explicit", String("20".into())),
            ]),
            Array(vec![Null, Int(3), Float(0.25), Float(f64::NEG_INFINITY)]),
        ],
    );
    assert!(load_all("# comment\r\n").unwrap().is_empty());
    assert_eq!(load_all("---\n").unwrap(), vec![Null]);
}

#[test]
fn alias_expansion_limits_each_occurrence_and_rejects_cycles() {
    let documents = load_all("a: &list [two, 3]\nb: *list\n").unwrap();
    let array = Array(vec![String("two".into()), Int(3)]);
    assert_eq!(
        documents,
        vec![object(&[("a", array.clone()), ("b", array)])]
    );
    let error = load_all("a: &cycle [*cycle]\n").unwrap_err();
    assert_eq!(error.kind, YamlErrorKind::Alias);
    assert_eq!((error.line, error.column), (1, 12));
    assert_eq!(
        load_all("---\n&first one\n---\n*first").unwrap_err().kind,
        YamlErrorKind::Alias
    );
    let mut yaml = "a: &a [leaf]\n".to_owned();
    for (index, name) in ('b'..='t').enumerate() {
        let previous = char::from(b'a' + u8::try_from(index).unwrap());
        yaml.push_str(&format!("{name}: &{name} [*{previous}, *{previous}]\n"));
    }
    assert_eq!(load_all(&yaml).unwrap_err().kind, YamlErrorKind::Limit);
}

#[test]
fn rejects_shapes_that_json_values_cannot_express() {
    for source in ["true: value", "? [two, three]\n: result", "key: a\nkey: b"] {
        assert_eq!(load_all(source).unwrap_err().kind, YamlErrorKind::Shape);
    }
    for source in ["!!float 'no'", "!custom hello", "!!map [1]"] {
        assert_eq!(load_all(source).unwrap_err().kind, YamlErrorKind::Tag);
    }
    for source in [
        "9223372036854775808",
        "0x8000000000000000",
        "1e500",
        "-9223372036854775809",
    ] {
        assert_eq!(load_all(source).unwrap_err().kind, YamlErrorKind::Number);
    }
    assert!(matches!(
        load_all("\nhello: [a, b}").unwrap_err(),
        YamlError {
            kind: YamlErrorKind::Syntax,
            line: 2,
            ..
        }
    ));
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
