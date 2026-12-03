//! Aura values and hosts for the streaming XML codec.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;

use aura_core::types::Type;

use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::runtime_value::{
    result_err, result_ok, union_value, EnumVariantValue, FfiHandleValue, InstanceFields,
    InstanceValue, RuntimeName, Value, VecValue,
};
use crate::xml_codec::{
    self, Attribute, Element, ErrorKind, Event, Name, NamespaceBinding, Node, StartElement,
};
use crate::xml_file;

const READER_TYPE: &str = "xml.__ReaderHandle";
const MAX_DEPTH: usize = 128;
type Reader = Mutex<xml_codec::Stream>;

unsafe extern "C" fn drop_reader(pointer: *mut c_void) {
    // SAFETY: xml_reader creates this allocation. The managed handle invokes
    // its destructor only when the last transport reference goes away.
    drop(unsafe { Box::from_raw(pointer.cast::<Reader>()) });
}

pub(crate) fn xml_reader(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let Ok([Value::File(file)]) = <[Value; 1]>::try_from(args) else {
        return Err(Diagnostic::new("`xml.reader` expects one owned file"));
    };
    let pointer = Box::into_raw(Box::new(Mutex::new(xml_file::read_file(file)))).cast();
    let handle = FfiHandleValue::owned(READER_TYPE.into(), pointer, Some(drop_reader))
        .expect("Box supplies a non-null pointer");
    Ok(Value::FfiHandle(handle))
}

pub(crate) fn xml_next(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [Value::FfiHandle(handle)] = args.as_slice() else {
        return Err(Diagnostic::new("`xml.Reader.next` expects an XML reader"));
    };
    let pointer = handle.as_ptr().cast::<Reader>();
    if handle.type_name() != READER_TYPE || pointer.is_null() {
        return Err(Diagnostic::new(
            "`xml.Reader.next` received an invalid reader",
        ));
    }
    // SAFETY: the handle's type is internal to xml. Its host constructor
    // allocates a Reader, and args keeps the managed handle alive here.
    let reader = unsafe { &*pointer };
    let mut reader = reader
        .lock()
        .map_err(|_| Diagnostic::new("XML reader lock is poisoned"))?;
    Ok(match reader.next_event() {
        Ok(event) => result_ok(optional("xml.Event", event.map(event_value))),
        Err(error) => error_result(error),
    })
}

pub(crate) fn xml_parse(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [Value::String(text)] = args.as_slice() else {
        return Err(Diagnostic::new("`xml.parse` expects a string"));
    };
    Ok(match xml_codec::parse(text) {
        Ok(element) => result_ok(element_value(element)),
        Err(error) => error_result(error),
    })
}

pub(crate) fn xml_dumps(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [element] = args.as_slice() else {
        return Err(Diagnostic::new("`xml.dumps` expects an element"));
    };
    match read_element(element, 0) {
        Ok(element) => Ok(match xml_codec::dumps(&element) {
            Ok(text) => result_ok(Value::string(text)),
            Err(error) => error_result(error),
        }),
        Err(TreeError::Depth) => Ok(error_result(xml_codec::Error {
            kind: ErrorKind::Limit,
            offset: 0,
            message: format!("XML nesting exceeds {MAX_DEPTH} elements"),
        })),
        Err(TreeError::Invalid) => Err(Diagnostic::new("`xml.dumps` received an invalid element")),
    }
}

pub(crate) fn xml_find(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [element, Value::Vec(path)] = args.as_slice() else {
        return Err(Diagnostic::new("`xml.find` expects a list of child names"));
    };
    if path.elements.len() >= MAX_DEPTH {
        return Ok(optional("xml.Element", None));
    }
    let name_values = path.elements.iter().collect::<Vec<_>>();
    let names = name_values
        .iter()
        .map(|value| match value.as_ref() {
            Value::String(name) => Ok(name.as_str()),
            _ => Err(Diagnostic::new("`xml.find` expects a list of child names")),
        })
        .collect::<Result<Vec<_>>>()?;
    let found = find_child(element, &names);
    Ok(optional("xml.Element", found))
}

