//! Tuple locals that native code keeps as words, and the functions that
//! return a tuple as words.
//!
//! A function that builds a pair such as `(rest, found)` and returns it to a
//! caller that takes it apart would otherwise make a box for the tuple, and
//! one for each `T | None` in it, only for the caller to empty and free them.
//! A **tuple slot** is a local of a tuple type that is only ever built, moved
//! whole, taken apart and released, and that holds at least one box. Native
//! code keeps each element in words of its own, as it keeps a local of the
//! element's type. (A tuple of numbers is words everywhere already.)
//!
//! A function whose every `return` gives back a tuple slot has a twin that
//! returns those words, as a function that returns a `Result` slot has (see
//! `native_codegen_result_slots.rs`).
//!
//! A box in a slot is one the frame owns, so the task's ledger frees it when
//! the frame traps. An element taken out leaves zero words, which release
//! nothing.

use std::collections::{HashMap, HashSet};

use super::result_slots::{part_abi, plain_words, root_of, static_callee, ResultSlotPlan};
use super::*;
use crate::mir::{
    instruction_place_mentions, terminator_place_mentions, Instruction, MirFunction, MirModule,
    Operand, Rvalue, Terminator,
};

/// The most words a twin returns for a tuple. A larger tuple stays a box,
/// which costs less than that many results.
const MAX_WORDS: usize = 8;

/// The direct types of the elements of the tuple type `ty` when a slot can
/// hold them: each a scalar, one box, a plain class of numbers, or an inline
/// union of scalars and boxes, and at least one of them a box.
pub(super) fn slot_elements(
    ty: &Type,
    classes: &HashMap<String, MirClass>,
) -> Option<Vec<DirectType>> {
    let Type::Tuple(elements) = ty else {
        return None;
    };
    if aura_core::layout::names_type_param(ty) {
        return None;
    }
    let elements = elements
        .iter()
        .map(|element| {
            direct_type(element, classes).filter(|direct| match direct {
                DirectType::Scalar(_) | DirectType::Opaque(_) => true,
                DirectType::PlainClass(_) => plain_words(direct),
                DirectType::Union(union) => union.members.iter().all(|member| {
                    matches!(member.ty, DirectType::Scalar(_) | DirectType::Opaque(_))
                }),
                _ => false,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let words = elements
        .iter()
        .map(|element| part_abi(element).len())
        .sum::<usize>();
    (words <= MAX_WORDS && elements.iter().any(layout_owns_handles)).then_some(elements)
}

/// The tuple slots of `function`, whose locals of a type a slot can hold are
/// `candidates`, and whether every `return` gives one back. `returns` gives
/// the return type of a function of the program.
fn function_slots<'a>(
    function: &'a MirFunction,
    mut candidates: HashMap<&'a str, &'a Type>,
    owns_element: impl Fn(&Type, usize) -> bool,
    returns: impl Fn(&str) -> Option<&'a Type>,
) -> (HashSet<&'a str>, bool) {
    let mut rejected = HashSet::<&str>::new();
    let mut moves = Vec::<(&str, &str)>::new();
    let whole = |place: &str| candidates.get(place).copied();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let mut mentions = Vec::new();
            match instruction {
                Instruction::Release { place }
                | Instruction::Eval {
                    value: Operand::Place(place) | Operand::MovePlace(place),
                } if whole(place).is_some() => continue,
                Instruction::Assign { target, value } => {
                    if let Some(ty) = whole(target) {
                        let built = match value {
                            Rvalue::TupleLiteral { element_types, .. } => {
                                matches!(ty, Type::Tuple(elements) if elements == element_types)
                            }
                            Rvalue::Call {
                                callee, type_args, ..
                            } => {
                                type_args.is_empty()
                                    && static_callee(callee).and_then(&returns) == Some(ty)
                            }
                            Rvalue::Use(Operand::MovePlace(source)) => whole(source) == Some(ty),
                            _ => false,
                        };
                        if !built {
                            rejected.insert(target);
                        }
                    }
                    match value {
                        Rvalue::Use(Operand::MovePlace(source))
                            if whole(target).is_some() && whole(source).is_some() =>
                        {
                            moves.push((target, source));
                            continue;
                        }
                        Rvalue::TupleTakeElement { place, .. } if whole(place).is_some() => {
                            continue
                        }
                        Rvalue::TupleElement {
                            tuple: Operand::Place(place),
                            index,
                            ..
                        } if whole(place).is_some_and(|ty| !owns_element(ty, *index)) => continue,
                        _ => {}
                    }
                }
                Instruction::ReadLoan { target, .. } => mentions.push(target.as_str()),
                _ => {}
            }
            instruction_place_mentions(instruction, &mut mentions);
            rejected.extend(mentions.into_iter().map(root_of));
        }
        match &block.terminator {
            Terminator::Return(Operand::MovePlace(place))
                if whole(place) == Some(&function.return_type) => {}
            terminator => rejected.extend(
                terminator_place_mentions(terminator)
                    .into_iter()
                    .map(root_of),
            ),
        }
    }
    // Both ends of a move are slots, or neither is.
    let mut grew = true;
    while grew {
        grew = false;
        for (target, source) in &moves {
            if rejected.contains(target) != rejected.contains(source) {
                grew |= rejected.insert(target) | rejected.insert(source);
            }
        }
    }
    candidates.retain(|name, _| !rejected.contains(name));
    let returns_slots = function.blocks.iter().all(|block| match &block.terminator {
        Terminator::Return(Operand::MovePlace(place)) => candidates.contains_key(place.as_str()),
        // The fall-through of a match that covers every variant: nothing
        // reaches it.
        Terminator::Return(Operand::Unit) => true,
        Terminator::Return(_) => false,
        _ => true,
    });
    (candidates.into_keys().collect(), returns_slots)
}

/// Adds the tuple slots of `module`, and the twins of the functions that
/// return one to a caller that keeps one, to `plan`.
pub(super) fn add_to_plan(
    module: &MirModule,
    classes: &HashMap<String, MirClass>,
    explicit_locals: &HashMap<String, crate::mir::ownership::ExplicitLocals>,
    plan: &mut ResultSlotPlan,
) {
    let return_types = module
        .functions
        .iter()
        .map(|function| (function.name.as_str(), &function.return_type))
        .collect::<HashMap<_, _>>();
    let mut called = HashSet::new();
    let mut returning = Vec::new();
    for function in &module.functions {
        let Some(locals) = explicit_locals.get(&function.name) else {
            continue;
        };
        // A box in a slot is released where the module says.
        let candidates = function
            .local_types
            .iter()
            .filter(|local| {
                matches!(local.ty, Type::Tuple(_))
                    && locals.tracked.contains(&local.name)
                    && !function.params.iter().any(|param| param.name == local.name)
                    && slot_elements(&local.ty, classes).is_some()
            })
            .map(|local| (local.name.as_str(), &local.ty))
            .collect::<HashMap<_, _>>();
        if candidates.is_empty() {
            continue;
        }
        let owns_element = |ty: &Type, index: usize| {
            slot_elements(ty, classes)
                .and_then(|elements| elements.get(index).map(layout_owns_handles))
                .unwrap_or(true)
        };
        let (slots, returns_slots) = function_slots(function, candidates, owns_element, |name| {
            return_types.get(name).copied()
        });
        if slots.is_empty() {
            continue;
        }
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Instruction::Assign {
                target,
                value: Rvalue::Call { callee, .. },
            } = instruction
            {
                if slots.contains(target.as_str()) {
                    called.extend(static_callee(callee));
                }
            }
        }
        if returns_slots {
            returning.push(function.name.as_str());
        }
        let mut slots = slots.into_iter().map(str::to_string).collect::<Vec<_>>();
        slots.sort();
        plan.tuples.insert(function.name.clone(), slots);
    }
    plan.twins.extend(
        returning
            .into_iter()
            .filter(|name| called.contains(name))
            .map(str::to_string),
    );
}

