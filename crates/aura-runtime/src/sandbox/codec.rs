//! How a value crosses between a program and its sandbox.
//!
//! The compiler sends the types of the call along with it. Both sides walk
//! a value by its type, so the bytes carry no types of their own, and the
//! caller builds a result only in the shape its own program declared. The
//! bytes of a result come from code the caller does not trust: every
//! length, tag and number in them is checked here before it is used.

use std::collections::BTreeMap;
use std::sync::Arc;

use aura_core::integer::{IntegerKind, IntegerRepresentation, IntegerValue};
use aura_core::types::{substitute_type_in_context, Type};
use serde::{Deserialize, Serialize};

use crate::collection_index::hash_value;
use crate::runtime_value::{
    nominal_runtime_base_name, shared_union_value, ArrayStorage, ArrayValue, DictEntries,
    EnumVariantValue, InstanceFields, InstanceValue, ListElements, MapValue, RuntimeName,
    SetElements, SetValue, TupleValue, Value, VecValue,
};

/// The deepest value that crosses. A task has a small stack, and to compare,
/// copy or print a value walks it recursively. The caller has to survive all
/// of that with whatever the process sends.
pub(super) const MAX_DEPTH: usize = 200;

/// The most memory the caller builds one result in. A value takes more
/// memory than its bytes on the wire, and one of an empty class takes none
/// there.
const MAX_MEMORY: usize = 1 << 30;

/// The most work spent on comparing keys that hash alike. A process could
/// send a set made of only those, which takes the square of its size.
const MAX_COMPARED: usize = 1 << 24;

