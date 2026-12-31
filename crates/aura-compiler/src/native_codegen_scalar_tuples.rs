//! Tuples of scalars the function only takes apart, kept as words.
//!
//! A tuple local is a box: a header, a vector of values, and a vector of
//! their types. `entry = (entry[0] + 1, entry[1] + amount)` in
//! `match mut totals.lookup(key): case Lookup.Found(entry)` read the entry
//! into a new box for each `entry[i]`, made another for the literal, and
//! wrote that one back through the dict's path. When every element is a
//! scalar and every use of the local builds it, copies it, reads one
//! element, or writes it through a loan, the local holds one variable per
//! element instead, and no box is made.
//!
//! A loan of a dict's value that is only read into such locals and written
//! from them is followed to the entry, as one of an `int64` value is (see
//! `begin_native_entry_loan`): each element is read and written where the
//! dict keeps it. A loan of any other tuple still moves a box, which is
//! taken apart or made at the read or write.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

/// One element: its variable, its kind, and whether anything reads it. A
/// source that must fetch each element skips the ones nothing reads.
#[derive(Clone, Copy, Debug)]
struct Element {
    variable: Var,
    kind: ScalarKind,
    read: bool,
}

/// The scalar tuples of one function.
#[derive(Debug, Default)]
pub(super) struct ScalarTuples {
    locals: HashMap<String, Vec<Element>>,
    /// The loans of whole tuples that only `locals` are read from and
    /// written to.
    loans: HashSet<String>,
}

impl ScalarTuples {
    pub(super) fn is_empty(&self) -> bool {
        self.locals.is_empty()
    }

    /// Whether `loan` is read and written only as words.
    pub(super) fn has_loan(&self, loan: &str) -> bool {
        self.loans.contains(loan)
    }
}

/// The local `value` copies whole.
fn copied(value: &Rvalue) -> Option<&str> {
    match value {
        Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)) => Some(source),
        _ => None,
    }
}

