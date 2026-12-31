//! Direct calls for the host functions behind `iter.Generator[T]`, for a
//! generator whose body runs on a stack of its own (ADR-0405). The handle
//! passes as one word, read where the generator keeps it, and an item that
//! is one word passes without a box.

use super::*;

/// The code the runtime knows an item of direct type `ty` by, when the item
/// passes as one word (see `native_generators.rs` in the runtime).
fn item_kind(ty: &DirectType) -> Option<i64> {
    match ty {
        DirectType::Scalar(ScalarKind::Int64) => Some(0),
        DirectType::Scalar(ScalarKind::Bool) => Some(1),
        DirectType::Scalar(ScalarKind::Float64) => Some(2),
        _ => None,
    }
}

impl FunctionCompiler<'_> {
    /// A call that resumes a generator, takes its item, or yields one word,
    /// or `None` for any other host function.
    pub(super) fn compile_generator_access(
        &mut self,
        builtin: HostBuiltin,
        args: &[MirArg],
        target: &DirectType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let flag = |values| {
            Ok(Some(ValueRef {
                values,
                ty: DirectType::Scalar(ScalarKind::Bool),
            }))
        };
        match (builtin.name(), args) {
            ("iter::__aura_generator_resume", [handle]) => {
                let handle = self.generator_handle(&handle.value)?;
                flag(
                    self.runtime_call_results(
                        self.runtime[RuntimeFn::GeneratorResume],
                        &handle.values,
                    ),
                )
            }
            ("iter::__aura_generator_take", [handle]) => {
                let handle = self.generator_handle(&handle.value)?;
                if let Some(kind) = item_kind(target) {
                    let kind = self.builder.iconst(types::I64, kind);
                    let values = self.runtime_call_results(
                        self.runtime[RuntimeFn::GeneratorTakeWord],
                        &[handle.values[0], kind],
                    );
                    return Ok(Some(self.item_of_bits(values, target)));
                }
                let values = self
                    .runtime_call_results(self.runtime[RuntimeFn::GeneratorTake], &handle.values);
                let semantic_type = RuntimeOp::Host(builtin)
                    .result_type(None, &[])
                    .expect("a host builtin names its result type");
                let result = self.owned_opaque_result(values, semantic_type.clone());
                let target =
                    ensure_direct_type(&semantic_type, &self.classes, "the item of a generator")?;
                Ok(Some(self.coerce_value(result, &target)?))
            }
            ("iter::__aura_generator_yield", [item]) => {
                let (Operand::Place(place) | Operand::MovePlace(place)) = &item.value else {
                    return Ok(None);
                };
                let ty = self.type_of_place(place)?;
                let Some(kind) = item_kind(&ty) else {
                    return Ok(None);
                };
                let item = self.load_operand(&item.value)?;
                let word = self.bits_of_item(&item);
                let kind = self.builder.iconst(types::I64, kind);
                flag(self.runtime_call_results(
                    self.runtime[RuntimeFn::GeneratorYieldWord],
                    &[word, kind],
                ))
            }
            _ => Ok(None),
        }
    }

    /// The item of type `ty` whose bits a runtime call returned.
    fn item_of_bits(&mut self, mut values: Vec<Val>, ty: &DirectType) -> ValueRef {
        if ty == &DirectType::Scalar(ScalarKind::Float64) {
            values = vec![self.builder.bitcast(types::F64, values[0])];
        }
        ValueRef {
            values,
            ty: ty.clone(),
        }
    }

    /// The bits of `item`, one word.
    fn bits_of_item(&mut self, item: &ValueRef) -> Val {
        if item.ty == DirectType::Scalar(ScalarKind::Float64) {
            return self.builder.bitcast(types::I64, item.values[0]);
        }
        item.values[0]
    }

    /// The box of the handle `operand` names. A field is read in place: the
    /// call only borrows it.
    fn generator_handle(&mut self, operand: &Operand) -> std::result::Result<ValueRef, String> {
        let handle = match operand {
            Operand::Place(place) if place.contains('.') => {
                let ty = self.type_of_place(place)?;
                self.load_borrowed_field_argument(operand, &ty)?
            }
            operand => self.load_operand(operand)?,
        };
        self.ensure_opaque(handle)
    }
}