/// The types of one sandboxed call, and what the classes and enums they
/// reach are made of.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallTypes {
    pub params: Vec<Type>,
    pub result: Type,
    pub classes: BTreeMap<String, ClassShape>,
    pub enums: BTreeMap<String, EnumShape>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassShape {
    pub type_params: Vec<String>,
    pub fields: Vec<(String, Type)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnumShape {
    pub type_params: Vec<String>,
    pub variants: Vec<(String, Vec<Type>)>,
}

type Outcome<T> = Result<T, String>;

fn substitutions(params: &[String], args: &[Type]) -> std::collections::HashMap<String, Type> {
    params.iter().cloned().zip(args.iter().cloned()).collect()
}

fn substitute_type(ty: &Type, types: &std::collections::HashMap<String, Type>) -> Type {
    substitute_type_in_context(ty, types, None)
}

fn mismatch(ty: &Type) -> String {
    format!("a value does not have its declared type `{ty}`")
}

impl CallTypes {
    pub fn encode(&self, value: &Value, ty: &Type) -> Outcome<Vec<u8>> {
        let mut out = Vec::new();
        self.write(value, ty, &mut out, 0)?;
        Ok(out)
    }

    pub fn decode(&self, bytes: &[u8], ty: &Type) -> Outcome<Value> {
        let mut input = Input {
            bytes,
            memory_left: MAX_MEMORY,
            compares_left: MAX_COMPARED,
            unions: Vec::new(),
        };
        let value = self.read(&mut input, ty, 0)?;
        if !input.bytes.is_empty() {
            return Err("the value has bytes left over".to_string());
        }
        Ok(value)
    }

    fn write(&self, value: &Value, ty: &Type, out: &mut Vec<u8>, depth: usize) -> Outcome<()> {
        if depth > MAX_DEPTH {
            return Err(format!(
                "a value is nested more than {MAX_DEPTH} levels deep"
            ));
        }
        let depth = depth + 1;
        match (ty, value) {
            (Type::Unit, _) => {}
            (Type::Tuple(types), Value::Tuple(tuple)) if types.len() == tuple.elements.len() => {
                for (ty, element) in types.iter().zip(&tuple.elements) {
                    self.write(element, ty, out, depth)?;
                }
            }
            (Type::Union(union), Value::Union(held)) => {
                // Members are matched by type: the value's own union may
                // list them in another order.
                let held_type = match &*held.union_type {
                    Type::Union(held_union) => held_union.members.get(held.member_index),
                    _ => None,
                };
                let index = held_type
                    .and_then(|held| union.members.iter().position(|member| member == held))
                    .or((held.member_index < union.members.len()).then_some(held.member_index))
                    .ok_or_else(|| mismatch(ty))?;
                write_len(out, index);
                self.write(&held.payload, &union.members[index], out, depth)?;
            }
            (Type::Named(name, args), value) => {
                self.write_named(value, ty, name, args, out, depth)?;
            }
            _ => return Err(mismatch(ty)),
        }
        Ok(())
    }

    fn write_named(
        &self,
        value: &Value,
        ty: &Type,
        name: &str,
        args: &[Type],
        out: &mut Vec<u8>,
        depth: usize,
    ) -> Outcome<()> {
        if let Some(kind) = IntegerKind::from_runtime_type_name(name) {
            let Value::Int(integer) = value else {
                return Err(mismatch(ty));
            };
            let bits = match integer.representation() {
                IntegerRepresentation::Signed(value) => value as u128,
                IntegerRepresentation::Unsigned(value) => value,
            };
            out.extend_from_slice(&bits.to_le_bytes()[..kind.bit_width() as usize / 8]);
            return Ok(());
        }
        match (name, value) {
            ("float32" | "float64", Value::Float(float)) => {
                out.extend_from_slice(&float.to_bits().to_le_bytes());
            }
            ("bool", Value::Bool(flag)) => out.push(u8::from(*flag)),
            ("str", Value::String(text)) => write_bytes(out, text.as_str().as_bytes()),
            ("Duration", Value::Duration(nanoseconds)) => {
                out.extend_from_slice(&nanoseconds.to_le_bytes());
            }
            ("list", Value::Vec(list)) => {
                let [element] = args else {
                    return Err(mismatch(ty));
                };
                if let Some(bytes) = list.elements.as_uint8() {
                    write_bytes(out, bytes);
                    return Ok(());
                }
                write_len(out, list.elements.len());
                for item in list.elements.iter() {
                    self.write(&item, element, out, depth)?;
                }
            }
            ("set", Value::Set(set)) => {
                let [element] = args else {
                    return Err(mismatch(ty));
                };
                write_len(out, set.elements.len());
                for item in set.elements.iter() {
                    self.write(item, element, out, depth)?;
                }
            }
            ("dict", Value::Map(map)) => {
                let [key, item] = args else {
                    return Err(mismatch(ty));
                };
                write_len(out, map.entries.len());
                for (entry_key, entry_value) in map.entries.iter() {
                    self.write(entry_key, key, out, depth)?;
                    self.write(entry_value, item, out, depth)?;
                }
            }
            ("Array", Value::Array(array)) => write_array(array, out)?,
            (_, Value::Instance(instance)) => {
                let class = self.classes.get(name).ok_or_else(|| mismatch(ty))?;
                let types = substitutions(&class.type_params, args);
                for (field, field_type) in &class.fields {
                    let field_value = instance.fields.get(field).ok_or_else(|| mismatch(ty))?;
                    let field_type = substitute_type(field_type, &types);
                    self.write(&field_value, &field_type, out, depth)?;
                }
            }
            (_, Value::EnumVariant(variant)) => {
                let shape = self.enums.get(name).ok_or_else(|| mismatch(ty))?;
                let types = substitutions(&shape.type_params, args);
                let index = shape
                    .variants
                    .iter()
                    .position(|(candidate, _)| *candidate == *variant.variant_name.as_str())
                    .ok_or_else(|| mismatch(ty))?;
                write_len(out, index);
                for (at, payload_type) in shape.variants[index].1.iter().enumerate() {
                    let payload = variant.payloads.get(at).ok_or_else(|| mismatch(ty))?;
                    let payload_type = substitute_type(payload_type, &types);
                    self.write(&payload, &payload_type, out, depth)?;
                }
            }
            _ => return Err(mismatch(ty)),
        }
        Ok(())
    }

    fn read(&self, input: &mut Input<'_>, ty: &Type, depth: usize) -> Outcome<Value> {
        if depth > MAX_DEPTH {
            return Err(format!(
                "a value is nested more than {MAX_DEPTH} levels deep"
            ));
        }
        input.charge(size_of::<Value>())?;
        let depth = depth + 1;
        match ty {
            Type::Unit => Ok(Value::Unit),
            Type::Tuple(types) => {
                input.charge(types.len() * size_of::<Type>())?;
                Ok(Value::Tuple(TupleValue {
                    element_types: types.clone(),
                    elements: types
                        .iter()
                        .map(|ty| self.read(input, ty, depth))
                        .collect::<Outcome<_>>()?,
                }))
            }
            Type::Union(union) => {
                let index = input.len()?;
                let member = union.members.get(index).ok_or_else(|| mismatch(ty))?;
                let payload = self.read(input, member, depth)?;
                Ok(shared_union_value(input.union(ty), index, payload))
            }
            Type::Named(name, args) => self.read_named(input, ty, name, args, depth),
            _ => Err(mismatch(ty)),
        }
    }

    fn read_named(
        &self,
        input: &mut Input<'_>,
        ty: &Type,
        name: &str,
        args: &[Type],
        depth: usize,
    ) -> Outcome<Value> {
        if let Some(kind) = IntegerKind::from_runtime_type_name(name) {
            let width = kind.bit_width() as usize / 8;
            let bytes = input.take(width)?;
            let negative = kind.is_signed() && bytes[width - 1] & 0x80 != 0;
            let mut wide = [if negative { 0xff } else { 0 }; 16];
            wide[..width].copy_from_slice(bytes);
            let value = if kind.is_signed() {
                IntegerValue::from_typed_signed(i128::from_le_bytes(wide), kind)
            } else {
                IntegerValue::from_typed_unsigned(u128::from_le_bytes(wide), kind)
            };
            return value.map(Value::Int).ok_or_else(|| mismatch(ty));
        }
        match (name, args) {
            ("float64", []) => Ok(Value::Float(f64::from_bits(input.word()?))),
            // A `float32` is kept rounded, so a value that is not is wrong.
            ("float32", []) => Ok(Value::Float(
                f64::from(f64::from_bits(input.word()?) as f32),
            )),
            ("bool", []) => match input.take(1)?[0] {
                0 => Ok(Value::Bool(false)),
                1 => Ok(Value::Bool(true)),
                _ => Err(mismatch(ty)),
            },
            ("str", []) => {
                let bytes = input.byte_string()?;
                input.charge(bytes.len())?;
                let text = std::str::from_utf8(bytes).map_err(|_| mismatch(ty))?;
                Ok(Value::string(text))
            }
            ("Duration", []) => {
                let bytes = input.take(16)?;
                let mut wide = [0; 16];
                wide.copy_from_slice(bytes);
                Ok(Value::Duration(i128::from_le_bytes(wide)))
            }
            ("list", [element]) => {
                let elements = if *element == Type::named("uint8") {
                    ListElements::from_uint8(input.byte_string()?.to_vec())
                } else {
                    let count = input.count()?;
                    let mut elements = Vec::new();
                    for _ in 0..count {
                        elements.push(self.read(input, element, depth)?);
                    }
                    let mut list = ListElements::from(elements);
                    if *element == Type::named("float32") {
                        list.narrow_to_float32();
                    }
                    list
                };
                Ok(Value::Vec(VecValue::new(element.clone(), elements)))
            }
            ("set", [element]) => {
                let count = input.count()?;
                let mut elements = SetElements::new();
                let mut keys = Keys::default();
                for _ in 0..count {
                    let before = input.bytes.len();
                    let item = self.read(input, element, depth)?;
                    keys.add(&item, before, input)?;
                    if elements.contains_key(&item) {
                        return Err(mismatch(ty));
                    }
                    elements.push_new(item);
                }
                Ok(Value::Set(SetValue {
                    element_type: element.clone().into(),
                    elements,
                }))
            }
            ("dict", [key_type, value_type]) => {
                let count = input.count()?;
                let mut entries = DictEntries::new();
                let mut keys = Keys::default();
                for _ in 0..count {
                    let before = input.bytes.len();
                    let key = self.read(input, key_type, depth)?;
                    keys.add(&key, before, input)?;
                    let value = self.read(input, value_type, depth)?;
                    if entries.contains_key(&key) {
                        return Err(mismatch(ty));
                    }
                    entries.push_new((key, value));
                }
                Ok(Value::Map(MapValue {
                    key_type: key_type.clone().into(),
                    value_type: value_type.clone().into(),
                    entries,
                }))
            }
            ("Array", [element]) => read_array(input, element),
            _ => self.read_nominal(input, ty, name, args, depth),
        }
    }

    fn read_nominal(
        &self,
        input: &mut Input<'_>,
        ty: &Type,
        name: &str,
        args: &[Type],
        depth: usize,
    ) -> Outcome<Value> {
        let base = nominal_runtime_base_name(name);
        if let Some(class) = self.classes.get(name) {
            let types = substitutions(&class.type_params, args);
            let mut fields = BTreeMap::new();
            input.charge(FIELDS_NODE * (1 + class.fields.len() / 6))?;
            for (field, field_type) in &class.fields {
                input.charge(field.len())?;
                let field_type = substitute_type(field_type, &types);
                fields.insert(field.clone(), self.read(input, &field_type, depth)?);
            }
            return Ok(Value::Instance(InstanceValue {
                class_name: RuntimeName::from(base),
                fields: InstanceFields::Map(fields),
            }));
        }
        let shape = self.enums.get(name).ok_or_else(|| mismatch(ty))?;
        let types = substitutions(&shape.type_params, args);
        let index = input.len()?;
        let (variant, payload_types) = shape.variants.get(index).ok_or_else(|| mismatch(ty))?;
        let payloads = payload_types
            .iter()
            .map(|payload| self.read(input, &substitute_type(payload, &types), depth))
            .collect::<Outcome<Vec<_>>>()?;
        Ok(Value::EnumVariant(EnumVariantValue {
            enum_name: RuntimeName::from(base),
            variant_name: RuntimeName::from(variant.as_str()),
            payloads: payloads.into(),
        }))
    }
}

fn write_len(out: &mut Vec<u8>, len: usize) {
    out.extend_from_slice(&(len as u64).to_le_bytes());
}

fn write_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    write_len(out, bytes.len());
    out.extend_from_slice(bytes);
}