/// The locals among `candidates`, with the arity of each, that `function`
/// uses only as the module docs say, each with the elements it reads, and
/// the loans only they are read from and written to.
pub(super) fn plan(
    function: &MirFunction,
    mut candidates: HashMap<String, usize>,
) -> (HashMap<String, Vec<bool>>, HashSet<String>) {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    for param in &function.params {
        candidates.remove(&param.name);
    }
    for block in &function.blocks {
        for mention in terminator_place_mentions(&block.terminator) {
            candidates.remove(root(mention));
        }
    }
    // A copy needs both of its locals, so dropping one may drop another.
    loop {
        let before = candidates.len();
        for instruction in instructions() {
            let known = |name: &str| candidates.contains_key(name);
            let allowed = match instruction {
                Instruction::Assign { target, value } => match value {
                    Rvalue::TupleLiteral { elements, .. } => {
                        candidates.get(target) == Some(&elements.len())
                            && !elements.iter().any(
                                |element| matches!(element, Operand::Place(place) | Operand::MovePlace(place) if known(root(place))),
                            )
                    }
                    Rvalue::TupleElement {
                        tuple: Operand::Place(tuple),
                        index,
                        ..
                    } => candidates.get(tuple).is_some_and(|arity| index < arity) && !known(target),
                    _ => copied(value).is_some_and(|source| known(source) && known(target)),
                },
                Instruction::ReadLoan { target, loan } => known(target) && !known(loan),
                Instruction::WriteLoan { loan, value } => {
                    copied(value).is_some_and(known) && !known(root(loan))
                }
                Instruction::Release { .. } | Instruction::Retain { .. } => true,
                _ => false,
            };
            if allowed {
                continue;
            }
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::Assign { target, .. } | Instruction::ReadLoan { target, .. } =
                instruction
            {
                mentions.push(target);
            }
            for mention in mentions {
                candidates.remove(root(mention));
            }
        }
        if candidates.len() == before {
            break;
        }
    }
    let mut reads = candidates
        .iter()
        .map(|(name, arity)| (name.clone(), vec![false; *arity]))
        .collect::<HashMap<_, _>>();
    // What a copy reads, its source must hold.
    loop {
        let mut changed = false;
        for instruction in instructions() {
            let (source, wanted) = match instruction {
                Instruction::Assign {
                    value:
                        Rvalue::TupleElement {
                            tuple: Operand::Place(tuple),
                            index,
                            ..
                        },
                    ..
                } => match reads.get(tuple) {
                    Some(read) => (tuple, (0..read.len()).map(|at| at == *index).collect()),
                    None => continue,
                },
                Instruction::Assign {
                    target,
                    value: Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)),
                } => match reads.get(target) {
                    Some(read) => (source, read.clone()),
                    None => continue,
                },
                Instruction::WriteLoan {
                    value: Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)),
                    ..
                } => match reads.get(source) {
                    Some(read) => (source, vec![true; read.len()]),
                    None => continue,
                },
                _ => continue,
            };
            let Some(read) = reads.get_mut(source) else {
                continue;
            };
            for (read, wanted) in read.iter_mut().zip(wanted) {
                changed |= wanted && !*read;
                *read |= wanted;
            }
        }
        if !changed {
            break;
        }
    }
    let mut loans = HashSet::new();
    let mut refused = HashSet::new();
    for instruction in instructions() {
        match instruction {
            Instruction::BeginElementLoan { .. } | Instruction::EndLoan { .. } => {}
            Instruction::ReadLoan { target, loan } if reads.contains_key(target) => {
                loans.insert(loan.clone());
            }
            Instruction::WriteLoan { loan, value }
                if copied(value).is_some_and(|source| reads.contains_key(source)) =>
            {
                loans.insert(loan.clone());
            }
            _ => {
                let mut mentions = Vec::new();
                instruction_place_mentions(instruction, &mut mentions);
                refused.extend(mentions.into_iter().map(|place| root(place).to_string()));
            }
        }
    }
    for block in &function.blocks {
        let mentions = terminator_place_mentions(&block.terminator);
        refused.extend(mentions.into_iter().map(|place| root(place).to_string()));
    }
    loans.retain(|loan| !loan.contains('.') && !refused.contains(loan));
    (reads, loans)
}

fn root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

