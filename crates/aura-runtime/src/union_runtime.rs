//! Structural union identity shared by the MIR interpreter and the direct
//! backend (ADR-0052 A7).
//!
//! Generic function bodies execute once for every specialization, so a union
//! value built inside such a body carries the symbolic union it was written
//! with (`V | None`), while a concrete caller tests the same value against its
//! specialized union (`int64 | None`). Rather than converting values at every
//! boundary, each union operation aligns the value to the union named by the
//! instruction: the active member is identified by its concrete type (a
//! concrete member of the value's union, or the runtime type of the payload
//! when that member is a type parameter), that identity is located in the
//! instruction's union (a concrete member by identity, otherwise the member
//! that is a type parameter), and the value is retagged to that layout. A
//! payload is never itself a union value: injecting a union-typed `V` payload
//! flattens it into the destination without a phantom outer tag. Any active
//! member that the instruction's union cannot admit is rejected, so forged or
//! mismatched MIR still fails closed.

use crate::native_runtime::UnionPayload;
use crate::runtime_value::{UnionValue, Value};
use aura_core::types::{Type, UnionType};
use std::sync::Arc;

/// How a value must change to take the layout of a target union.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnionAlignment {
    /// The value already carries the target union.
    Exact,
    /// The value is a union whose active member sits at this target index.
    Retag(usize),
    /// The value is a bare member value that becomes this target member.
    Lift(usize),
}

fn is_erased_trait_object(ty: &Type) -> bool {
    matches!(ty, Type::TypeParam(name) if name.starts_with("dyn "))
}

fn is_type_param(ty: &Type) -> bool {
    matches!(ty, Type::TypeParam(name) if !name.starts_with("dyn "))
}

/// Backend-independent runtime type of a value, used to identify payloads
/// stored behind a type-parameter member.
pub fn runtime_member_type(value: &Value) -> Option<Type> {
    match value {
        Value::Union(union) => member_identity(&Value::Union(union.clone())),
        Value::Int(value) => Some(Type::named(value.runtime_type_name().unwrap_or("int64"))),
        Value::Float(_) => Some(Type::named("float64")),
        Value::Bool(_) => Some(Type::named("bool")),
        Value::String(_) => Some(Type::named("str")),
        Value::Tuple(tuple) => Some(Type::Tuple(tuple.element_types.to_vec())),
        Value::Vec(vector) => Some(Type::Named(
            "list".to_string(),
            vec![Type::clone(&vector.element_type)],
        )),
        Value::Array(array) => Some(Type::Named("Array".to_string(), vec![array.element_type()])),
        Value::Set(set) => Some(Type::Named(
            "set".to_string(),
            vec![Type::clone(&set.element_type)],
        )),
        Value::Map(map) => Some(Type::Named(
            "dict".to_string(),
            vec![Type::clone(&map.key_type), Type::clone(&map.value_type)],
        )),
        Value::Duration(_) => Some(Type::named("Duration")),
        Value::Rng(_) => Some(Type::named("random.Rng")),
        Value::CollectionStore(_) => Some(Type::named("collections.__Store")),
        Value::Generator(_) => Some(Type::named("iter.GeneratorHandle")),
        Value::TraitObject(object) => Some(Type::clone(&object.held)),
        Value::Range(_) => Some(Type::named("Range")),
        Value::Function(function) => Some(function.signature.clone()),
        Value::Unit => Some(Type::Unit),
        Value::FfiHandle(handle) => Some(Type::named(handle.type_name())),
        Value::Instance(instance) => Some(Type::named(&instance.class_name)),
        Value::EnumVariant(variant) => Some(Type::named(variant.enum_name.as_str())),
        _ => None,
    }
}

fn active_concrete_key(value: &Value) -> Option<&str> {
    let Value::Union(union) = value else {
        return None;
    };
    let Type::Union(own) = &*union.union_type else {
        return None;
    };
    let member = own.members.get(union.member_index)?;
    if is_type_param(member) {
        return None;
    }
    own.keys.get(union.member_index).map(String::as_str)
}

