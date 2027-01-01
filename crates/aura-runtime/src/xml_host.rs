//! Aura values and hosts for the streaming XML codec.

use std::ffi::c_void;
use std::sync::Mutex;

use aura_core::types::Type;
use aura_format_codecs::host_names::XML;

use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::native_runtime::FieldRead;
use crate::runtime_value::{
    optional_named, optional_str_value, result_err, result_ok, EnumVariantValue, FfiHandleValue,
    InstanceFields, InstanceValue, ListElements, RuntimeName, Value, VecValue,
};
use crate::xml_codec::{
    self, Attribute, Element, ErrorKind, Event, Name, NamespaceBinding, Node, StartElement,
    TreeError,
};
use crate::xml_file;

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
    let handle = FfiHandleValue::owned(XML.reader_handle.into(), pointer, Some(drop_reader))
        .expect("Box supplies a non-null pointer");
    Ok(Value::FfiHandle(handle))
}

pub(crate) fn xml_next(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [Value::FfiHandle(handle)] = args.as_slice() else {
        return Err(Diagnostic::new("`xml.Reader.next` expects an XML reader"));
    };
    let pointer = handle.as_ptr().cast::<Reader>();
    if handle.type_name() != XML.reader_handle || pointer.is_null() {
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
        Ok(event) => result_ok(optional_named(XML.event, event.map(event_value))),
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
        return Ok(optional_named(XML.element, None));
    }
    if path
        .elements
        .iter()
        .any(|name| !matches!(name.as_ref(), Value::String(_)))
    {
        return Err(Diagnostic::new("`xml.find` expects a list of child names"));
    }
    let found = find_child(element, &path.elements, 0);
    Ok(optional_named(XML.element, found))
}

fn find_child(value: &Value, path: &ListElements, index: usize) -> Option<Value> {
    let Some(name) = path.get(index) else {
        return Some(value.clone());
    };
    let Value::String(name) = name.as_ref() else {
        return None;
    };
    let children = field(value, XML.element, "children").ok()?;
    let Value::Vec(children) = children.as_ref() else {
        return None;
    };
    children.elements.iter().find_map(|child| {
        let Value::EnumVariant(child) = child.as_ref() else {
            return None;
        };
        if &*child.enum_name != XML.node || &*child.variant_name != "Element" {
            return None;
        }
        let element = child.single_payload()?;
        let tag = field(element, XML.element, "tag").ok()?;
        let actual = field(tag.as_ref(), XML.start_element, "name").ok()?;
        let qualified = field(actual.as_ref(), XML.name, "qualified").ok()?;
        match qualified.as_ref() {
            Value::String(qualified) if qualified.as_str() == name.as_str() => {
                find_child(element, path, index + 1)
            }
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
        XML.error,
        variant,
        vec![
            Value::Int(IntegerValue::from_u64(error.offset)),
            Value::string(error.message),
        ],
    ))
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
        XML.name,
        [
            ("qualified", Value::string(name.qualified)),
            ("local", Value::string(name.local)),
            ("namespace", optional_str_value(name.namespace)),
        ],
    )
}

fn start_value(tag: StartElement) -> Value {
    let attributes = list(
        XML.attribute,
        tag.attributes.into_iter().map(|attribute| {
            instance(
                XML.attribute,
                [
                    ("name", name_value(attribute.name)),
                    ("value", Value::string(attribute.value)),
                ],
            )
        }),
    );
    let namespaces = list(
        XML.namespace_binding,
        tag.namespaces.into_iter().map(|namespace| {
            instance(
                XML.namespace_binding,
                [
                    ("prefix", optional_str_value(namespace.prefix)),
                    ("uri", Value::string(namespace.uri)),
                ],
            )
        }),
    );
    instance(
        XML.start_element,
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
    enum_value(XML.event, variant, vec![value])
}

fn element_value(element: Element) -> Value {
    let children = list(
        XML.node,
        element.children.into_iter().map(|child| {
            let (variant, payload) = match child {
                Node::Element(element) => ("Element", element_value(element)),
                Node::Text(text) => ("Text", Value::string(text)),
            };
            enum_value(XML.node, variant, vec![payload])
        }),
    );
    instance(
        XML.element,
        [("tag", start_value(element.tag)), ("children", children)],
    )
}

type TreeResult<T> = std::result::Result<T, TreeError>;

fn field<'a>(value: &'a Value, class: &str, field_name: &str) -> TreeResult<FieldRead<'a>> {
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
        qualified: text(field(value, XML.name, "qualified")?.as_ref())?,
        local: text(field(value, XML.name, "local")?.as_ref())?,
        namespace: optional_text(field(value, XML.name, "namespace")?.as_ref())?,
    })
}

fn list_elements(value: &Value) -> TreeResult<&ListElements> {
    match value {
        Value::Vec(values) => Ok(&values.elements),
        _ => Err(TreeError::Invalid),
    }
}

fn read_start(value: &Value) -> TreeResult<StartElement> {
    let name = read_name(field(value, XML.start_element, "name")?.as_ref())?;
    let attributes = field(value, XML.start_element, "attributes")?;
    let namespaces = field(value, XML.start_element, "namespaces")?;
    let mut attributes = list_elements(attributes.as_ref())?.iter().map(|attribute| {
        let attribute = attribute.as_ref();
        Ok(Attribute {
            name: read_name(field(attribute, XML.attribute, "name")?.as_ref())?,
            value: text(field(attribute, XML.attribute, "value")?.as_ref())?,
        })
    });
    let mut namespaces = list_elements(namespaces.as_ref())?.iter().map(|namespace| {
        let namespace = namespace.as_ref();
        Ok(NamespaceBinding {
            prefix: optional_text(field(namespace, XML.namespace_binding, "prefix")?.as_ref())?,
            uri: text(field(namespace, XML.namespace_binding, "uri")?.as_ref())?,
        })
    });
    StartElement::from_parts(name, &mut attributes, &mut namespaces)
}

fn read_element(value: &Value, depth: usize) -> TreeResult<Element> {
    if depth >= MAX_DEPTH {
        return Err(TreeError::Depth);
    }
    let children = field(value, XML.element, "children")?;
    let mut children = list_elements(children.as_ref())?.iter().map(|child| {
        let Value::EnumVariant(child) = child.as_ref() else {
            return Err(TreeError::Invalid);
        };
        if &*child.enum_name != XML.node || child.payloads.len() != 1 {
            return Err(TreeError::Invalid);
        }
        let payload = &child.payloads[0];
        match &*child.variant_name {
            "Element" => read_element(payload, depth + 1).map(Node::Element),
            "Text" => text(payload).map(Node::Text),
            _ => Err(TreeError::Invalid),
        }
    });
    let children = Element::collect_children(&mut children)?;
    Ok(Element {
        tag: read_start(field(value, XML.element, "tag")?.as_ref())?,
        children,
    })
}

#[cfg(test)]
#[path = "xml_host_tests.rs"]
mod tests;