fn write_array(array: &ArrayValue, out: &mut Vec<u8>) -> Outcome<()> {
    let elements = array.elements().map_err(|error| error.message)?;
    write_len(out, array.shape.len());
    for size in array.shape.iter() {
        write_len(out, *size);
    }
    match &*elements {
        ArrayStorage::Int32(values) => values
            .iter()
            .for_each(|value| out.extend_from_slice(&value.to_le_bytes())),
        ArrayStorage::Int64(values) => values
            .iter()
            .for_each(|value| out.extend_from_slice(&value.to_le_bytes())),
        ArrayStorage::Float32(values) => values
            .iter()
            .for_each(|value| out.extend_from_slice(&value.to_le_bytes())),
        ArrayStorage::Float64(values) => values
            .iter()
            .for_each(|value| out.extend_from_slice(&value.to_le_bytes())),
        ArrayStorage::Bool(values) => values.iter().for_each(|value| out.push(u8::from(*value))),
    }
    Ok(())
}

fn read_array(input: &mut Input<'_>, element: &Type) -> Outcome<Value> {
    let bad = || "an `Array` does not match its shape".to_string();
    let rank = input.count()?;
    let shape = (0..rank)
        .map(|_| input.len())
        .collect::<Outcome<Vec<_>>>()?;
    let count = shape
        .iter()
        .try_fold(1usize, |count, size| count.checked_mul(*size))
        .ok_or_else(bad)?;
    let Type::Named(name, _) = element else {
        return Err(bad());
    };
    macro_rules! numbers {
        ($number:ty, $form:ident) => {{
            let width = std::mem::size_of::<$number>();
            let bytes = input.take(count.checked_mul(width).ok_or_else(bad)?)?;
            let values = bytes
                .chunks_exact(width)
                .map(|chunk| <$number>::from_le_bytes(chunk.try_into().expect("an exact chunk")))
                .collect::<Vec<_>>();
            ArrayStorage::$form(values.into())
        }};
    }
    let storage = match name.as_str() {
        "int32" => numbers!(i32, Int32),
        "int64" => numbers!(i64, Int64),
        "float32" => numbers!(f32, Float32),
        "float64" => numbers!(f64, Float64),
        "bool" => {
            let bytes = input.take(count)?;
            if bytes.iter().any(|byte| *byte > 1) {
                return Err(bad());
            }
            ArrayStorage::Bool(
                bytes
                    .iter()
                    .map(|byte| *byte == 1)
                    .collect::<Vec<_>>()
                    .into(),
            )
        }
        _ => return Err(bad()),
    };
    ArrayValue::new(shape.into_boxed_slice(), storage)
        .map(Value::Array)
        .map_err(|error| error.message)
}