/// Locates `candidate` among the concrete (non-type-parameter) members of
/// `target`. Prefers an exact member or canonical-key match in `target`'s
/// defining module, falling back to one-sided module qualification only when
/// it identifies a single concrete member unambiguously.
fn concrete_member_index(target: &UnionType, candidate: &Type) -> Option<usize> {
    let candidate_key = (!target.module_name.is_empty())
        .then(|| candidate.canonical_key(&target.module_name, &std::collections::BTreeMap::new()));
    if let Some(index) = target.members.iter().enumerate().position(|(i, member)| {
        !is_type_param(member)
            && (member == candidate
                || candidate_key
                    .as_deref()
                    .zip(target.keys.get(i).map(String::as_str))
                    .is_some_and(|(left, right)| left == right))
    }) {
        return Some(index);
    }
    let matches = target
        .members
        .iter()
        .enumerate()
        .filter_map(|(i, member)| {
            (!is_type_param(member) && member_matches(candidate, member)).then_some(i)
        })
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [single] => Some(*single),
        _ => None,
    }
}

/// Active-member equality between two values of which at least one is a
/// union: the active member identities must match and the payloads must be
/// equal. Different tags are unequal even when the payloads coincide.
pub fn union_values_equal(left: &Value, right: &Value) -> bool {
    fn payload(value: &Value) -> &Value {
        match value {
            Value::Union(union) => &union.payload,
            other => other,
        }
    }
    match (active_concrete_key(left), active_concrete_key(right)) {
        (Some(left_key), Some(right_key)) => {
            return left_key == right_key && payload(left) == payload(right);
        }
        (Some(_), None) => {
            if let (Value::Union(union), Some(right_identity)) = (left, member_identity(right)) {
                if let Type::Union(own) = &*union.union_type {
                    return concrete_member_index(own, &right_identity) == Some(union.member_index)
                        && payload(left) == payload(right);
                }
            }
        }
        (None, Some(_)) => {
            if let (Some(left_identity), Value::Union(union)) = (member_identity(left), right) {
                if let Type::Union(own) = &*union.union_type {
                    return concrete_member_index(own, &left_identity) == Some(union.member_index)
                        && payload(left) == payload(right);
                }
            }
        }
        (None, None) => {}
    }
    let (Some(left_identity), Some(right_identity)) =
        (member_identity(left), member_identity(right))
    else {
        return false;
    };
    if !member_matches(&left_identity, &right_identity) {
        return false;
    }
    payload(left) == payload(right)
}

/// Whether a value is unit `None` or a union currently holding it.
pub fn is_none_value(value: &Value) -> bool {
    matches!(member_identity(value), Some(Type::Unit))
}

/// The member of its union type that a union value currently holds, as the
/// union type declares it.
pub fn active_member_type(union: &UnionValue) -> Option<&Type> {
    union.union_type.union_members()?.get(union.member_index)
}

/// The concrete identity of the member a value currently holds.
pub fn member_identity(value: &Value) -> Option<Type> {
    match value {
        Value::Union(union) => match active_member_type(union)? {
            member if is_type_param(member) => runtime_member_type(&union.payload),
            member => Some(member.clone()),
        },
        other => runtime_member_type(other),
    }
}

/// Whether a runtime member identity denotes a concrete union member. A
/// runtime class name is unqualified inside its own module while the member
/// type may carry the module prefix, so nominal names compare by their final
/// segment when exactly one side is qualified.
pub fn member_matches(active: &Type, member: &Type) -> bool {
    if active == member {
        return true;
    }
    match (active, member) {
        (Type::Named(left, left_args), Type::Named(right, right_args)) => {
            if left_args != right_args {
                return false;
            }
            let left_qualified = left.contains('.');
            let right_qualified = right.contains('.');
            if left_qualified == right_qualified {
                return false;
            }
            let (qualified, bare) = if left_qualified {
                (left, right)
            } else {
                (right, left)
            };
            qualified
                .rsplit_once('.')
                .is_some_and(|(_, tail)| tail == bare)
        }
        _ => false,
    }
}