fn find_child(value: &Value, names: &[&str]) -> Option<Value> {
    let Some((name, rest)) = names.split_first() else {
        return Some(value.clone());
    };
    let children = field(value, "xml.Element", "children").ok()?;
    let Value::Vec(children) = children.as_ref() else {
        return None;
    };
    children.elements.iter().find_map(|child| {
        let Value::EnumVariant(child) = child.as_ref() else {
            return None;
        };
        if &*child.enum_name != "xml.Node" || &*child.variant_name != "Element" {
            return None;
        }
        let element = child.single_payload()?;
        let tag = field(element, "xml.Element", "tag").ok()?;
        let actual = field(tag.as_ref(), "xml.StartElement", "name").ok()?;
        let qualified = field(actual.as_ref(), "xml.Name", "qualified").ok()?;
        match qualified.as_ref() {
            Value::String(qualified) if qualified.as_str() == *name => find_child(element, rest),
            _ => None,
        }
    })
}

fn error_result(error: xml_codec::Error) -> Value {
    let variant = match error.kind {
        ErrorKind::Io(_) => "Io",
        ErrorKind::Syntax => "Syntax",
        ErrorKind::DoctypeForbidden => "DoctypeForbidden",
        ErrorKind::UnsupportedDeclaration => "UnsupportedDeclaration",
        ErrorKind::Limit => "Limit",
    };
    result_err(enum_value(
        "xml.Error",
        variant,
        vec![
            Value::Int(IntegerValue::from_u64(error.offset)),
            Value::string(error.message),
        ],
    ))
}

fn optional(name: &str, value: Option<Value>) -> Value {
    let present = Type::named(name);
    let union = Type::normalize_union(vec![present.clone(), Type::Unit], "xml", &BTreeMap::new())
        .expect("an XML optional value has two distinct types");
    let Type::Union(members) = &union else {
        unreachable!()
    };
    let kind = if value.is_some() { present } else { Type::Unit };
    let index = members
        .members
        .iter()
        .position(|member| member == &kind)
        .expect("optional member");
    union_value(union, index, value.unwrap_or(Value::Unit))
}

fn instance(name: &'static str, fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Instance(InstanceValue {
        class_name: RuntimeName::from_static(name),
        fields: InstanceFields::Map(
            fields
                .into_iter()
                .map(|(name, value)| (name.into(), value))
                .collect(),
        ),
    })
}

fn enum_value(name: &'static str, variant: &'static str, payloads: Vec<Value>) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static(name),
        variant_name: RuntimeName::from_static(variant),
        payloads: payloads.into(),
    })
}

fn list(name: &str, values: impl Iterator<Item = Value>) -> Value {
    let values = values.collect::<Vec<_>>();
    Value::Vec(VecValue::new(Type::named(name), values.into()))
}

fn name_value(name: Name) -> Value {
    instance(
        "xml.Name",
        [
            ("qualified", Value::string(name.qualified)),
            ("local", Value::string(name.local)),
            (
                "namespace",
                optional("str", name.namespace.map(Value::string)),
            ),
        ],
    )
}

fn start_value(tag: StartElement) -> Value {
    let attributes = list(
        "xml.Attribute",
        tag.attributes.into_iter().map(|attribute| {
            instance(
                "xml.Attribute",
                [
                    ("name", name_value(attribute.name)),
                    ("value", Value::string(attribute.value)),
                ],
            )
        }),
    );
    let namespaces = list(
        "xml.NamespaceBinding",
        tag.namespaces.into_iter().map(|namespace| {
            instance(
                "xml.NamespaceBinding",
                [
                    (
                        "prefix",
                        optional("str", namespace.prefix.map(Value::string)),
                    ),
                    ("uri", Value::string(namespace.uri)),
                ],
            )
        }),
    );
    instance(
        "xml.StartElement",
        [
            ("name", name_value(tag.name)),
            ("attributes", attributes),
            ("namespaces", namespaces),
        ],
    )
}

fn event_value(event: Event) -> Value {
    let (variant, value) = match event {
        Event::Start(tag) => ("Start", start_value(tag)),
        Event::End(name) => ("End", name_value(name)),
        Event::Text(text) => ("Text", Value::string(text)),
    };
    enum_value("xml.Event", variant, vec![value])
}