/// What the map of a class's fields takes for the first few of them, and
/// for each few more.
const FIELDS_NODE: usize = 11 * (size_of::<String>() + size_of::<Value>());

/// The bytes not read yet, and what is left of the limits.
struct Input<'a> {
    bytes: &'a [u8],
    memory_left: usize,
    compares_left: usize,
    /// The unions read so far: every value of one shares its type.
    unions: Vec<Arc<Type>>,
}

/// How often each hash came up among the keys of one collection.
#[derive(Default)]
struct Keys(std::collections::HashMap<u64, usize>);

impl Keys {
    /// Counts what it takes to compare `key`, which began with `before`
    /// bytes left, with the keys that hash alike.
    fn add(&mut self, key: &Value, before: usize, input: &mut Input<'_>) -> Outcome<()> {
        let alike = self.0.entry(hash_value(key)).or_default();
        let size = 1 + (before - input.bytes.len()) / 8;
        input.compares_left = alike
            .checked_mul(size)
            .and_then(|work| input.compares_left.checked_sub(work))
            .ok_or("too many keys of a set or a dict are alike")?;
        *alike += 1;
        Ok(())
    }
}

impl<'a> Input<'a> {
    fn charge(&mut self, bytes: usize) -> Outcome<()> {
        self.memory_left = self.memory_left.checked_sub(bytes).ok_or_else(|| {
            format!(
                "the value takes more than {} MiB of memory",
                MAX_MEMORY >> 20
            )
        })?;
        Ok(())
    }

