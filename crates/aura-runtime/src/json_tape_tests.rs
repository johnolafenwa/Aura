use super::*;
use crate::json_codec::{self, JsonValue};
use std::borrow::Cow;

fn tape(source: &str) -> Arc<JsonTape> {
    JsonTape::parse(
        source,
        json_codec::MAX_JSON_DEPTH,
        json_codec::MAX_JSON_VALUE_NODES,
    )
    .unwrap_or_else(|| panic!("{source} parses into a tape"))
}

fn root(source: &str) -> JsonNode {
    JsonNode::root(tape(source))
}

#[test]
fn json_preorder_separates_keys_from_identical_string_values() {
    let parsed = root(r#"{"k":["k",{"\u00e9":"é"}],"z":null}"#);
    let built = TapeBuilder::with(|builder| {
        builder.open(true, 2);
        builder.key("k");
        builder.open(false, 2);
        builder.string("k");
        builder.open(true, 1);
        builder.key("é");
        builder.string("é");
        builder.close();
        builder.close();
        builder.key("z");
        builder.null();
        builder.close();
        builder.finish()
    });
    for doc in [parsed, built] {
        let keys = doc
            .tape()
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, node)| node.is_key.then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(keys, [1, 5, 7]);
        assert_eq!(doc.span(), 9);
    }
}

fn tree(node: &JsonNode) -> JsonValue {
    node.to_json_value::<()>(0, &mut || Ok(()), &mut |depth| Ok(depth + 1))
        .expect("converts")
}

fn dumps(node: &JsonNode, indent: Option<usize>) -> Option<String> {
    let mut output = BoundedOutput::default();
    let mut remaining = usize::MAX;
    node.write(&mut output, indent, 0, &mut remaining)?;
    Some(output.text)
}

#[test]
fn a_tape_reads_back_the_tree_a_parse_builds() {
    let sources = [
        "null",
        " true ",
        "false",
        "0",
        "-12",
        "123456789012345678",
        "1234567890123456789012",
        "1.0",
        "-0.0",
        "2.5e3",
        "1E-2",
        "\"\"",
        r#""plain""#,
        r#""a\"b\\c\/d\b\f\n\r\t""#,
        r#""\u00e9 and \ud83d\ude00 then text""#,
        "[]",
        "{}",
        "[1, [2, [3, []]], {}]",
        r#"{"b": [1, 2.5, "x", null, true, {}], "a": {"k": false}, "c": "\n"}"#,
        r#"[{"z": 1, "y": [{"x": null}]}, "tail"]"#,
    ];
    for source in sources {
        let node = root(source);
        let expected = json_codec::parse(source).expect("the source parses");
        assert_eq!(tree(&node), expected, "{source}");
        for indent in [None, Some(0), Some(2)] {
            assert_eq!(
                dumps(&node, indent),
                Some(json_codec::dumps(&expected, indent.map(|indent| indent as i64)).unwrap()),
                "{source} {indent:?}"
            );
        }
        assert_eq!(node.span(), node.tape().node_count(), "{source}");
    }
}

