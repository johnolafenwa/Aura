//! Host adapters for TOML documents with typed values.

use aura_core::types::Type;
use toml_edit::{
    Array, Datetime, DocumentMut, ImDocument, InlineTable, Item, TableLike, Value as TomlValue,
};

use crate::diag::{Diagnostic, Result};
use crate::integer::IntegerValue;
use crate::runtime_value::{
    result_err, result_ok, EnumVariantValue, MapValue, RuntimeName, SharedType, Value, VecValue,
};

const VALUE_TYPE: &str = "toml.Value";
// toml_edit's input parser limits nested arrays and inline tables to 79.
const MAX_NESTING: usize = 80;
const NESTING_ERROR: &str = "TOML nesting exceeds 80 levels";

/// The owned host adapter for a fully typed TOML document.
pub fn host_parse(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [Value::String(text)] = args.as_slice() else {
        return Err(Diagnostic::new("`toml::parse` expects one string"));
    };
    let document = match ImDocument::parse(&**text) {
        Ok(document) => document,
        Err(error) => return Ok(result_err(Value::string(error.to_string()))),
    };
    let value_type = SharedType::named(VALUE_TYPE);
    Ok(
        match table_to_runtime(document.as_table(), &value_type, 0) {
            Some(value) => result_ok(value),
            None => result_err(Value::string(NESTING_ERROR)),
        },
    )
}

/// The owned host adapter for serializing a fully typed TOML document.
pub fn host_dumps(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [Value::Map(value)] = args.as_slice() else {
        return Err(Diagnostic::new("`toml::dumps` expects one table"));
    };
    let document = match table_from_runtime(value, 0) {
        Ok(document) => document,
        Err(DumpError::Document(error)) => return Ok(result_err(Value::string(error))),
        Err(DumpError::Malformed) => {
            return Err(Diagnostic::new(
                "`toml::dumps` received a malformed TOML runtime value",
            ));
        }
    };
    Ok(result_ok(Value::string(
        DocumentMut::from(document.into_table()).to_string(),
    )))
}

fn date_variant(date: &Datetime) -> &'static str {
    match (date.date, date.time, date.offset) {
        (Some(_), Some(_), Some(_)) => "OffsetDateTime",
        (Some(_), Some(_), None) => "LocalDateTime",
        (Some(_), None, None) => "Date",
        _ => "Time",
    }
}

fn table_to_runtime(table: &dyn TableLike, value_type: &SharedType, depth: usize) -> Option<Value> {
    if depth >= MAX_NESTING {
        return None;
    }
    let mut entries = Vec::with_capacity(table.len());
    for (key, item) in table.iter() {
        let depth = depth + 1;
        let value = match item {
            Item::None => continue,
            Item::Value(value) => value_to_runtime(value, value_type, depth)?,
            Item::Table(table) => table_value(table, value_type, depth)?,
            Item::ArrayOfTables(array) if depth < MAX_NESTING => array_value(
                array
                    .iter()
                    .map(|table| table_value(table, value_type, depth + 1))
                    .collect::<Option<_>>()?,
                value_type,
            ),
            Item::ArrayOfTables(_) => return None,
        };
        entries.push((Value::string(key), value));
    }
    Some(Value::Map(MapValue {
        key_type: SharedType::named("str"),
        value_type: value_type.clone(),
        entries: entries.into(),
    }))
}

fn enum_value(variant: &'static str, payload: Value) -> Value {
    Value::EnumVariant(EnumVariantValue {
        enum_name: RuntimeName::from_static(VALUE_TYPE),
        variant_name: RuntimeName::from_static(variant),
        payloads: vec![payload].into(),
    })
}

fn table_value(table: &dyn TableLike, value_type: &SharedType, depth: usize) -> Option<Value> {
    Some(enum_value(
        "Table",
        table_to_runtime(table, value_type, depth)?,
    ))
}

fn array_value(elements: Vec<Value>, value_type: &SharedType) -> Value {
    enum_value(
        "Array",
        Value::Vec(VecValue {
            element_type: value_type.clone(),
            elements: elements.into(),
            str_view: Default::default(),
        }),
    )
}

