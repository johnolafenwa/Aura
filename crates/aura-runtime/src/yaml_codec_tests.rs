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

#[test]
fn scalars_use_core_tags_and_number_spellings() {
    assert_eq!(
        load_all("[!!null 'NULL', !!bool TRUE, !!float 12, +0o7, 0xG, 0o8, 1e, -.2, .Inf]")
            .unwrap(),
        vec![Array(vec![
            Null,
            Bool(true),
            Float(12.0),
            String("+0o7".into()),
            String("0xG".into()),
            String("0o8".into()),
            String("1e".into()),
            Float(-0.2),
            Float(f64::INFINITY),
        ])]
    );
}

#[test]
fn limits_apply_across_documents_and_nested_collections() {
    use crate::json_codec::{MAX_JSON_DEPTH, MAX_JSON_INPUT_BYTES};
    let nested = |depth| format!("{}null{}", "[".repeat(depth), "]".repeat(depth));
    assert!(load_all(&nested(MAX_JSON_DEPTH)).is_ok());
    assert_eq!(
        load_all(&nested(MAX_JSON_DEPTH + 1)).unwrap_err().kind,
        YamlErrorKind::Limit,
    );
    let too_large = " ".repeat(MAX_JSON_INPUT_BYTES + 1);
    let error = load_all(&too_large).unwrap_err();
    assert_eq!(
        (error.kind, error.line, error.column),
        (YamlErrorKind::Limit, 0, 0)
    );
    assert!(error.to_string().contains("source exceeds the input limit"));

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
fn malformed_event_sequences_return_syntax_errors() {
    use super::{Budget, Collection, Document, Node, Parser};

    let mark = Parser::new_from_str("value")
        .next()
        .unwrap()
        .unwrap()
        .1
        .start;
    let content = || Node::Scalar(String("value".into()));
    let mut budget = Budget::default();
    let mut document = Document::default();
    document.add_node(content(), 0, mark, &mut budget).unwrap();
    let error = document
        .add_node(content(), 0, mark, &mut budget)
        .unwrap_err();
    assert!(error.message.contains("multiple roots"));
    let error = document.close(mark, &mut budget).unwrap_err();
    assert!(error.message.contains("unexpected end of collection"));

    let mut document = Document::default();
    document.open(Collection::Mapping, 0, None, mark).unwrap();
    document.add_node(content(), 0, mark, &mut budget).unwrap();
    document.close(mark, &mut budget).unwrap();
    let error = document
        .expand(document.root.unwrap(), 1, &mut budget)
        .unwrap_err();
    assert_eq!(error.kind, YamlErrorKind::Syntax);
    assert!(error.message.contains("entry has no value"));

    let error = load_all("*unknown").unwrap_err();
    assert_eq!(error.kind, YamlErrorKind::Alias);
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