/// Plans the alignment of `value` to `target`, or reports why the value's
/// active member is not admissible there.
pub fn plan_union_alignment(
    value: &Value,
    target: &UnionType,
    operation: &str,
) -> Result<UnionAlignment, String> {
    if let Value::Union(union) = value {
        // Union types are equal when their member keys are.
        if matches!(&*union.union_type, Type::Union(own) if own.keys == target.keys) {
            return Ok(UnionAlignment::Exact);
        }
        if let Some(own_key) = active_concrete_key(value) {
            if let Some(index) = target
                .keys
                .iter()
                .enumerate()
                .position(|(i, key)| !is_type_param(&target.members[i]) && key == own_key)
            {
                return Ok(UnionAlignment::Retag(index));
            }
        }
    }
    let Some(active) = member_identity(value) else {
        return Err(format!(
            "{operation} cannot identify the active union member"
        ));
    };
    let payload_is_trait_object = match value {
        Value::TraitObject(_) => true,
        Value::Union(union) => matches!(*union.payload, Value::TraitObject(_)),
        _ => false,
    };
    let index = if payload_is_trait_object && !is_erased_trait_object(&active) {
        // An untagged trait-object payload behind a type parameter must never
        // downcast to a concrete member; it aligns only to a wildcard type
        // parameter or a single unambiguous erased trait-object member.
        target
            .members
            .iter()
            .position(is_type_param)
            .or_else(|| {
                let mut traits = target
                    .members
                    .iter()
                    .enumerate()
                    .filter_map(|(i, member)| is_erased_trait_object(member).then_some(i));
                match (traits.next(), traits.next()) {
                    (Some(single), None) => Some(single),
                    _ => None,
                }
            })
            .ok_or_else(|| format!("{operation} type identity mismatch"))?
    } else {
        concrete_member_index(target, &active)
            .or_else(|| target.members.iter().position(is_type_param))
            .ok_or_else(|| format!("{operation} type identity mismatch"))?
    };
    Ok(match value {
        Value::Union(_) => UnionAlignment::Retag(index),
        _ => UnionAlignment::Lift(index),
    })
}

/// The index the value's active member takes in `target`, without changing
/// the value.
pub fn aligned_member_index(
    value: &Value,
    target: &UnionType,
    operation: &str,
) -> Result<usize, String> {
    match plan_union_alignment(value, target, operation)? {
        UnionAlignment::Exact => match value {
            Value::Union(union) => Ok(union.member_index),
            _ => unreachable!("an exact alignment is a union value"),
        },
        UnionAlignment::Retag(index) | UnionAlignment::Lift(index) => Ok(index),
    }
}

/// Retags `value` in place to the layout of `target`, lifting a bare member
/// value into the union when needed.
pub fn align_union_value(
    value: &mut Value,
    target: &UnionType,
    operation: &str,
) -> Result<usize, String> {
    align_to(value, target, None, operation)
}

/// [`align_union_value`] for a target the caller already shares: a retagged
/// or lifted value takes a reference to `target` instead of a copy, and a
/// value already holding that reference is aligned without comparing keys.
pub fn align_shared_union_value(
    value: &mut Value,
    target: &Arc<Type>,
    operation: &str,
) -> Result<usize, String> {
    let Type::Union(union) = &**target else {
        return Err(format!("{operation} requires a union type"));
    };
    if let Value::Union(held) = value {
        if Arc::ptr_eq(&held.union_type, target) {
            return Ok(held.member_index);
        }
    }
    align_to(value, union, Some(target), operation)
}

fn align_to(
    value: &mut Value,
    target: &UnionType,
    shared: Option<&Arc<Type>>,
    operation: &str,
) -> Result<usize, String> {
    match plan_union_alignment(value, target, operation)? {
        UnionAlignment::Exact => match value {
            Value::Union(union) => Ok(union.member_index),
            _ => unreachable!("an exact alignment is a union value"),
        },
        UnionAlignment::Retag(index) => {
            let Value::Union(union) = value else {
                unreachable!("a retag alignment is a union value")
            };
            union.union_type = shared_union_type(target, shared);
            union.member_index = index;
            Ok(index)
        }
        UnionAlignment::Lift(index) => {
            let payload = std::mem::replace(value, Value::Unit);
            *value = crate::runtime_value::shared_union_value(
                shared_union_type(target, shared),
                index,
                payload,
            );
            Ok(index)
        }
    }
}

