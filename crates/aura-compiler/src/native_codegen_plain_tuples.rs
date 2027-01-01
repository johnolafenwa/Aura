//! Tuples of numbers, kept as plain records.
//!
//! A tuple whose elements are scalars, or plain records of scalars, has the
//! layout of a copy class with one field per element, named by position. It
//! lives in generated code as one word per scalar, a list keeps its bytes in
//! place, and a call takes and returns it in registers, all by the paths
//! plain classes use (see `native_codegen_plain.rs`). Where the runtime needs
//! a value, such as a dict key, it is boxed as the tuple it is.
//!
//! Any other tuple stays a box.

use super::*;

/// Whether a plain tuple may hold a value of type `ty`. A number of more
/// than one word, or a value the runtime owns, is not kept in place.
fn holds_scalars(ty: &DirectType) -> bool {
    match ty {
        DirectType::Scalar(_) => true,
        DirectType::PlainClass(class) => {
            wide_numbers::signed(ty).is_none()
                && class.c_layout.is_none()
                && !class.fields.is_empty()
                && class.fields.iter().all(|field| holds_scalars(&field.ty))
        }
        _ => false,
    }
}

/// Whether `ty` is `None`, or a record of nothing else, which has no bytes.
fn is_empty(ty: &DirectType) -> bool {
    match ty {
        DirectType::Scalar(kind) => *kind == ScalarKind::Unit,
        DirectType::PlainClass(class) => class.fields.iter().all(|field| is_empty(&field.ty)),
        _ => false,
    }
}

/// The record that lays out tuple type `ty`, whose elements are `parts`,
/// when each is kept in place and some element has bytes to keep.
pub(super) fn plain_tuple(ty: &Type, parts: Vec<DirectType>) -> Option<DirectType> {
    (!parts.iter().all(is_empty) && parts.iter().all(holds_scalars)).then(|| {
        DirectType::PlainClass(PlainClassType {
            c_layout: None,
            class_name: ty.to_string(),
            is_enum: false,
            args: Vec::new(),
            fields: parts
                .into_iter()
                .enumerate()
                .map(|(index, ty)| PlainClassField {
                    name: index.to_string(),
                    ty,
                })
                .collect(),
        })
    })
}

/// Boxes the words of a plain tuple in a thunk.
pub(super) fn box_thunk_tuple(
    codegen: &mut NativeCodegen<'_>,
    builder: &mut dyn FunctionBackend,
    values: &[Val],
    class: &PlainClassType,
) -> std::result::Result<Val, String> {
    let record = codegen
        .plain_records
        .queue_record(&DirectType::PlainClass(class.clone()), builder.module())?;
    let tuple = match record {
        Some(record) => {
            let slot = builder.create_sized_stack_slot(record.stride() as u32, 3);
            let address = builder.stack_addr(types::I64, slot, 0);
            plain::store_leaves(builder, record.leaves(), values, address);
            let cell = builder.import_data(record.cell());
            let cell = builder.symbol_value(types::I64, cell);
            let box_plain = builder.import_function(codegen.runtime[RuntimeFn::BoxPlain]);
            builder.call(box_plain, &[address, cell]).results[0]
        }
        None => box_thunk_elements(codegen, builder, values, class)?,
    };
    let encoded = crate::native_runtime::canonical_runtime_type_name(&class.ty());
    let (type_ptr, type_len) = thunk_string_constant(codegen, builder, encoded.as_bytes())?;
    let cell = word_cell(&mut codegen.tag_cells, builder, &encoded)?;
    let tag = builder.import_function(codegen.runtime[RuntimeFn::TagValueType]);
    builder.call(tag, &[tuple, cell, type_ptr, type_len]);
    Ok(tuple)
}

/// A tuple made from a box for each element of `class`, a tuple whose words
/// have no record the runtime reads in place.
fn box_thunk_elements(
    codegen: &mut NativeCodegen<'_>,
    builder: &mut dyn FunctionBackend,
    values: &[Val],
    class: &PlainClassType,
) -> std::result::Result<Val, String> {
    let buffer_new = builder.import_function(codegen.runtime[RuntimeFn::ArgBufferNew]);
    let buffer_store = builder.import_function(codegen.runtime[RuntimeFn::ArgBufferStoreOwned]);
    let tuple_new = builder.import_function(codegen.runtime[RuntimeFn::TupleNew]);
    let count = builder.iconst(types::I64, class.fields.len() as i64);
    let buffer = builder.call(buffer_new, &[count]).results[0];
    let mut start = 0;
    for (index, field) in class.fields.iter().enumerate() {
        let end = start + field.ty.value_count();
        let boxed = box_thunk_value(codegen, builder, &values[start..end], &field.ty)?;
        let index = builder.iconst(types::I64, index as i64);
        builder.call(buffer_store, &[buffer, index, boxed]);
        start = end;
    }
    Ok(builder.call(tuple_new, &[buffer, count]).results[0])
}