#[test]
fn a_tape_refuses_what_it_leaves_to_the_tree_parse() {
    let max = json_codec::MAX_JSON_DEPTH;
    let nodes = json_codec::MAX_JSON_VALUE_NODES;
    for source in [
        "",
        " ",
        "[1,",
        "[1 2]",
        "{\"a\" 1}",
        "{1: 2}",
        "{\"a\": 1,}",
        "{\"a\": 1 \"b\": 2}",
        "tru",
        "nul",
        "fals",
        "01",
        "-",
        "1.",
        "1e",
        "1e+",
        "+1",
        "1e999",
        "\"open",
        "\"bad \\x escape\"",
        "\"\\u12\"",
        "\"\\ud800\"",
        "\"\\ud800\\u0041\"",
        "\"\\udc00\"",
        "\"tab\there\"",
        "\"\\n then \u{1}\"",
        "[] []",
        "@",
        // Repeated keys, in a small object and in a large one.
        r#"{"a": 1, "a": 2}"#,
    ] {
        assert!(JsonTape::parse(source, max, nodes).is_none(), "{source:?}");
    }
    // Keys that share a length and their first bytes are told apart.
    assert!(JsonTape::parse(r#"{"abcdefgX": 1, "abcdefgY": 2}"#, max, nodes).is_some());
    assert!(JsonTape::parse(r#"{"abcdefgX": 1, "abcdefgX": 2}"#, max, nodes).is_none());
    let many: Vec<String> = (0..20).map(|key| format!("\"k{key}\": {key}")).collect();
    let large = format!("{{{}}}", many.join(","));
    assert!(JsonTape::parse(&large, max, nodes).is_some());
    let repeated = format!("{{{}, \"k3\": 0}}", many.join(","));
    assert!(JsonTape::parse(&repeated, max, nodes).is_none());

    // Nesting and value counts past their limits.
    assert!(JsonTape::parse("[[[1]]]", 3, nodes).is_some());
    assert!(JsonTape::parse("[[[1]]]", 2, nodes).is_none());
    assert!(JsonTape::parse("{\"a\": {\"b\": 1}}", 1, nodes).is_none());
    assert!(JsonTape::parse("[1, 2, 3]", max, 4).is_some());
    assert!(JsonTape::parse("[1, 2, 3]", max, 3).is_none());
}

#[test]
fn a_tape_values_payload_is_one_level_of_tape_values() {
    let node =
        root(r#"{"name": "ada", "tags": ["x", "y"], "n": 3, "f": 0.5, "t": true, "z": null}"#);
    assert_eq!(node.tag(), JsonTag::Object);
    assert_eq!(node.index(), 0);
    let Some(Value::Map(fields)) = node.payload() else {
        panic!("an object's payload is a dict");
    };
    assert_eq!(&*fields.key_type, &aura_core::types::Type::named("str"));
    assert_eq!(
        &*fields.value_type,
        &aura_core::types::Type::named("json.Value")
    );
    let keys: Vec<String> = fields
        .entries
        .iter()
        .map(|(key, _)| match key {
            Value::String(text) => text.to_string(),
            other => panic!("a str key, not {other:?}"),
        })
        .collect();
    assert_eq!(keys, ["name", "tags", "n", "f", "t", "z"]);
    let field = |name: &str| -> EnumVariantValue {
        match fields.entries.value_of(&Value::String(Text::from(name))) {
            Some(Value::EnumVariant(variant)) => variant.clone(),
            other => panic!("a variant for {name}, not {other:?}"),
        }
    };
    let name = field("name");
    assert_eq!(name.variant_name.as_str(), "String");
    assert_eq!(name.payloads.json().and_then(JsonNode::as_str), Some("ada"));
    assert_eq!(
        name.payloads.get(0).as_deref(),
        Some(&Value::String(Text::from("ada")))
    );
    let tags = field("tags");
    assert_eq!(tags.variant_name.as_str(), "Array");
    let Some(Cow::Owned(Value::Vec(list))) = tags.payloads.get(0) else {
        panic!("an array's payload is a list");
    };
    assert_eq!(list.elements.len(), 2);
    assert_eq!(
        field("n").payloads.get(0).as_deref(),
        Some(&Value::Int(IntegerValue::from_i64(3)))
    );
    assert_eq!(
        field("f").payloads.get(0).as_deref(),
        Some(&Value::Float(0.5))
    );
    assert_eq!(
        field("t").payloads.get(0).as_deref(),
        Some(&Value::Bool(true))
    );
    let null = field("z");
    assert_eq!(null.variant_name.as_str(), "Null");
    assert!(null.payloads.is_empty());
    assert!(null.payloads.json().is_none());
    // A scalar has no string, and a payload past the first is missing.
    assert_eq!(field("n").payloads.json().and_then(JsonNode::as_str), None);
    assert!(name.payloads.get(1).is_none());
    assert!(root("null").payload().is_none());
    assert_eq!(root("false").payload(), Some(Value::Bool(false)));
}

#[test]
fn a_tape_value_copies_by_sharing_and_writes_by_copying_its_level() {
    let Value::EnumVariant(mut doc) = root(r#"{"a": [1, 2], "b": "x"}"#).into_value() else {
        panic!("a variant");
    };
    assert_eq!(doc.variant_name.as_str(), "Object");
    assert!(doc.payloads.copy_flat(|_| false));
    assert!(doc.payloads.typed().is_none());
    assert!(format!("{:?}", doc.payloads).contains("Map"));
    let copy = Value::EnumVariant(doc.clone()).clone();
    let Value::EnumVariant(copy_variant) = &copy else {
        panic!("a variant");
    };
    let node = doc.payloads.json().expect("a tape value");
    assert!(Arc::ptr_eq(
        node.tape(),
        copy_variant.payloads.json().unwrap().tape()
    ));
    assert!(format!("{node:?}").contains("JsonNode"));
    assert!(format!("{:?}", node.tape()).contains("JsonTape"));
    assert_eq!(&copy_variant.payloads, &doc.payloads);
    assert_eq!(copy_variant.payloads.iter().count(), 1);
    assert!(doc.payloads.take_box(0).is_none());

    // A write makes the payload a value first; the copy keeps the tape.
    let payloads = doc.payloads.values_mut();
    let Value::Map(fields) = &mut payloads[0] else {
        panic!("a dict");
    };
    fields
        .entries
        .insert(Value::String(Text::from("c")), root("true").into_value());
    assert!(doc.payloads.json().is_none());
    assert_ne!(&copy_variant.payloads, &doc.payloads);
    assert_eq!(
        dumps(copy_variant.payloads.json().unwrap(), None).as_deref(),
        Some(r#"{"a":[1,2],"b":"x"}"#)
    );

    // Taking the payload, or all of them, reads it out of the tape.
    let Value::EnumVariant(mut taken) = copy.clone() else {
        panic!("a variant");
    };
    assert!(matches!(taken.payloads.take(0), Some(Value::Map(_))));
    assert_eq!(taken.payloads.get(0).as_deref(), Some(&Value::Unit));
    let Value::EnumVariant(whole) = copy else {
        panic!("a variant");
    };
    assert!(matches!(
        whole.payloads.into_vec().as_slice(),
        [Value::Map(_)]
    ));

    // Equal values in different tapes are equal; different ones are not.
    assert_eq!(root("[1, \"a\"]"), root("[1,\"a\"]"));
    assert_ne!(root("[1]"), root("[2]"));
}

#[test]
fn a_tape_write_stops_at_its_budget_and_depth() {
    let node = root("[1, [2, 3]]");
    let mut output = BoundedOutput::default();
    let mut remaining = 3;
    assert!(node.write(&mut output, None, 0, &mut remaining).is_none());
    let mut remaining = 5;
    let mut output = BoundedOutput::default();
    assert!(node.write(&mut output, None, 0, &mut remaining).is_some());
    assert_eq!(remaining, 0);
    let mut output = BoundedOutput::default();
    let mut remaining = 5;
    let deep = json_codec::MAX_JSON_DEPTH;
    assert!(node
        .write(&mut output, None, deep, &mut remaining)
        .is_none());
    let object = root("{\"a\": 1}");
    let mut output = BoundedOutput::default();
    assert!(object
        .write(&mut output, None, deep, &mut remaining)
        .is_none());

    // The conversion to a tree stops at the first error either hook gives.
    let mut visits = 0;
    let stopped = node.to_json_value(
        0,
        &mut || {
            visits += 1;
            if visits > 2 {
                Err("budget")
            } else {
                Ok(())
            }
        },
        &mut |depth| Ok(depth + 1),
    );
    assert_eq!(stopped, Err("budget"));
    let too_deep = object.to_json_value(0, &mut || Ok(()), &mut |_| Err("depth"));
    assert_eq!(too_deep, Err("depth"));
    assert_eq!(JsonTag::False.variant_name(), "Bool");
}

#[test]
fn a_huge_document_does_not_keep_its_buffers_for_the_next_parse() {
    let huge = format!("[{}]", vec!["0"; SCRATCH_NODES_KEPT + 1].join(","));
    assert_eq!(root(&huge).span(), SCRATCH_NODES_KEPT + 2);
    let kept = SCRATCH.with(|scratch| {
        let buffers = scratch.take();
        let capacity = buffers.0.capacity();
        scratch.set(buffers);
        capacity
    });
    assert!(kept <= SCRATCH_NODES_KEPT, "{kept}");
    // A small one afterwards parses as before.
    assert_eq!(
        tree(&root("[1]")),
        JsonValue::Array(vec![JsonValue::Int(1)])
    );
}

fn object_entries_of(source: &str) -> DictEntries {
    DictEntries::from_json_object(root(source))
}

#[test]
fn an_objects_dict_reads_the_tape_until_a_read_needs_values() {
    let entries = object_entries_of(r#"{"a": 1, "b": "x", "c": [true]}"#);
    assert_eq!(entries.len(), 3);
    assert!(entries.unrealized_json().is_some());
    assert!(entries.is_shared(), "a write copies first");
    let node = entries.unrealized_json().unwrap();
    assert_eq!(node.entry_count(), 3);
    assert!(matches!(
        node.lookup_str("a"),
        Some(Value::EnumVariant(variant)) if variant.variant_name.as_str() == "Int"
    ));
    assert!(node.lookup_str("missing").is_none());
    // Scalars and arrays hold no entries and look nothing up.
    assert_eq!(root("[1, 2]").entry_count(), 2);
    assert_eq!(root("7").entry_count(), 0);
    assert!(root("[1]").lookup_str("a").is_none());
    assert!(root("[1]").object_entries().is_empty());

    // A clone shares the tape; reading entries as values makes them once,
    // for every clone.
    let copy = entries.clone();
    assert_eq!(
        entries.value_of_str("b"),
        Some(&Value::EnumVariant(EnumVariantValue {
            enum_name: RuntimeName::from_static("json.Value"),
            variant_name: RuntimeName::from_static("String"),
            payloads: VariantPayloads::Json(JsonNode {
                tape: Arc::clone(node.tape()),
                index: 4,
            }),
        }))
    );
    assert!(entries.unrealized_json().is_none());
    assert!(copy.unrealized_json().is_none());
    assert_eq!(entries.len(), 3);
    assert_eq!(entries.capacity(), 3);
    assert_eq!(entries.as_ptr(), copy.as_ptr());
    assert!(entries.is_shared());

    // A write takes storage of its own and leaves the other handle as it was.
    let mut written = copy.clone();
    written.insert(Value::String(Text::from("d")), root("null").into_value());
    assert_eq!(written.len(), 4);
    assert_eq!(copy.len(), 3);
    assert_ne!(written.as_ptr(), copy.as_ptr());
    let mut fresh = object_entries_of(r#"{"k": 1}"#);
    fresh.try_reserve(4).expect("room");
    assert!(fresh.unrealized_json().is_none());
    assert_eq!(object_entries_of(r#"{"k": 1}"#).into_vec().len(), 1);
    let mut cleared = object_entries_of(r#"{"k": 1}"#);
    cleared.clear();
    assert!(cleared.is_empty());

    // An object past the index threshold reads its entries by hash.
    let many: Vec<String> = (0..12).map(|key| format!("\"k{key}\": {key}")).collect();
    let large = object_entries_of(&format!("{{{}}}", many.join(",")));
    assert_eq!(large.len(), 12);
    assert!(large.value_of_str("k11").is_some());
    assert!(large.value_of_str("k12").is_none());
}

#[test]
fn an_objects_scalars_are_read_at_their_nodes_addresses() {
    let object = root(r#"{"n": 7, "f": 1.5, "t": true, "o": false, "s": "x"}"#);
    let bits = |key: &str, kind: i64| {
        let address = object.lookup_address(key).expect("the key is there");
        // SAFETY: `object` keeps the tape alive.
        unsafe { scalar_bits_at(address, kind) }
    };
    assert_eq!(bits("n", 0), Some(7));
    assert_eq!(bits("f", 1), Some(1.5f64.to_bits() as i64));
    assert_eq!(bits("t", 2), Some(1));
    assert_eq!(bits("o", 2), Some(0));
    assert_eq!(bits("s", 0), None);
    assert_eq!(bits("n", 1), None);
    assert_eq!(bits("n", 2), None);
    assert!(object.lookup_address("missing").is_none());
    assert!(root("[1]").lookup_address("a").is_none());
}

#[test]
fn an_objects_text_and_array_length_are_read_at_their_nodes_addresses() {
    let object = root(r#"{"s": "caf\u00e9", "e": "", "a": [1, [2, 3], "x"], "n": 7}"#);
    let address = |key: &str| object.lookup_address(key).expect("the key is there");
    assert_eq!(object.str_at_address(address("s")), Some("caf\u{e9}"));
    assert_eq!(object.str_at_address(address("e")), Some(""));
    assert_eq!(object.str_at_address(address("a")), None);
    assert_eq!(object.str_at_address(address("n")), None);
    // An address outside the tape, or inside a node, names no node.
    assert_eq!(object.str_at_address(address("s") + 1), None);
    assert_eq!(object.str_at_address(8), None);
    assert_eq!(object.str_at_address(address("s") + (1 << 20)), None);
    // SAFETY: `object` keeps the tape alive.
    unsafe {
        assert_eq!(array_len_at(address("a")), Some(3));
        assert_eq!(array_len_at(address("s")), None);
        assert_eq!(array_len_at(address("n")), None);
        assert_eq!(array_len_at(object.address()), None);
    }
}

#[test]
fn a_builder_makes_the_tape_a_parse_makes() {
    let built = TapeBuilder::with(|builder| {
        // A build that never finished leaves nothing behind.
        builder.open(true, 1);
        builder.key("stale");
        builder.clear();
        builder.open(true, 7);
        builder.key("n");
        builder.int(-7);
        builder.key("f");
        builder.float(1.5);
        builder.key("t");
        builder.bool(true);
        builder.key("o");
        builder.bool(false);
        builder.key("z");
        builder.null();
        builder.key("s");
        builder.string("a\"b");
        builder.key("list");
        builder.open(false, 2);
        builder.string("x");
        builder.open(true, 0);
        builder.close();
        builder.close();
        builder.close();
        builder.finish()
    });
    let source =
        r#"{"n": -7, "f": 1.5, "t": true, "o": false, "z": null, "s": "a\"b", "list": ["x", {}]}"#;
    let parsed = root(source);
    assert_eq!(tree(&built), tree(&parsed));
    assert_eq!(dumps(&built, None), dumps(&parsed, None));
    assert_eq!(built.tape().node_count(), parsed.tape().node_count());
    assert_eq!(built.span(), parsed.span());
    assert_eq!(built.entry_count(), 7);
    assert!(matches!(
        built.lookup_str("list"),
        Some(Value::EnumVariant(variant)) if variant.variant_name.as_str() == "Array"
    ));
    assert_eq!(
        built
            .lookup_address("n")
            .and_then(|address| unsafe { scalar_bits_at(address, 0) }),
        Some(-7)
    );

    // The next document starts from nothing, and a huge one's buffers go.
    let next = TapeBuilder::with(|builder| {
        builder.open(false, 1);
        builder.string(&"y".repeat(SCRATCH_TEXT_KEPT + 1));
        builder.close();
        builder.finish()
    });
    assert_eq!(next.entry_count(), 1);
    assert_eq!(next.tape().node_count(), 2);
    TapeBuilder::with(|builder| {
        assert_eq!(builder.text.capacity(), 0);
        builder.int(1);
        assert_eq!(tree(&builder.finish()), tree(&root("1")));
    });
}

#[test]
fn a_key_is_found_among_keys_of_its_length_and_others() {
    let object = root(r#"{"ab": 1, "abc": 2, "ac": 3, "": 4, "a": [5, {"ac": 6}], "ad": 7}"#);
    let int_at = |key: &str| {
        let address = object.lookup_address(key).expect("the key is there");
        // SAFETY: `object` keeps the tape alive.
        unsafe { scalar_bits_at(address, 0) }
    };
    for (key, expected) in [("ab", 1), ("abc", 2), ("ac", 3), ("", 4), ("ad", 7)] {
        assert_eq!(int_at(key), Some(expected), "{key}");
    }
    for missing in ["b", "abd", "ae", "abcd"] {
        assert!(object.lookup_address(missing).is_none(), "{missing}");
    }
}

#[test]
fn a_key_of_any_length_is_found_only_by_all_of_its_bytes() {
    // Keys of every length up to past sixteen, each beside keys of its
    // length that differ from it in the first, a middle, or the last byte.
    for len in 1..=20 {
        let key: String = (0..len)
            .map(|at| char::from(b'a' + (at % 26) as u8))
            .collect();
        let changed = |at: usize| {
            let mut bytes = key.clone().into_bytes();
            bytes[at] = b'Z';
            String::from_utf8(bytes).expect("ascii")
        };
        let mut others = vec![changed(0)];
        for other in [changed(len / 2), changed(len - 1)] {
            if !others.contains(&other) {
                others.push(other);
            }
        }
        let mut fields: Vec<String> = others
            .iter()
            .enumerate()
            .map(|(at, other)| format!("\"{other}\": {at}"))
            .collect();
        fields.push(format!("\"{key}\": 9"));
        let object = root(&format!("{{{}}}", fields.join(", ")));
        let int_at = |key: &str| {
            let address = object.lookup_address(key)?;
            // SAFETY: `object` keeps the tape alive.
            unsafe { scalar_bits_at(address, 0) }
        };
        assert_eq!(int_at(&key), Some(9), "{key}");
        for (at, other) in others.iter().enumerate() {
            assert_eq!(int_at(other), Some(at as i64), "{other}");
        }
        assert_eq!(int_at(&key[..len - 1]), None, "{key}");
        assert_eq!(int_at(&format!("{key}a")), None, "{key}");
    }
}

#[test]
fn an_objects_entries_are_found_by_position_and_lent_as_aliases() {
    let object = root(r#"{"a": 1, "b": [2, {"c": 3}], "d": null, "e": "x"}"#);
    let made = match object.payload() {
        Some(Value::Map(map)) => map
            .entries
            .iter()
            .map(|(_, value)| value.clone())
            .collect::<Vec<_>>(),
        _ => panic!("a dict"),
    };
    let count = std::sync::Arc::strong_count(object.tape());
    for (position, expected) in made.iter().enumerate() {
        let index = object.entry_value_index(position).expect("an entry");
        // SAFETY: the alias is forgotten while `object` holds the tape.
        let alias = unsafe { object.aliased_child(index) };
        assert_eq!(&alias, expected, "{position}");
        assert_eq!(std::sync::Arc::strong_count(object.tape()), count);
        std::mem::forget(alias);
    }
    assert_eq!(object.entry_value_index(made.len()), None);
    assert_eq!(root("[1, 2]").entry_value_index(0), None);
}

#[test]
fn a_tape_value_renders_from_the_tape_as_its_values_render() {
    let cases = [
        ("null", "json.Value.Null"),
        ("true", "json.Value.Bool(true)"),
        ("12", "json.Value.Int(12)"),
        ("2.5", "json.Value.Float(2.5)"),
        (r#""text""#, "json.Value.String(text)"),
        ("[]", "json.Value.Array([])"),
        ("{}", "json.Value.Object({})"),
        (
            r#"[1, [2.5, null, "x"], {"k": false}]"#,
            "json.Value.Array([json.Value.Int(1), json.Value.Array([json.Value.Float(2.5), \
             json.Value.Null, json.Value.String(x)]), json.Value.Object({k: \
             json.Value.Bool(false)})])",
        ),
        (
            r#"{"b": [1, true], "a": {"c": "d"}, "e": null}"#,
            "json.Value.Object({b: json.Value.Array([json.Value.Int(1), \
             json.Value.Bool(true)]), a: json.Value.Object({c: json.Value.String(d)}), e: \
             json.Value.Null})",
        ),
    ];
    for (source, expected) in cases {
        let value = root(source).into_value();
        assert_eq!(value.render(), expected, "{source}");
        // The payload made a value renders the same text.
        let Value::EnumVariant(mut variant) = value else {
            panic!("a tape value is an enum variant");
        };
        variant.payloads.values_mut();
        assert_eq!(Value::EnumVariant(variant).render(), expected, "{source}");
    }
}

#[test]
fn a_tape_values_parts_count_what_is_left() {
    let node = root(r#"[1, "two", [3]]"#);
    let JsonPayloadParts::Elements(mut elements) = node.payload_parts() else {
        panic!("an array gives elements");
    };
    assert_eq!(elements.len(), 3);
    elements.next();
    assert_eq!(elements.size_hint(), (2, Some(2)));
    assert_eq!(elements.count(), 2);

    let node = root(r#"{"a": 1, "b": {"c": 2}}"#);
    let JsonPayloadParts::Entries(mut entries) = node.payload_parts() else {
        panic!("an object gives entries");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(entries.next().map(|(key, _)| key), Some("a"));
    assert_eq!(entries.size_hint(), (1, Some(1)));
    assert_eq!(entries.next().map(|(key, _)| key), Some("b"));
    assert!(entries.next().is_none());

    assert!(matches!(
        root(r#""text""#).payload_parts(),
        JsonPayloadParts::Text("text")
    ));
    assert!(matches!(
        root("7").payload_parts(),
        JsonPayloadParts::Scalar(Value::Int(_))
    ));
    // `Null` carries no payload, and its parts are empty.
    let null = root("null");
    let JsonPayloadParts::Elements(mut none) = null.payload_parts() else {
        panic!("null gives no elements");
    };
    assert!(none.next().is_none());

    // A variant in a tape has no stored payload.
    let Value::EnumVariant(variant) = root("[1]").into_value() else {
        panic!("a tape value is an enum variant");
    };
    assert!(variant.payloads.stored(0).is_none());
}

#[test]
fn a_large_objects_lookups_use_one_key_index() {
    let mut entries: Vec<String> = (0..40)
        .map(|index| format!(r#""k{index}": {index}"#))
        .collect();
    entries.push(r#""ab": 99"#.to_string());
    let object = root(&format!("{{{}}}", entries.join(", ")));
    let bits = |key: &str| {
        let address = object.lookup_address(key)?;
        // SAFETY: `object` keeps the tape alive.
        unsafe { scalar_bits_at(address, 0) }
    };
    for index in 0..40 {
        assert_eq!(bits(&format!("k{index}")), Some(index), "k{index}");
    }
    // An escaped key is found by its unescaped text.
    assert_eq!(bits("ab"), Some(99));
    assert!(object.lookup_str("k40").is_none());
    assert!(object.lookup_str("").is_none());
    assert!(object.lookup_str("k7").is_some());
    assert_eq!(object.tape().key_index.lock().unwrap().len(), 1);
    // A small object is searched and not indexed.
    let small = root(r#"{"a": 1}"#);
    assert!(small.lookup_str("a").is_some());
    assert!(small.tape().key_index.lock().unwrap().is_empty());
}

#[test]
fn a_tape_reads_text_of_every_length_with_an_escape_at_every_place() {
    for len in 0..=20 {
        let plain = "a\u{e9}b".repeat(len).chars().take(len).collect::<String>();
        // A plain text is read where the source holds it.
        let source = format!("\"{plain}\"");
        assert_eq!(root(&source).as_str(), Some(plain.as_str()));
        for special in ['"', '\\', '\n', '\u{1f}', '/'] {
            for at in 0..=len {
                let mut text: String = plain.chars().take(at).collect();
                text.push(special);
                text.extend(plain.chars().skip(at));
                let written = json_codec::dumps(&JsonValue::String(text.clone()), None).unwrap();
                assert_eq!(root(&written).as_str(), Some(text.as_str()), "{written}");
                assert_eq!(
                    dumps(&root(&written), None).as_deref(),
                    Some(written.as_str())
                );
            }
        }
        // A raw control character or a text with no closing quote is refused
        // wherever it lies.
        for at in 0..=len {
            let mut text: String = plain.chars().take(at).collect();
            text.push('\u{1}');
            text.extend(plain.chars().skip(at));
            for source in [
                format!("\"{text}\""),
                format!("\"{plain}"),
                format!("\"\\n{plain}"),
            ] {
                assert!(
                    JsonTape::parse(
                        &source,
                        json_codec::MAX_JSON_DEPTH,
                        json_codec::MAX_JSON_VALUE_NODES
                    )
                    .is_none(),
                    "{source:?}"
                );
            }
        }
    }
}

#[test]
fn compact_source_requires_the_exact_spelling_the_writer_would_emit() {
    for source in [
        r#"{"a":[0,false,true,null,-5],"b":"λ🦀","c":"\"\\\b\f\n\r\t"}"#,
        r#"{"a":-0.25,"b":[{"c":8.125}],"x":1.2}"#,
        r#"{"":{},"a":[],"aa":[[],{}],"b":9223372036854775807}"#,
        r#"{"\n":0,"\"":1,"é":2}"#,
        "[]",
        "{}",
        "true",
        "-9223372036854775808",
        "1.25",
    ] {
        let node = root(source);
        assert_eq!(
            node.tape().compact_source().map(|(s, _)| s),
            Some(source),
            "{source}"
        );
        let value = json_codec::parse(source).unwrap();
        for indent in [None, Some(0), Some(2)] {
            assert_eq!(
                dumps(&node, indent).unwrap(),
                json_codec::dumps(&value, indent.map(|n| n as i64)).unwrap(),
                "{source}"
            );
        }
    }
    for source in [
        r#" {"a":1}"#,
        r#"{"a":1} "#,
        r#"{"a": 1}"#,
        "[1,\n2]",
        r#"{ "a":1}"#,
        r#"{"b":2,"a":1}"#,
        r#"{"a":[{"aa":3,"a":4}]}"#,
        r#"{"a":"\/"}"#,
        r#"{"\u0061":true}"#,
        r#""\uD83D\uDE80""#,
        "-0",
        "[1.00,2]",
        "[-1.2500]",
        "15e-1",
        "[1.25e0]",
        "1E2",
        "1.25e+2",
        "9223372036854775808",
        "[0.10000000000000001]",
        "-0.0",
    ] {
        let node = root(source);
        assert!(node.tape().compact_source().is_none(), "{source}");
        assert_eq!(
            dumps(&node, None).unwrap(),
            json_codec::dumps(&json_codec::parse(source).unwrap(), None).unwrap(),
            "{source}"
        );
    }
}

#[test]
fn compact_source_respects_depth_node_budget_and_subtrees() {
    let source = r#"{"a":[1,2],"b":{"k":"v"}}"#;
    let node = root(source);
    assert_eq!(node.tape().compact_source(), Some((source, 6)));
    for (depth, mut remaining, succeeds) in [
        (0, 5, false),
        (0, 6, true),
        (0, 10, true),
        (json_codec::MAX_JSON_DEPTH - 1, 6, false),
    ] {
        let mut output = BoundedOutput::default();
        let before = remaining;
        assert_eq!(
            node.write(&mut output, None, depth, &mut remaining)
                .is_some(),
            succeeds
        );
        if succeeds {
            assert_eq!(output.text, source);
            assert_eq!(remaining, before - 6);
        }
    }
    let child = JsonNode {
        tape: Arc::clone(node.tape()),
        index: 2,
    };
    assert_eq!(dumps(&child, None).as_deref(), Some("[1,2]"));
    let deep = json_codec::MAX_JSON_DEPTH + 1;
    let source = format!("{}0{}", "[".repeat(deep), "]".repeat(deep));
    let tape = JsonTape::parse(&source, deep, deep + 1).unwrap();
    assert!(tape.compact_source().is_none());
    assert!(dumps(&JsonNode::root(tape), None).is_none());
}

/// Numbers read while their digits are scanned are the ones the general
/// reader gives, at every length around the limits of an exact `f64`.
#[test]
fn short_numbers_read_as_the_general_reader_reads_them() {
    let mut state = 88_172_645_463_325_252u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut lexemes = [
        "0",
        "-0",
        "0.0",
        "-0.0",
        "0.10",
        "1.0",
        "100.00",
        "0.1",
        "-0.3",
        "1e2",
        "1.5e1",
        "1.5E-3",
        "9007199254740992",
        "9007199254740993",
        "9007199254.740993",
        "900719925474099.3",
        "0.9007199254740991",
        "0.000000000000000001",
        "0.0000000000000000001",
        "999999999999999999",
        "-999999999999999999",
        "9223372036854775807",
        "-9223372036854775808",
        "9223372036854775808",
        "12345678901234567890.5",
    ]
    .map(str::to_string)
    .to_vec();
    for _ in 0..20_000 {
        let digits = (next() >> (next() % 64)).to_string();
        let decimals = (next() % 22) as usize;
        let sign = if next() % 2 == 0 { "-" } else { "" };
        let whole = digits.len().saturating_sub(decimals);
        let integer = if whole == 0 { "0" } else { &digits[..whole] };
        lexemes.push(match &digits[whole..] {
            "" => format!("{sign}{integer}"),
            fraction => format!(
                "{sign}{integer}.{}{fraction}",
                "0".repeat(decimals - fraction.len())
            ),
        });
    }
    for lexeme in lexemes {
        let plain = !lexeme.contains(['.', 'e', 'E']);
        let node = root(&lexeme);
        let read = match json_codec::json_number(&lexeme, plain).expect("a number") {
            json_codec::JsonNumber::Int(value) => (JsonTag::Int, value),
            json_codec::JsonNumber::Float(value) => {
                // The general reader is the standard library's.
                assert_eq!(value.to_bits(), lexeme.parse::<f64>().unwrap().to_bits());
                (JsonTag::Float, value.to_bits() as i64)
            }
        };
        assert_eq!((node.tag_at(0), node.int_at(0)), read, "{lexeme}");
    }
}