fn value_to_runtime(value: &TomlValue, value_type: &SharedType, depth: usize) -> Option<Value> {
    Some(match value {
        TomlValue::String(text) => enum_value("String", Value::string(text.value().as_str())),
        TomlValue::Integer(integer) => {
            enum_value("Int", Value::Int(IntegerValue::from_i64(*integer.value())))
        }
        TomlValue::Float(float) => enum_value("Float", Value::Float(*float.value())),
        TomlValue::Boolean(boolean) => enum_value("Bool", Value::Bool(*boolean.value())),
        TomlValue::Datetime(date) => enum_value(
            date_variant(date.value()),
            Value::string(date.value().to_string()),
        ),
        TomlValue::Array(array) if depth < MAX_NESTING => array_value(
            array
                .iter()
                .map(|value| value_to_runtime(value, value_type, depth + 1))
                .collect::<Option<_>>()?,
            value_type,
        ),
        TomlValue::Array(_) => return None,
        TomlValue::InlineTable(table) => table_value(table, value_type, depth)?,
    })
}

enum DumpError {
    Document(String),
    Malformed,
}

fn check_nesting(depth: usize) -> std::result::Result<(), DumpError> {
    if depth < MAX_NESTING {
        Ok(())
    } else {
        Err(DumpError::Document(NESTING_ERROR.to_owned()))
    }
}

fn named_type(ty: &Type, name: &str) -> bool {
    matches!(ty, Type::Named(actual, args) if actual == name && args.is_empty())
}

fn table_from_runtime(
    table: &MapValue,
    depth: usize,
) -> std::result::Result<InlineTable, DumpError> {
    check_nesting(depth)?;
    if !named_type(&table.key_type, "str") || !named_type(&table.value_type, VALUE_TYPE) {
        return Err(DumpError::Malformed);
    }
    let mut document = InlineTable::new();
    for (key, value) in table.entries.iter() {
        let Value::String(key) = key else {
            return Err(DumpError::Malformed);
        };
        document.insert(&**key, value_from_runtime(value, depth + 1)?);
    }
    Ok(document)
}

fn value_from_runtime(value: &Value, depth: usize) -> std::result::Result<TomlValue, DumpError> {
    let Value::EnumVariant(value) = value else {
        return Err(DumpError::Malformed);
    };
    if &*value.enum_name != VALUE_TYPE || value.payloads.len() != 1 {
        return Err(DumpError::Malformed);
    }
    let payload = value.payloads.get(0).ok_or(DumpError::Malformed)?;
    Ok(match (&*value.variant_name, payload.as_ref()) {
        ("String", Value::String(text)) => TomlValue::from(&**text),
        ("Int", Value::Int(integer)) => TomlValue::from(
            integer
                .as_i128()
                .and_then(|integer| i64::try_from(integer).ok())
                .ok_or(DumpError::Malformed)?,
        ),
        ("Float", Value::Float(float)) => TomlValue::from(*float),
        ("Bool", Value::Bool(boolean)) => TomlValue::from(*boolean),
        ("Date" | "Time" | "LocalDateTime" | "OffsetDateTime", Value::String(text)) => {
            let date = text
                .parse::<Datetime>()
                .ok()
                .filter(|date| date_variant(date) == &*value.variant_name)
                .ok_or_else(|| {
                    DumpError::Document(format!("invalid TOML {} value", value.variant_name))
                })?;
            TomlValue::from(date)
        }
        ("Array", Value::Vec(array)) if named_type(&array.element_type, VALUE_TYPE) => {
            check_nesting(depth)?;
            let mut values = Array::new();
            for element in array.elements.iter() {
                values.push(value_from_runtime(&element, depth + 1)?);
            }
            TomlValue::from(values)
        }
        ("Table", Value::Map(table)) => TomlValue::from(table_from_runtime(table, depth)?),
        _ => return Err(DumpError::Malformed),
    })
}
