//! Runtime adapters for the YAML document codec.

use aura_core::types::Type;

use crate::diag::{Diagnostic, Result};
use crate::runtime_value::{
    json_array_metadata_is_exact, json_value_to_runtime, result_err, result_ok,
    runtime_value_to_json, Value, VecValue,
};
use crate::yaml_codec::{self, Encoder};

fn input_text<'a>(args: &'a [Value], name: &str) -> Result<&'a str> {
    match args {
        [Value::String(text)] => Ok(text),
        _ => Err(Diagnostic::new(format!(
            "`yaml::{name}` expects one string"
        ))),
    }
}

fn error_value(error: impl ToString) -> Value {
    result_err(Value::string(error.to_string()))
}

/// Read one YAML document as a runtime `json.Value`.
pub fn host_load(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let mut documents = match yaml_codec::load_all(input_text(&args, "load")?) {
        Ok(documents) => documents,
        Err(error) => return Ok(error_value(error)),
    };
    if documents.len() != 1 {
        return Ok(error_value("YAML: expected exactly one document"));
    }
    let value = documents.pop().expect("the document count is one");
    Ok(result_ok(json_value_to_runtime(value)?))
}

/// Read a YAML stream as a runtime `list[json.Value]`.
pub fn host_load_all(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let documents = match yaml_codec::load_all(input_text(&args, "load_all")?) {
        Ok(documents) => documents,
        Err(error) => return Ok(error_value(error)),
    };
    let values = documents
        .into_iter()
        .map(json_value_to_runtime)
        .collect::<Result<Vec<_>>>()?;
    Ok(result_ok(Value::Vec(VecValue::new(
        Type::named("json.Value"),
        values.into(),
    ))))
}

/// Write one runtime `json.Value` as a YAML document.
pub fn host_dump(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [value] = args.as_slice() else {
        return Err(Diagnostic::new("`yaml::dump` expects one `json.Value`"));
    };
    let value = runtime_value_to_json(value)?;
    match yaml_codec::dump_all(&[value]) {
        Ok(text) => Ok(result_ok(Value::string(text))),
        Err(error) => Ok(error_value(error)),
    }
}

/// Write a runtime `list[json.Value]` as a YAML stream.
pub fn host_dump_all(args: Vec<Value>, _program_args: Option<&[String]>) -> Result<Value> {
    let [Value::Vec(values)] = args.as_slice() else {
        return Err(Diagnostic::new(
            "`yaml::dump_all` expects one list of JSON values",
        ));
    };
    if !json_array_metadata_is_exact(values) {
        return Err(Diagnostic::new(
            "`yaml::dump_all` expects a `list[json.Value]`",
        ));
    }
    let mut encoder = Encoder::default();
    for value in values.elements.iter() {
        let value = runtime_value_to_json(&value)?;
        if let Err(error) = encoder.document(&value) {
            return Ok(error_value(error));
        }
    }
    Ok(result_ok(Value::string(encoder.finish())))
}

#[cfg(test)]
#[path = "yaml_host_tests.rs"]
mod tests;
