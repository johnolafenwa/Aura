use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::runtime_value::FileValue;

use super::*;

fn payload(value: Value, variant: &str) -> Value {
    let Value::EnumVariant(value) = value else {
        panic!("expected Result.{variant}");
    };
    assert_eq!(&*value.variant_name, variant);
    value.payloads[0].clone()
}

fn variant(value: &Value) -> &str {
    match value {
        Value::EnumVariant(value) => &value.variant_name,
        Value::Union(value) => variant(&value.payload),
        Value::Unit => "None",
        _ => panic!("expected an XML variant"),
    }
}

fn parsed(source: &str) -> Value {
    payload(xml_parse(vec![Value::string(source)], None).unwrap(), "Ok")
}

fn path(parts: impl Iterator<Item = &'static str>) -> Value {
    list("str", parts.map(Value::string))
}

#[test]
fn tree_conversion_keeps_namespaces_attributes_and_mixed_content() {
    let source = "<root xmlns='urn:root' xmlns:n='urn:item'>before<n:item id='7'/><n:item><n:leaf/></n:item>after</root>";
    let root = parsed(source);
    let result = payload(xml_dumps(vec![root.clone()], None).unwrap(), "Ok");
    let Value::String(result) = result else {
        panic!("expected text");
    };
    assert_eq!(
        xml_codec::parse(result.as_str()).unwrap(),
        xml_codec::parse(source).unwrap()
    );
    let find = |parts: &[&'static str]| {
        let result = xml_find(vec![root.clone(), path(parts.iter().copied())], None).unwrap();
        let Value::Union(result) = result else {
            panic!("expected an optional element");
        };
        result.payload.into_value()
    };
    assert!(matches!(find(&[]), Value::Instance(_)));
    assert!(matches!(find(&["n:item", "n:leaf"]), Value::Instance(_)));
    assert!(matches!(find(&["missing"]), Value::Unit));
    assert!(matches!(find(&["n:item"; MAX_DEPTH]), Value::Unit));
}

#[test]
fn path_lookup_shares_the_canonical_optional_type() {
    let root = parsed("<root><child/></root>");
    let lookup = |name| {
        let result = xml_find(vec![root.clone(), path(std::iter::once(name))], None).unwrap();
        let Value::Union(result) = result else {
            panic!("expected an optional element");
        };
        result
    };
    let present = lookup("child");
    let absent = lookup("missing");
    assert!(matches!(*present.payload, Value::Instance(_)));
    assert!(matches!(*absent.payload, Value::Unit));
    assert!(std::sync::Arc::ptr_eq(
        &present.union_type,
        &absent.union_type
    ));
}

#[test]
fn streaming_handle_releases_its_file_and_disallows_document_types() {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir();
    for (name, source, expected) in [
        (
            "valid",
            "<root>é</root>",
            &["Start", "Text", "End", "None"][..],
        ),
        (
            "doctype",
            "<!DOCTYPE root><root/>",
            &["DoctypeForbidden", "None"][..],
        ),
    ] {
        let path = directory.join(format!(
            "aura-xml-host-{}-{timestamp}-{name}",
            std::process::id()
        ));
        fs::write(&path, source).unwrap();
        let file = FileValue::open(path.to_str().unwrap()).unwrap();
        let reader = xml_reader(vec![Value::File(file)], None).unwrap();
        for expected in expected {
            let result = xml_next(vec![reader.clone()], None).unwrap();
            let branch = if *expected == "DoctypeForbidden" {
                "Err"
            } else {
                "Ok"
            };
            assert_eq!(variant(&payload(result, branch)), *expected);
        }
        drop(reader);
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn host_arguments_and_unwritable_trees_are_rejected() {
    for host in [xml_parse, xml_dumps, xml_find, xml_reader, xml_next] {
        assert!(host(Vec::new(), None).is_err());
    }
    let invalid_handle = FfiHandleValue::new(
        "other.Handle".into(),
        std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
    )
    .unwrap();
    assert!(xml_next(vec![Value::FfiHandle(invalid_handle)], None).is_err());
    assert!(xml_dumps(vec![Value::Unit], None).is_err());
    let root = parsed("<root/>");
    assert!(xml_find(vec![root, list("str", std::iter::once(Value::Unit))], None).is_err());
    for (source, expected) in [
        ("<root>", "Syntax"),
        ("<?xml version='1.1'?><root/>", "UnsupportedDeclaration"),
    ] {
        let returned = xml_parse(vec![Value::string(source)], None).unwrap();
        assert_eq!(variant(&payload(returned, "Err")), expected);
    }
    let mut root = xml_codec::parse("<root/>").unwrap();
    root.tag.name.qualified = "bad name".into();
    let result = xml_dumps(vec![element_value(root)], None).unwrap();
    assert_eq!(variant(&payload(result, "Err")), "Syntax");

    let mut nested = xml_codec::parse("<root/>").unwrap();
    for _ in 0..MAX_DEPTH {
        nested = Element {
            tag: nested.tag.clone(),
            children: vec![Node::Element(nested)],
        };
    }
    let result = xml_dumps(vec![element_value(nested)], None).unwrap();
    assert_eq!(variant(&payload(result, "Err")), "Limit");
}