/// Declares a root for each element of the tuple slots `names` of a
/// function, and gives the roots of each. The roots are tracked, since a slot
/// releases them where the module releases the slot.
pub(super) fn declare_slots(
    builder: &mut dyn FunctionBackend,
    names: &[String],
    classes: &HashMap<String, MirClass>,
    variable_index: &mut usize,
    variables: &mut HashMap<String, Vec<Var>>,
    variable_types: &mut HashMap<String, DirectType>,
    tracked: &mut HashSet<String>,
) -> HashMap<String, Vec<String>> {
    let mut slots = HashMap::new();
    for name in names {
        let elements = variable_types
            .get(name)
            .and_then(|ty| slot_elements(&direct_type_to_type(ty), classes))
            .expect("a planned slot is a local of a tuple type a slot can hold");
        let mut roots = Vec::with_capacity(elements.len());
        for (index, ty) in elements.into_iter().enumerate() {
            let root = format!("{name}%{index}");
            declare_root_variables(
                builder,
                variable_index,
                variables,
                variable_types,
                root.clone(),
                ty,
                None,
            );
            tracked.insert(root.clone());
            roots.push(root);
        }
        slots.insert(name.clone(), roots);
    }
    slots
}

impl FunctionCompiler<'_> {
    /// Makes element root `root` hold `words`.
    fn fill_tuple_element(&mut self, root: &str, words: Vec<Val>) {
        for (var, word) in self.part_vars(root).into_iter().zip(words) {
            self.builder.def_var(var, word);
        }
    }

    /// Assigns to tuple slot `target`: a literal's elements, the elements of
    /// another slot, or the result of a call, which comes back as words from
    /// a twin and as a box, emptied here, from any other function.
    pub(super) fn compile_tuple_slot_assign(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> std::result::Result<(), String> {
        let roots = self.tuple_slots[target].clone();
        match value {
            Rvalue::TupleLiteral { elements, .. } => {
                let mut words = Vec::with_capacity(roots.len());
                for (root, element) in roots.iter().zip(elements) {
                    let ty = self.part_type(root);
                    let loaded = self.load_operand_for_target(element, &ty)?;
                    let coerced = self.coerce_value(loaded, &ty)?;
                    words.push(self.result_part_words(coerced)?);
                }
                for (root, words) in roots.iter().zip(words) {
                    self.fill_tuple_element(root, words);
                }
                Ok(())
            }
            Rvalue::Use(Operand::MovePlace(source)) => {
                let sources = self
                    .tuple_slots
                    .get(source)
                    .cloned()
                    .ok_or("the plan moves a tuple slot only into a slot")?;
                for (from, to) in sources.iter().zip(&roots) {
                    let moved = self.take_place(from)?;
                    let words = self.transfer_values(&moved);
                    self.fill_tuple_element(to, words);
                }
                Ok(())
            }
            // The plan leaves only a call.
            call => {
                let ty = self.type_of_place(target)?;
                let (compiled, words) = self.compile_call_for_slot(call, &ty)?;
                let Some(words) = words else {
                    return self.unbox_into_tuple_slot(&roots, compiled);
                };
                let mut words = words.into_iter();
                for root in &roots {
                    let ty = self.part_type(root);
                    let count = part_abi(&ty).len();
                    let element = if count == 0 {
                        // `None` travels in no word.
                        ty.zero_values(&mut *self.builder)
                    } else {
                        words.by_ref().take(count).collect()
                    };
                    self.fill_tuple_element(root, element);
                }
                Ok(())
            }
        }
    }

    /// Empties the boxed tuple `loaded` into the element roots `roots`.
    fn unbox_into_tuple_slot(
        &mut self,
        roots: &[String],
        loaded: ValueRef,
    ) -> std::result::Result<(), String> {
        let tuple = self.ensure_opaque(loaded)?;
        let read = if self.temporary_owns_opaque(&tuple) {
            RuntimeFn::TupleTakeElement
        } else {
            RuntimeFn::TupleElement
        };
        for (index, root) in roots.iter().enumerate() {
            let ty = self.part_type(root);
            let index = self.builder.iconst(types::I64, index as i64);
            let element = self
                .builder
                .call(self.runtime[read], &[tuple.values[0], index]);
            let element = self.owned_opaque_result(element.results, direct_type_to_type(&ty));
            let element = self.coerce_value(element, &ty)?;
            let words = self.result_part_words(element)?;
            self.fill_tuple_element(root, words);
        }
        // The emptied box goes with the instruction's other temporaries.
        Ok(())
    }

    /// Element `index` of tuple slot `place`: moved out when the read
    /// `takes` it, and otherwise an element that owns no box. `None` when
    /// `place` is no tuple slot.
    pub(super) fn read_tuple_slot(
        &mut self,
        place: &str,
        index: usize,
        takes: bool,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(roots) = self.tuple_slots.get(place) else {
            return Ok(None);
        };
        let root = roots
            .get(index)
            .cloned()
            .ok_or_else(|| format!("tuple `{place}` has no element {index}"))?;
        if takes {
            self.take_place(&root)
        } else {
            self.load_root(&root)
        }
        .map(Some)
    }

    /// Releases the elements tuple slot `place` still holds and leaves it
    /// empty. Returns false when `place` is no tuple slot.
    pub(super) fn release_tuple_slot(&mut self, place: &str) -> std::result::Result<bool, String> {
        let Some(roots) = self.tuple_slots.get(place).cloned() else {
            return Ok(false);
        };
        for root in &roots {
            self.release_slot_root(root)?;
        }
        Ok(true)
    }

    /// Returns the tuple slot `operand` names: as words from a twin, and as
    /// a box from the function's own symbol. Returns false when `operand`
    /// names no tuple slot.
    pub(super) fn compile_tuple_slot_return(
        &mut self,
        operand: &Operand,
    ) -> std::result::Result<bool, String> {
        let Operand::MovePlace(place) = operand else {
            return Ok(false);
        };
        let Some(roots) = self.tuple_slots.get(place).cloned() else {
            return Ok(false);
        };
        self.flush_deferred_traps();
        self.release_unconsumed_retains();
        if self.result_twin_body.is_some() {
            let mut words = Vec::new();
            for root in &roots {
                let element = self.take_place(root)?;
                let count = part_abi(&element.ty).len();
                // `None` travels in no word.
                words.extend(self.transfer_values(&element).into_iter().take(count));
            }
            self.release_union_read_buffers();
            self.emit_return_words(words, &[])?;
            return Ok(true);
        }
        let return_type = self.return_type.clone();
        let tuple = self.box_tuple(roots.len(), return_type, |compiler, index| {
            compiler.take_place(&roots[index])
        })?;
        self.emit_return_value(tuple, &[])?;
        Ok(true)
    }
}

#[cfg(test)]
#[path = "native_codegen_tuple_slots_tests.rs"]
mod tests;