impl FunctionCompiler<'_> {
    /// Finds the scalar tuples of `function` and declares their variables.
    pub(super) fn plan_scalar_tuples(&mut self, function: &MirFunction) {
        let kinds = function
            .local_types
            .iter()
            .filter_map(|local| {
                let Type::Tuple(elements) = &local.ty else {
                    return None;
                };
                let kinds = elements
                    .iter()
                    .map(|element| match direct_type(element, &self.classes) {
                        Some(DirectType::Scalar(kind)) if kind.direct_kind().is_some() => {
                            Some(kind)
                        }
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                let holds = matches!(
                    self.variable_types.get(&local.name),
                    Some(DirectType::Opaque(Type::Tuple(_)))
                ) && !self.loan_locals.contains(&local.name)
                    && !self
                        .writeback_locals
                        .iter()
                        .any(|(writeback, _)| writeback == &local.name)
                    && !self.lent_places.contains(&local.name)
                    && !self.lent_payloads.contains(&local.name)
                    && !self.entry_loop_tuples.contains_key(&local.name);
                (holds && !kinds.is_empty()).then(|| (local.name.clone(), kinds))
            })
            .collect::<HashMap<_, _>>();
        if kinds.is_empty() {
            return;
        }
        let arities = kinds
            .iter()
            .map(|(name, kinds)| (name.clone(), kinds.len()))
            .collect();
        let (locals, loans) = plan(function, arities);
        for (name, reads) in locals {
            let elements = kinds[&name]
                .iter()
                .zip(reads)
                .map(|(&kind, read)| Element {
                    variable: self.declare_scalar_var(kind),
                    kind,
                    read,
                })
                .collect();
            self.scalar_tuples.locals.insert(name, elements);
        }
        self.scalar_tuples.loans = loans;
    }

    fn declare_scalar_var(&mut self, kind: ScalarKind) -> Var {
        let variable = Var(self.next_variable_index as u32);
        self.next_variable_index += 1;
        let ty = DirectType::Scalar(kind).abi_types()[0];
        self.builder.declare_var(variable, ty);
        variable
    }

    /// Lowers `instruction` when it uses a scalar tuple. Returns false for
    /// any other instruction.
    pub(super) fn compile_scalar_tuple(
        &mut self,
        instruction: &Instruction,
    ) -> std::result::Result<bool, String> {
        match instruction {
            Instruction::Assign { target, value } => {
                if let Rvalue::TupleElement {
                    tuple: Operand::Place(tuple),
                    index,
                    ..
                } = value
                {
                    let Some(element) = self
                        .scalar_tuples
                        .locals
                        .get(tuple)
                        .and_then(|elements| elements.get(*index).copied())
                    else {
                        return Ok(false);
                    };
                    let word = self.scalar_tuple_word(element);
                    let target_ty = self.type_of_place(target)?;
                    let word = self.coerce_value(word, &target_ty)?;
                    self.store_place(target, word)?;
                    return Ok(true);
                }
                let Some(elements) = self.scalar_tuples.locals.get(target).cloned() else {
                    return Ok(false);
                };
                let words = match value {
                    Rvalue::TupleLiteral {
                        elements: operands, ..
                    } => operands
                        .iter()
                        .zip(&elements)
                        .map(|(operand, element)| {
                            let ty = DirectType::Scalar(element.kind);
                            let word = self.load_operand_for_target(operand, &ty)?;
                            Ok(self.coerce_value(word, &ty)?.values[0])
                        })
                        .collect::<std::result::Result<Vec<_>, String>>()?,
                    _ => {
                        let source = copied(value)
                            .and_then(|source| self.scalar_tuples.locals.get(source).cloned())
                            .ok_or_else(|| {
                                format!("direct backend found no words for tuple `{target}`")
                            })?;
                        source
                            .into_iter()
                            .map(|element| self.scalar_tuple_word(element).values[0])
                            .collect()
                    }
                };
                self.store_scalar_tuple(&elements, &words);
                Ok(true)
            }
            Instruction::ReadLoan { target, loan } => {
                let Some(elements) = self.scalar_tuples.locals.get(target).cloned() else {
                    return Ok(false);
                };
                self.read_scalar_tuple(&elements, loan)?;
                Ok(true)
            }
            Instruction::WriteLoan { loan, value } => {
                let Some(elements) = copied(value)
                    .and_then(|source| self.scalar_tuples.locals.get(source))
                    .cloned()
                else {
                    return Ok(false);
                };
                self.write_scalar_tuple(&elements, loan)?;
                Ok(true)
            }
            // The words own nothing.
            Instruction::Release { place } | Instruction::Retain { place } => {
                Ok(self.scalar_tuples.locals.contains_key(place))
            }
            _ => Ok(false),
        }
    }

    fn scalar_tuple_word(&mut self, element: Element) -> ValueRef {
        ValueRef {
            values: vec![self.builder.use_var(element.variable)],
            ty: DirectType::Scalar(element.kind),
        }
    }

    fn store_scalar_tuple(&mut self, elements: &[Element], words: &[Val]) {
        for (element, word) in elements.iter().zip(words) {
            self.builder.def_var(element.variable, *word);
        }
    }

    /// `bits`, as the runtime hands a scalar of `kind` over, as its word.
    fn word_of_bits(&mut self, kind: ScalarKind, bits: Val) -> Val {
        if kind.is_float() {
            self.builder.bitcast(types::F64, bits)
        } else {
            bits
        }
    }

    /// Reads the elements that are read later, one call each. `read` names
    /// the runtime function, which takes `source`, the element's position,
    /// and its kind. The others hold zero.
    fn scalar_tuple_words(
        &mut self,
        elements: &[Element],
        read: RuntimeFn,
        source: Val,
    ) -> Vec<Val> {
        let mut words = Vec::with_capacity(elements.len());
        for (index, element) in elements.iter().enumerate() {
            let bits = if element.read {
                let index = self.builder.iconst(types::I64, index as i64);
                let kind = self
                    .builder
                    .iconst(types::I64, element.kind.direct_kind_word());
                self.builder
                    .call(self.runtime[read], &[source, index, kind])
                    .results[0]
            } else {
                self.builder.iconst(types::I64, 0)
            };
            words.push(self.word_of_bits(element.kind, bits));
        }
        words
    }

    /// Reads the tuple `loan` reaches into `elements`.
    fn read_scalar_tuple(
        &mut self,
        elements: &[Element],
        loan: &str,
    ) -> std::result::Result<(), String> {
        let Some(address) = self.native_tuple_loan(loan) else {
            let baseline = self.layout_scratch.clone();
            let tuple = self.load_place(loan)?;
            let tuple = self.ensure_opaque(tuple)?;
            let words = self.scalar_tuple_words(elements, RuntimeFn::TupleWord, tuple.values[0]);
            self.release_temporary_owned_since(&baseline);
            self.layout_scratch = baseline;
            self.store_scalar_tuple(elements, &words);
            return Ok(());
        };
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for element in elements {
            let ty = DirectType::Scalar(element.kind).abi_types()[0];
            self.builder.append_block_param(join_block, ty);
        }
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let words = self.scalar_tuple_words(elements, RuntimeFn::ValueSlotTupleWord, address);
        self.builder.jump(join_block, &words);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let baseline = self.layout_scratch.clone();
        let tuple = self.load_view_place(loan)?;
        let tuple = self.ensure_opaque(tuple)?;
        let words = self.scalar_tuple_words(elements, RuntimeFn::TupleWord, tuple.values[0]);
        self.release_temporary_owned_since(&baseline);
        self.layout_scratch = baseline;
        self.builder.jump(join_block, &words);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let words = self.builder.block_params(join_block).to_vec();
        self.store_scalar_tuple(elements, &words);
        Ok(())
    }

    /// Writes `elements` to the tuple `loan` reaches.
    fn write_scalar_tuple(
        &mut self,
        elements: &[Element],
        loan: &str,
    ) -> std::result::Result<(), String> {
        let Some(address) = self.native_tuple_loan(loan) else {
            let tuple = self.boxed_scalar_tuple(elements, loan)?;
            return self.store_place(loan, tuple);
        };
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        for (index, element) in elements.iter().enumerate() {
            let word = self.scalar_tuple_word(*element).values[0];
            let bits = if element.kind.is_float() {
                self.builder.bitcast(types::I64, word)
            } else {
                word
            };
            let index = self.builder.iconst(types::I64, index as i64);
            let kind = self
                .builder
                .iconst(types::I64, element.kind.direct_kind_word());
            self.builder.call(
                self.runtime[RuntimeFn::ValueSlotSetTupleWord],
                &[address, index, kind, bits],
            );
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let baseline = self.layout_scratch.clone();
        let tuple = self.boxed_scalar_tuple(elements, loan)?;
        self.store_view_place(loan, tuple)?;
        self.release_temporary_owned_since(&baseline);
        self.layout_scratch = baseline;
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(())
    }

    /// A box of `elements`, a tuple of the type `loan` reaches.
    fn boxed_scalar_tuple(
        &mut self,
        elements: &[Element],
        loan: &str,
    ) -> std::result::Result<ValueRef, String> {
        let ty = direct_type_to_type(&self.type_of_place(loan)?);
        self.box_tuple(elements.len(), ty, |compiler, index| {
            Ok(compiler.scalar_tuple_word(elements[index]))
        })
    }
}