fn element_value(element: Element) -> Value {
    let children = list(
        "xml.Node",
        element.children.into_iter().map(|child| {
            let (variant, payload) = match child {
                Node::Element(element) => ("Element", element_value(element)),
                Node::Text(text) => ("Text", Value::string(text)),
            };
            enum_value("xml.Node", variant, vec![payload])
        }),
    );
    instance(
        "xml.Element",
        [("tag", start_value(element.tag)), ("children", children)],
    )
}

enum TreeError {
    Invalid,
    Depth,
}

type TreeResult<T> = std::result::Result<T, TreeError>;

fn field<'a>(value: &'a Value, class: &str, field_name: &str) -> TreeResult<Cow<'a, Value>> {
    match value {
        Value::Instance(instance) if &*instance.class_name == class => {
            instance.fields.get(field_name).ok_or(TreeError::Invalid)
        }
        _ => Err(TreeError::Invalid),
    }
}

fn text(value: &Value) -> TreeResult<String> {
    match value {
        Value::String(text) => Ok(text.to_string()),
        _ => Err(TreeError::Invalid),
    }
}

fn optional_text(value: &Value) -> TreeResult<Option<String>> {
    let value = match value {
        Value::Union(value) => &value.payload,
        value => value,
    };
    match value {
        Value::Unit => Ok(None),
        value => text(value).map(Some),
    }
}

fn read_name(value: &Value) -> TreeResult<Name> {
    Ok(Name {
        qualified: text(field(value, "xml.Name", "qualified")?.as_ref())?,
        local: text(field(value, "xml.Name", "local")?.as_ref())?,
        namespace: optional_text(field(value, "xml.Name", "namespace")?.as_ref())?,
    })
}

fn read_list<T>(value: &Value, read: impl Fn(&Value) -> TreeResult<T>) -> TreeResult<Vec<T>> {
    let Value::Vec(values) = value else {
        return Err(TreeError::Invalid);
    };
    values
        .elements
        .iter()
        .map(|value| read(value.as_ref()))
        .collect()
}

fn read_start(value: &Value) -> TreeResult<StartElement> {
    let attributes = read_list(
        field(value, "xml.StartElement", "attributes")?.as_ref(),
        |attribute| {
            Ok(Attribute {
                name: read_name(field(attribute, "xml.Attribute", "name")?.as_ref())?,
                value: text(field(attribute, "xml.Attribute", "value")?.as_ref())?,
            })
        },
    )?;
    let namespaces = read_list(
        field(value, "xml.StartElement", "namespaces")?.as_ref(),
        |namespace| {
            Ok(NamespaceBinding {
                prefix: optional_text(
                    field(namespace, "xml.NamespaceBinding", "prefix")?.as_ref(),
                )?,
                uri: text(field(namespace, "xml.NamespaceBinding", "uri")?.as_ref())?,
            })
        },
    )?;
    Ok(StartElement {
        name: read_name(field(value, "xml.StartElement", "name")?.as_ref())?,
        attributes,
        namespaces,
    })
}

fn read_element(value: &Value, depth: usize) -> TreeResult<Element> {
    if depth >= MAX_DEPTH {
        return Err(TreeError::Depth);
    }
    let children = read_list(field(value, "xml.Element", "children")?.as_ref(), |child| {
        let Value::EnumVariant(child) = child else {
            return Err(TreeError::Invalid);
        };
        if &*child.enum_name != "xml.Node" || child.payloads.len() != 1 {
            return Err(TreeError::Invalid);
        }
        let payload = &child.payloads[0];
        match &*child.variant_name {
            "Element" => read_element(payload, depth + 1).map(Node::Element),
            "Text" => text(payload).map(Node::Text),
            _ => Err(TreeError::Invalid),
        }
    })?;
    Ok(Element {
        tag: read_start(field(value, "xml.Element", "tag")?.as_ref())?,
        children,
    })
}

#[cfg(test)]
#[path = "xml_host_tests.rs"]
mod tests;