/// Builds the union value for an injection. A union-typed payload behind a
/// type-parameter member flattens into the destination layout instead of
/// nesting.
pub fn inject_union_member(
    target: &UnionType,
    member_index: usize,
    payload: Value,
) -> Result<Value, String> {
    inject_into(target, None, member_index, payload)
}

/// [`inject_union_member`] for a target the caller already shares, so the
/// union value takes a reference to it instead of a copy.
pub fn inject_shared_union_member(
    target: &Arc<Type>,
    member_index: usize,
    payload: impl Into<UnionPayload>,
) -> Result<Value, String> {
    let Type::Union(union) = &**target else {
        return Err("union injection requires a union type".to_string());
    };
    inject_into(union, Some(target), member_index, payload)
}

fn inject_into(
    target: &UnionType,
    shared: Option<&Arc<Type>>,
    member_index: usize,
    payload: impl Into<UnionPayload>,
) -> Result<Value, String> {
    let payload = payload.into();
    let Some(member) = target.members.get(member_index) else {
        return Err("union injection member index is out of range".to_string());
    };
    if let Value::Union(_) = &*payload {
        if !is_type_param(member) {
            return Err("union injection cannot nest a union inside a concrete member".to_string());
        }
        let mut flattened = payload.into_value();
        align_to(&mut flattened, target, shared, "union injection")?;
        return Ok(flattened);
    }
    Ok(crate::runtime_value::shared_union_value(
        shared_union_type(target, shared),
        member_index,
        payload,
    ))
}

/// `target` as a shared type: the caller's reference, or a new one.
fn shared_union_type(target: &UnionType, shared: Option<&Arc<Type>>) -> Arc<Type> {
    match shared {
        Some(shared) => Arc::clone(shared),
        None => Arc::new(Type::Union(Box::new(target.clone()))),
    }
}

/// Normalizes a value crossing a typed boundary: a union takes the layout of
/// an expected union, a bare member lifts into an expected union, and a union
/// whose active member is the expected non-union type unwraps to its payload.
/// Values that cannot be related to the expected type are returned unchanged
/// so the following operation reports the mismatch.
pub fn coerce_union_boundary(value: Value, expected: &Type) -> Value {
    match expected {
        Type::Union(target) => {
            let mut value = value;
            if matches!(&value, Value::Union(union) if *union.union_type == *expected) {
                return value;
            }
            let admissible = matches!(&value, Value::Union(_) | Value::TraitObject(_))
                || member_identity(&value)
                    .is_some_and(|active| concrete_member_index(target, &active).is_some());
            if admissible && align_union_value(&mut value, target, "union boundary").is_ok() {
                return value;
            }
            value
        }
        ty if is_type_param(ty) => value,
        Type::Named(name, _) if name == "Unknown" => value,
        other => match value {
            Value::Union(union) => {
                let unwrap = match &*union.union_type {
                    Type::Union(own)
                        if own
                            .members
                            .get(union.member_index)
                            .is_some_and(|member| !is_type_param(member)) =>
                    {
                        concrete_member_index(own, other) == Some(union.member_index)
                    }
                    _ => {
                        if matches!(*union.payload, Value::TraitObject(_))
                            && !is_erased_trait_object(other)
                        {
                            false
                        } else {
                            member_identity(&Value::Union(union.clone()))
                                .is_some_and(|active| member_matches(&active, other))
                        }
                    }
                };
                if unwrap {
                    union.payload.into_value()
                } else {
                    Value::Union(union)
                }
            }
            value => value,
        },
    }
}

trait UnionMembers {
    fn union_members(&self) -> Option<&[Type]>;
}

impl UnionMembers for Type {
    fn union_members(&self) -> Option<&[Type]> {
        match self {
            Type::Union(union) => Some(&union.members),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "union_runtime_tests.rs"]
mod tests;