    fn union(&mut self, ty: &Type) -> Arc<Type> {
        if let Some(union) = self.unions.iter().find(|union| ***union == *ty) {
            return union.clone();
        }
        self.unions.push(Arc::new(ty.clone()));
        self.unions[self.unions.len() - 1].clone()
    }

    fn take(&mut self, len: usize) -> Outcome<&'a [u8]> {
        if len > self.bytes.len() {
            return Err("the value ends early".to_string());
        }
        let (head, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        Ok(head)
    }

    fn word(&mut self) -> Outcome<u64> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes(bytes.try_into().expect("eight bytes")))
    }

    fn len(&mut self) -> Outcome<usize> {
        usize::try_from(self.word()?).map_err(|_| "a length is too large".to_string())
    }

    /// How many elements follow. Elements of `None` take no bytes, so a
    /// count is held to the bytes left or to a small number: a few bytes
    /// cannot ask for billions of elements.
    fn count(&mut self) -> Outcome<usize> {
        const EMPTY_ELEMENTS: usize = 1 << 20;
        let count = self.len()?;
        if count > self.bytes.len().max(EMPTY_ELEMENTS) {
            return Err("a length is too large".to_string());
        }
        Ok(count)
    }

    fn byte_string(&mut self) -> Outcome<&'a [u8]> {
        let len = self.len()?;
        self.take(len)
    }
}

#[cfg(test)]
#[path = "codec_tests.rs"]
mod tests;