/// The words of the plain tuple a thunk's box `raw` holds.
pub(super) fn unbox_thunk_tuple(
    codegen: &mut NativeCodegen<'_>,
    builder: &mut dyn FunctionBackend,
    raw: Val,
    class: &PlainClassType,
) -> std::result::Result<Vec<Val>, String> {
    let record = codegen
        .plain_records
        .queue_record(&DirectType::PlainClass(class.clone()), builder.module())?;
    if record.is_some() {
        return word_enums::unbox_thunk_record(codegen, builder, raw, class);
    }
    let element = builder.import_function(codegen.runtime[RuntimeFn::TupleElement]);
    let release = builder.import_function(codegen.runtime[RuntimeFn::ReleaseValue]);
    let mut values = Vec::new();
    for (index, field) in class.fields.iter().enumerate() {
        let index = builder.iconst(types::I64, index as i64);
        let boxed = builder.call(element, &[raw, index]).results[0];
        values.extend(unbox_thunk_value(codegen, builder, boxed, &field.ty)?);
        builder.call(release, &[boxed]);
    }
    Ok(values)
}

impl FunctionCompiler<'_> {
    /// Compiles a tuple literal of a type kept in place: its words are its
    /// elements' words, in order. `None` for any other tuple.
    pub(super) fn plain_tuple_literal(
        &mut self,
        elements: &[Operand],
        element_types: &[Type],
        target: &DirectType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let ty = match target {
            DirectType::PlainClass(class)
                if class.is_tuple() && class.fields.len() == elements.len() =>
            {
                target.clone()
            }
            _ => match direct_type(&Type::Tuple(element_types.to_vec()), &self.classes) {
                Some(ty @ DirectType::PlainClass(_)) => ty,
                _ => return Ok(None),
            },
        };
        let DirectType::PlainClass(class) = &ty else {
            return Ok(None);
        };
        let mut values = Vec::with_capacity(ty.value_count());
        for (operand, field) in elements.iter().zip(&class.fields) {
            let value = self.load_operand_for_target(operand, &field.ty)?;
            values.extend(self.coerce_value(value, &field.ty)?.values);
        }
        Ok(Some(ValueRef { values, ty }))
    }

    /// Element `index` of a plain tuple.
    pub(super) fn plain_tuple_element(
        &mut self,
        tuple: ValueRef,
        index: usize,
        element_type: &Type,
    ) -> std::result::Result<ValueRef, String> {
        let element = self.extract_field(tuple, &index.to_string())?;
        let ty = ensure_direct_type(element_type, &self.classes, "tuple element")?;
        self.coerce_value(element, &ty)
    }

    /// `left op right` for an ordering of two plain tuples of one type: the
    /// first elements that are not equal decide, and a tie on every element
    /// is equal (ADR-0296). A NaN pair is neither, so it decides as false.
    pub(super) fn compile_plain_tuple_order(
        &mut self,
        op: BinaryOp,
        left: &ValueRef,
        right: &ValueRef,
        span: Option<Span>,
    ) -> std::result::Result<ValueRef, String> {
        let mut decided = None;
        for index in (0..left.field_count()).rev() {
            let name = index.to_string();
            let first = self.extract_field(left.clone(), &name)?;
            let second = self.extract_field(right.clone(), &name)?;
            let trap = ArithmeticTrap::None;
            let ordered = self.compile_binary(op, first.clone(), second.clone(), span, trap)?;
            decided = Some(match decided {
                None => ordered.values[0],
                Some(rest) => {
                    let equal = self.compile_binary(BinaryOp::Eq, first, second, span, trap)?;
                    self.builder
                        .select(equal.values[0], rest, ordered.values[0])
                }
            });
        }
        Ok(ValueRef {
            values: vec![decided.ok_or("direct backend ordered an empty tuple")?],
            ty: DirectType::Scalar(ScalarKind::Bool),
        })
    }
}

impl ValueRef {
    /// How many fields a plain record has.
    fn field_count(&self) -> usize {
        match &self.ty {
            DirectType::PlainClass(class) => class.fields.len(),
            _ => 0,
        }
    }
}
