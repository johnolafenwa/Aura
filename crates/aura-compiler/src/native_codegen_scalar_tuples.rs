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
//!
//! A tuple may also be a key: `(row, column) in seen`, a lookup, or a
//! store. The words are looked up where they lie, and boxed only for a
//! store or a walk to an entry generated code cannot follow.
//!
//! `entry = totals[key]` and `totals[key] = (count + 1, amount)` of a dict
//! held in a local go to the entry the same way.

use super::entry_reads::entry_read;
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
    /// The dicts whose entries are read into `locals`. A tuple stored in one
    /// most likely replaces an entry, so it is written in place when it does.
    updated: HashSet<String>,
    /// The place each lend lends, by its temporary, so that `updated` names
    /// a dict in a field by its place.
    lent: HashMap<String, String>,
    /// The words of the tuples open entry loans were begun with, by the
    /// variable the loan's selector names.
    selectors: HashMap<Var, KeyWords>,
    /// Whether the function returns a loan, whose key its caller takes as a
    /// box.
    returns_loan: bool,
}

impl ScalarTuples {
    pub(super) fn is_empty(&self) -> bool {
        self.locals.is_empty()
    }

    pub(super) fn has_local(&self, name: &str) -> bool {
        self.locals.contains_key(name)
    }

    /// Whether the function reads entries of the dict `map` into locals.
    fn updates(&self, map: &str) -> bool {
        self.updated
            .contains(self.lent.get(map).map_or(map, String::as_str))
    }

    /// Whether `selector` names a key kept as words.
    pub(super) fn holds_selector(&self, selector: Var) -> bool {
        self.selectors.contains_key(&selector)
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

/// The store of a whole tuple in a dict held in a local.
struct EntryStore<'a> {
    map: &'a str,
    key: &'a Operand,
    value: &'a str,
    line: &'a MirArg,
    column: &'a MirArg,
}

fn entry_store(value: &Rvalue) -> Option<EntryStore<'_>> {
    let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op: RuntimeOp::Dict(DictOp::SetIndex),
                receiver: Some(Operand::Place(map)),
                receiver_place: Some(place),
            },
        args,
        ..
    } = value
    else {
        return None;
    };
    let [key, stored, line, column] = args.as_slice() else {
        return None;
    };
    let (Operand::Place(value) | Operand::MovePlace(value)) = &stored.value else {
        return None;
    };
    (map == place && !map.contains('.')).then_some(EntryStore {
        map,
        key: &key.value,
        value,
        line,
        column,
    })
}

/// The most elements a tuple used as a key has, as the runtime reads them
/// (see `with_key_words` there).
const MAX_KEY_WORDS: usize = aura_runtime::native_runtime::MAX_KEY_WORDS;

/// The kinds of the elements of `class` when it lays out a tuple of
/// scalars the runtime takes as words.
fn tuple_kinds(class: &PlainClassType) -> Option<Vec<ScalarKind>> {
    class
        .fields
        .iter()
        .filter(|_| class.is_tuple())
        .map(|field| {
            field
                .ty
                .scalar_kind()
                .filter(|kind| kind.direct_kind().is_some())
        })
        .collect::<Option<Vec<_>>>()
        .filter(|kinds| !kinds.is_empty())
}

/// A key of scalars that generated code passes without a box.
#[derive(Clone, Debug)]
struct KeyWords {
    elements: Vec<Element>,
    /// The type of a class key, whose elements are the scalars of its
    /// fields. A tuple's are its elements.
    class: Option<DirectType>,
}

/// The scalars of `ty`, a record of numbers, in the order of its words.
fn record_scalars(ty: &DirectType, kinds: &mut Vec<ScalarKind>) {
    match ty {
        DirectType::Scalar(kind) => kinds.push(*kind),
        DirectType::PlainClass(class) => {
            for field in &class.fields {
                record_scalars(&field.ty, kinds);
            }
        }
        _ => {}
    }
}

/// The kinds of the scalars of a key of type `ty`, a tuple of scalars or a
/// class of them, when the runtime takes it without a box.
fn key_kinds(ty: &DirectType) -> Option<Vec<ScalarKind>> {
    let DirectType::PlainClass(class) = ty else {
        return None;
    };
    let kinds = if class.is_tuple() {
        tuple_kinds(class)?
    } else if is_entry_record(ty) {
        let mut kinds = Vec::new();
        record_scalars(ty, &mut kinds);
        kinds
    } else {
        return None;
    };
    (kinds.len() <= MAX_KEY_WORDS && kinds.iter().all(|kind| kind.direct_kind().is_some()))
        .then_some(kinds)
}

/// Whether a dict's value or key of type `ty` is a record of numbers that
/// native code reads from the entry.
pub(super) fn is_entry_record(ty: &DirectType) -> bool {
    match ty {
        DirectType::PlainClass(class) => {
            wide_numbers::signed(ty).is_none()
                && class.c_layout.is_none()
                && !class.fields.is_empty()
                && class.fields.iter().all(|field| {
                    matches!(field.ty, DirectType::Scalar(_)) || is_entry_record(&field.ty)
                })
        }
        _ => false,
    }
}

/// The key a dict or set operation looks up or stores, and what else the
/// operation names, its target aside.
fn looked_up(value: &Rvalue) -> Option<(&str, Vec<&Operand>)> {
    let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op:
                    RuntimeOp::Dict(
                        DictOp::ContainsKey | DictOp::Index | DictOp::Get | DictOp::SetIndex,
                    )
                    | RuntimeOp::Set(SetOp::Contains | SetOp::Add),
                receiver: Some(receiver),
                ..
            },
        args,
        ..
    } = value
    else {
        return None;
    };
    let (key, rest) = args.split_first()?;
    let (Operand::Place(name) | Operand::MovePlace(name)) = &key.value else {
        return None;
    };
    let others = std::iter::once(receiver)
        .chain(rest.iter().map(|arg| &arg.value))
        .collect();
    key.writeback_place
        .is_none()
        .then_some((name.as_str(), others))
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
    // A loan the function returns hands its key to the caller.
    let mut returned = HashSet::new();
    for block in &function.blocks {
        for mention in terminator_place_mentions(&block.terminator) {
            candidates.remove(root(mention));
            returned.insert(root(mention));
        }
    }
    let is_key = |candidates: &HashMap<String, usize>, name: &str| {
        candidates
            .get(name)
            .is_some_and(|arity| (1..=MAX_KEY_WORDS).contains(arity))
    };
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
                    _ => {
                        let names = |operand: &Operand| {
                            matches!(operand, Operand::Place(place) | Operand::MovePlace(place)
                                if known(root(place)))
                        };
                        let key_or_other = |key: &Operand| {
                            !names(key)
                                || matches!(key, Operand::Place(key) | Operand::MovePlace(key)
                                    if is_key(&candidates, key))
                        };
                        if let Some((map, key)) = entry_read(value).filter(|_| known(target)) {
                            !known(map) && key_or_other(key)
                        } else if let Some(store) =
                            entry_store(value).filter(|store| known(store.value))
                        {
                            !known(target) && !known(store.map) && key_or_other(store.key)
                        } else if let Some((key, others)) =
                            looked_up(value).filter(|(key, _)| is_key(&candidates, key))
                        {
                            !known(target)
                                && !others.iter().any(|other| names(other))
                                && !key.contains('.')
                        } else {
                            copied(value).is_some_and(|source| known(source) && known(target))
                        }
                    }
                },
                Instruction::BeginElementLoan {
                    loan,
                    source,
                    selector: Operand::Place(selector),
                    ..
                } => {
                    is_key(&candidates, selector)
                        && !known(root(source))
                        && !known(loan)
                        && !returned.contains(root(loan))
                }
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
    // A key's elements are all read.
    let keys = instructions()
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan {
                selector: Operand::Place(key),
                ..
            } => Some(key.as_str()),
            Instruction::Assign { value, .. } => looked_up(value).map(|(key, _)| key),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let mut reads = candidates
        .iter()
        .map(|(name, arity)| (name.clone(), vec![keys.contains(name.as_str()); *arity]))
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
                    Some(read) => (
                        tuple.as_str(),
                        (0..read.len()).map(|at| at == *index).collect(),
                    ),
                    None => continue,
                },
                Instruction::Assign {
                    target,
                    value: Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)),
                } => match reads.get(target) {
                    Some(read) => (source.as_str(), read.clone()),
                    None => continue,
                },
                Instruction::WriteLoan {
                    value: Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)),
                    ..
                } => match reads.get(source) {
                    Some(read) => (source.as_str(), vec![true; read.len()]),
                    None => continue,
                },
                Instruction::Assign { value, .. } => match entry_store(value) {
                    Some(EntryStore { value: source, .. }) => match reads.get(source) {
                        Some(read) => (source, vec![true; read.len()]),
                        None => continue,
                    },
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
        self.scalar_tuples.returns_loan = function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .any(|instruction| matches!(instruction, Instruction::ReturnLoan { .. }));
        let mut kinds = function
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
                    Some(DirectType::PlainClass(_))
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
        // A list keeps such a tuple in place, and its loans are followed as
        // those of any plain record, so only a dict's entries are read here.
        let list_loans = function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter_map(|instruction| match instruction {
                Instruction::BeginElementLoan { source, loan, .. }
                | Instruction::ReborrowElement {
                    parent: source,
                    loan,
                    ..
                } => {
                    let dict = matches!(
                        self.type_of_place(source),
                        Ok(DirectType::Opaque(Type::Named(name, _))) if name == "dict"
                    );
                    (!dict).then_some(loan.as_str())
                }
                _ => None,
            })
            .collect::<HashSet<_>>();
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            match instruction {
                Instruction::ReadLoan { target, loan } if list_loans.contains(loan.as_str()) => {
                    kinds.remove(target);
                }
                Instruction::WriteLoan { loan, value } if list_loans.contains(loan.as_str()) => {
                    if let Some(source) = copied(value) {
                        kinds.remove(source);
                    }
                }
                _ => {}
            }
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
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Instruction::Lend { place, temp, .. } = instruction {
                self.scalar_tuples.lent.insert(temp.clone(), place.clone());
            }
        }
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let Instruction::Assign { target, value } = instruction else {
                continue;
            };
            if let Some((map, _)) = entry_read(value) {
                if self.scalar_tuples.has_local(target) {
                    let lent = self.scalar_tuples.lent.get(map);
                    let map = lent.map_or(map, String::as_str).to_string();
                    self.scalar_tuples.updated.insert(map);
                }
            }
        }
    }

    /// `key`, a tuple held as words or a class of numbers, as the runtime
    /// takes it: the address of its words, their count, and their kinds, or
    /// the address of its layout's bytes, its layout's cell, and
    /// `CLASS_KEY`.
    pub(super) fn tuple_key_words(
        &mut self,
        key: &Operand,
    ) -> std::result::Result<Option<[Val; 3]>, String> {
        let words = self.tuple_key_elements(key)?;
        words.map(|words| self.spill_key(&words)).transpose()
    }

    /// Whether a value of type `ty` is a key
    /// [`FunctionCompiler::tuple_key_words`] gives without a box.
    fn is_words_key(&mut self, ty: &DirectType) -> std::result::Result<bool, String> {
        let DirectType::PlainClass(class) = ty else {
            return Ok(false);
        };
        let kinds = key_kinds(ty);
        Ok(kinds.is_some() && (class.is_tuple() || self.record_class_leaves(ty)?.is_some()))
    }

    /// Whether [`FunctionCompiler::tuple_key_words`] gives the words of
    /// `key`.
    pub(super) fn is_tuple_key(&mut self, key: &Operand) -> std::result::Result<bool, String> {
        let (Operand::Place(name) | Operand::MovePlace(name)) = key else {
            return Ok(false);
        };
        if self.scalar_tuples.has_local(name) {
            return Ok(true);
        }
        let ty = self.type_of_place(name)?;
        self.is_words_key(&ty)
    }

    /// Whether [`FunctionCompiler::tuple_key_words`] gives the words of
    /// `element`, stored in a set of `ty`s as it is.
    pub(super) fn is_words_element(
        &mut self,
        element: &Operand,
        ty: &DirectType,
    ) -> std::result::Result<bool, String> {
        Ok(self.is_words_key(ty)? && self.is_tuple_key(element)?)
    }

    /// The scalars of `key` when it is a tuple or class of scalars generated
    /// code holds as words: one of this function's scalar tuples, or any
    /// other place that keeps such a key as a plain record, such as a
    /// parameter, a field, or a local a call also takes.
    fn tuple_key_elements(
        &mut self,
        key: &Operand,
    ) -> std::result::Result<Option<KeyWords>, String> {
        let (Operand::Place(name) | Operand::MovePlace(name)) = key else {
            return Ok(None);
        };
        if let Some(elements) = self.scalar_tuples.locals.get(name) {
            return Ok(Some(KeyWords {
                elements: elements.clone(),
                class: None,
            }));
        }
        let ty = self.type_of_place(name)?;
        if !self.is_words_key(&ty)? {
            return Ok(None);
        }
        let Some(kinds) = key_kinds(&ty) else {
            return Ok(None);
        };
        let held = self.load_operand(key)?;
        let elements = kinds
            .into_iter()
            .zip(held.values)
            .map(|(kind, word)| {
                let variable = self.declare_scalar_var(kind);
                self.builder.def_var(variable, word);
                Element {
                    variable,
                    kind,
                    read: true,
                }
            })
            .collect();
        let is_class = matches!(&ty, DirectType::PlainClass(class) if !class.is_tuple());
        Ok(Some(KeyWords {
            elements,
            class: is_class.then_some(ty),
        }))
    }

    /// Stores `key` where the runtime reads it (see
    /// [`FunctionCompiler::tuple_key_words`]).
    fn spill_key(&mut self, key: &KeyWords) -> std::result::Result<[Val; 3], String> {
        let Some(ty) = &key.class else {
            return Ok(self.spill_scalar_tuple(&key.elements));
        };
        let (class, leaves) = self
            .record_class_leaves(ty)?
            .ok_or("direct backend has no layout for a class key")?;
        let size = class.size();
        let slot = self
            .builder
            .create_sized_stack_slot(size.next_multiple_of(8) as u32, 3);
        let address = self.builder.stack_addr(types::I64, slot, 0);
        // The runtime copies the bytes into a new key, padding included.
        let filled: u64 = leaves.iter().map(|leaf| plain::leaf_bytes(leaf.kind)).sum();
        if size != filled {
            let zero = self.builder.iconst(types::I64, 0);
            for offset in (0..size as i32).step_by(8) {
                self.builder
                    .store(MemFlags::trusted(), zero, address, offset);
            }
        }
        for (leaf, element) in leaves.iter().zip(&key.elements) {
            let word = self.scalar_tuple_word(*element).values[0];
            self.store_leaf(*leaf, word, address);
        }
        let cell = self.builder.import_data(class.cell());
        let cell = self.builder.symbol_value(types::I64, cell);
        let kinds = self
            .builder
            .iconst(types::I64, aura_runtime::native_runtime::CLASS_KEY);
        Ok([address, cell, kinds])
    }

    fn spill_scalar_tuple(&mut self, elements: &[Element]) -> [Val; 3] {
        let slot = self
            .builder
            .create_sized_stack_slot((8 * elements.len()) as u32, 3);
        let address = self.builder.stack_addr(types::I64, slot, 0);
        let mut kinds = 0;
        for (index, element) in elements.iter().enumerate() {
            let word = self.scalar_tuple_word(*element).values[0];
            let bits = if element.kind.is_float() {
                self.builder.bitcast(types::I64, word)
            } else {
                word
            };
            self.builder
                .store(MemFlags::trusted(), bits, address, 8 * index as i32);
            kinds |= element.kind.direct_kind_word() << (4 * index);
        }
        let count = self.builder.iconst(types::I64, elements.len() as i64);
        let kinds = self.builder.iconst(types::I64, kinds);
        [address, count, kinds]
    }

    /// The tuple `name`, when it is held as words, as a plain record's
    /// words.
    pub(super) fn load_scalar_tuple(
        &mut self,
        name: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(elements) = self.scalar_tuples.locals.get(name).cloned() else {
            return Ok(None);
        };
        let ty = self.local_type(name)?;
        Ok(Some(self.scalar_tuple_record(&elements, ty)))
    }

    fn scalar_tuple_record(&mut self, elements: &[Element], ty: DirectType) -> ValueRef {
        let values = elements
            .iter()
            .map(|element| self.scalar_tuple_word(*element).values[0])
            .collect();
        ValueRef { values, ty }
    }

    /// A box of `elements`, a tuple of type `ty`.
    fn box_scalar_tuple(
        &mut self,
        elements: &[Element],
        ty: Type,
    ) -> std::result::Result<ValueRef, String> {
        if elements.len() > MAX_KEY_WORDS {
            return self.box_tuple(elements.len(), ty, |compiler, index| {
                Ok(compiler.scalar_tuple_word(elements[index]))
            });
        }
        let words = self.spill_scalar_tuple(elements);
        let boxed = self
            .builder
            .call(self.runtime[RuntimeFn::TupleFromWords], &words);
        let boxed = self.owned_opaque_result(boxed.results, ty.clone());
        self.tag_opaque_runtime_type(&boxed, &ty)?;
        Ok(boxed)
    }

    /// Keeps the words of `selector`, a tuple held as words, as the key of a
    /// loan, and gives the variable that names them. The tuple may change
    /// while the loan lives.
    pub(super) fn hold_tuple_selector(
        &mut self,
        selector: &Operand,
    ) -> std::result::Result<Option<Var>, String> {
        let Operand::Place(name) = selector else {
            return Ok(None);
        };
        if self.scalar_tuples.returns_loan && !self.scalar_tuples.has_local(name) {
            return Ok(None);
        }
        let Some(key) = self.tuple_key_elements(selector)? else {
            return Ok(None);
        };
        let held = key
            .elements
            .into_iter()
            .map(|element| {
                let word = self.scalar_tuple_word(element).values[0];
                let variable = self.declare_scalar_var(element.kind);
                self.builder.def_var(variable, word);
                Element {
                    variable,
                    ..element
                }
            })
            .collect();
        let variable = self.declare_word_var();
        let none = self.builder.iconst(types::I64, 0);
        self.builder.def_var(variable, none);
        let held = KeyWords {
            elements: held,
            class: key.class,
        };
        self.scalar_tuples.selectors.insert(variable, held);
        Ok(Some(variable))
    }

    /// The words of the key `selector` names, when
    /// [`FunctionCompiler::hold_tuple_selector`] keeps it.
    pub(super) fn tuple_selector_words(
        &mut self,
        selector: Var,
    ) -> std::result::Result<Option<[Val; 3]>, String> {
        let key = self.scalar_tuples.selectors.get(&selector).cloned();
        key.map(|key| self.spill_key(&key)).transpose()
    }

    /// The key `selector` names, of type `ty`, when
    /// [`FunctionCompiler::hold_tuple_selector`] keeps it.
    pub(super) fn load_tuple_selector(
        &mut self,
        selector: Var,
        ty: &DirectType,
    ) -> Option<ValueRef> {
        let key = self.scalar_tuples.selectors.get(&selector)?.clone();
        Some(self.scalar_tuple_record(&key.elements, ty.clone()))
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
                if let Some(store) = entry_store(value) {
                    let Some(elements) = self.scalar_tuples.locals.get(store.value).cloned() else {
                        return Ok(false);
                    };
                    self.store_scalar_tuple_entry(&elements, &store)?;
                    let unit = unit_value(&mut *self.builder);
                    self.store_place(target, unit)?;
                    return Ok(true);
                }
                let Some(elements) = self.scalar_tuples.locals.get(target).cloned() else {
                    return Ok(false);
                };
                if let Some((map, key)) = entry_read(value) {
                    let slot = match self.found_entry_slot(target) {
                        Some(slot) => Some(slot),
                        None => self.probe_entry(map, key, false)?,
                    };
                    self.read_scalar_tuple_from(&elements, slot, |compiler| {
                        let ty = compiler.type_of_place(target)?;
                        compiler.compile_rvalue_for_target(value, &ty)
                    })?;
                    return Ok(true);
                }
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
        match self.native_tuple_loan(loan) {
            Some(address) => {
                let address = self.builder.use_var(address);
                self.read_scalar_tuple_from(elements, Some(address), |compiler| {
                    compiler.load_view_place(loan)
                })
            }
            None => {
                self.read_scalar_tuple_from(elements, None, |compiler| compiler.load_place(loan))
            }
        }
    }

    /// Reads the tuple at the address `slot` into `elements`, or the box
    /// `boxed` makes when there is no slot, or the slot is 0 or 1, which are
    /// no address: the entry is missing, or it must not be followed.
    fn read_scalar_tuple_from(
        &mut self,
        elements: &[Element],
        slot: Option<Val>,
        boxed: impl FnOnce(&mut Self) -> std::result::Result<ValueRef, String>,
    ) -> std::result::Result<(), String> {
        let join = slot.map(|slot| {
            let fast_block = self.builder.create_block();
            let slow_block = self.builder.create_block();
            let join_block = self.builder.create_block();
            for element in elements {
                let ty = DirectType::Scalar(element.kind).abi_types()[0];
                self.builder.append_block_param(join_block, ty);
            }
            self.branch_on_entry(slot, fast_block, slow_block);
            self.builder.switch_to_block(fast_block);
            self.builder.seal_block(fast_block);
            let words = self.scalar_tuple_words(elements, RuntimeFn::ValueSlotTupleWord, slot);
            self.builder.jump(join_block, &words);
            self.builder.switch_to_block(slow_block);
            self.builder.seal_block(slow_block);
            join_block
        });
        let baseline = self.layout_scratch.clone();
        let tuple = boxed(self)?;
        let tuple = self.ensure_opaque(tuple)?;
        let mut words = self.scalar_tuple_words(elements, RuntimeFn::TupleWord, tuple.values[0]);
        self.release_temporary_owned_since(&baseline);
        self.layout_scratch = baseline;
        if let Some(join_block) = join {
            self.builder.jump(join_block, &words);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
            words = self.builder.block_params(join_block).to_vec();
        }
        self.store_scalar_tuple(elements, &words);
        Ok(())
    }

    /// Goes to `fast_block` when `slot` is an address (see
    /// [`FunctionCompiler::probe_entry`]), and to `slow_block` otherwise.
    fn branch_on_entry(&mut self, slot: Val, fast_block: Blk, slow_block: Blk) {
        let address = self.builder.icmp_imm(IntCC::UnsignedGreaterThan, slot, 1);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);
    }

    /// Writes `elements` to the tuple at the address `slot`.
    fn write_scalar_tuple_slot(&mut self, elements: &[Element], slot: Val) {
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
                &[slot, index, kind, bits],
            );
        }
    }

    /// [`FunctionCompiler::store_scalar_tuple_entry`] under a key that is a
    /// tuple of scalars too, whose words the runtime looks up where they
    /// lie and boxes only for a new entry.
    fn store_scalar_tuple_under_words(
        &mut self,
        elements: &[Element],
        store: &EntryStore,
        map: Val,
        [key, count, kinds]: [Val; 3],
        value_ty: Type,
    ) -> std::result::Result<(), String> {
        let baseline = self.layout_scratch.clone();
        let join = self.scalar_tuples.updates(store.map).then(|| {
            let fast_block = self.builder.create_block();
            let slow_block = self.builder.create_block();
            let join_block = self.builder.create_block();
            let mutable = self.builder.iconst(types::I64, 1);
            let slot = self
                .builder
                .call(
                    self.runtime[RuntimeFn::MapProbeSlotWords],
                    &[map, key, count, kinds, mutable],
                )
                .results[0];
            self.branch_on_entry(slot, fast_block, slow_block);
            self.builder.switch_to_block(fast_block);
            self.builder.seal_block(fast_block);
            self.write_scalar_tuple_slot(elements, slot);
            self.builder.jump(join_block, &[]);
            self.builder.switch_to_block(slow_block);
            self.builder.seal_block(slow_block);
            join_block
        });
        let tuple = self.box_scalar_tuple(elements, value_ty)?;
        let tuple = self.transfer_owned_opaque_value(&tuple);
        self.builder.call(
            self.runtime[RuntimeFn::MapSetIndexWords],
            &[map, key, count, kinds, tuple],
        );
        self.release_temporary_owned_since(&baseline);
        self.layout_scratch = baseline;
        if let Some(join_block) = join {
            self.builder.jump(join_block, &[]);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
        }
        Ok(())
    }

    /// The words of the plain record `ty` the value at `slot` holds, an
    /// address a probe or a walk of a dict gave. An instance kept in its
    /// class's layout and the elements of a tuple of scalars are read where
    /// they lie, and any other value takes one call that writes the words.
    pub(super) fn load_plain_value_slot(
        &mut self,
        slot: Val,
        ty: &DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let DirectType::PlainClass(class) = ty else {
            return Err("direct backend expected a plain record in a dict".to_string());
        };
        if let Some(kinds) = tuple_kinds(class) {
            let mut values = Vec::with_capacity(kinds.len());
            for (index, kind) in kinds.into_iter().enumerate() {
                let index = self.builder.iconst(types::I64, index as i64);
                let code = self.builder.iconst(types::I64, kind.direct_kind_word());
                let bits = self
                    .builder
                    .call(
                        self.runtime[RuntimeFn::ValueSlotTupleWord],
                        &[slot, index, code],
                    )
                    .results[0];
                values.push(self.word_of_bits(kind, bits));
            }
            return Ok(ValueRef {
                values,
                ty: ty.clone(),
            });
        }
        let record = self
            .plain_record(ty)?
            .ok_or("direct backend has no layout for a record in a dict")?;
        let layout = self.record_class_leaves(ty)?;
        let Some((class, leaves)) = layout else {
            return Ok(self.read_plain_value_slot(&record, slot, ty));
        };
        let access = self.builder.iconst(types::I64, class.access());
        let block = self
            .builder
            .call(
                self.runtime[RuntimeFn::ValueSlotClassBlock],
                &[slot, access],
            )
            .results[0];
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for abi in ty.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        self.builder.brif(block, fast_block, &[], slow_block, &[]);
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let words = leaves
            .iter()
            .map(|leaf| self.load_leaf(*leaf, block))
            .collect::<Vec<_>>();
        self.builder.jump(join_block, &words);
        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let read = self.read_plain_value_slot(&record, slot, ty);
        self.builder.jump(join_block, &read.values);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(ValueRef {
            values: self.builder.block_params(join_block).to_vec(),
            ty: ty.clone(),
        })
    }

    fn read_plain_value_slot(
        &mut self,
        record: &plain::PlainRecord,
        slot: Val,
        ty: &DirectType,
    ) -> ValueRef {
        let words = self.plain_slot(record);
        let cell = self.plain_cell(record);
        self.builder.call(
            self.runtime[RuntimeFn::ValueSlotReadPlain],
            &[slot, words, cell],
        );
        self.load_plain_record(record, words, ty)
    }

    /// Stores `elements` under a key of a dict: in place when the dict holds
    /// the key and is one this function also reads such entries of, and as a
    /// new box otherwise.
    fn store_scalar_tuple_entry(
        &mut self,
        elements: &[Element],
        store: &EntryStore,
    ) -> std::result::Result<(), String> {
        let object = self.load_root(store.map)?;
        let map = object.values[0];
        let Type::Named(_, types) = direct_type_to_type(&object.ty) else {
            return Err(format!(
                "direct backend has no dict type for `{}`",
                store.map
            ));
        };
        let [key_ty, value_ty] = types.as_slice() else {
            return Err(format!(
                "direct backend has no entry type for `{}`",
                store.map
            ));
        };
        let key_ty = ensure_direct_type(key_ty, &self.classes, "dict key")?;
        let baseline = self.layout_scratch.clone();
        if let Some(words) = self.tuple_key_words(store.key)? {
            return self.store_scalar_tuple_under_words(
                elements,
                store,
                map,
                words,
                value_ty.clone(),
            );
        }
        let int64 = key_ty == DirectType::Scalar(ScalarKind::Int64);
        // The dict takes the box of any other key when the key is new.
        let key = if int64 {
            let key = self.load_operand_for_target(store.key, &key_ty)?;
            self.coerce_value(key, &key_ty)?.values[0]
        } else {
            let key = self.load_operand_as_opaque_direct(store.key, &key_ty)?;
            self.transfer_owned_opaque_value(&key)
        };
        let join = self.scalar_tuples.updates(store.map).then(|| {
            let fast_block = self.builder.create_block();
            let slow_block = self.builder.create_block();
            let join_block = self.builder.create_block();
            let mutable = self.builder.iconst(types::I64, 1);
            let probe = if int64 {
                RuntimeFn::MapProbeSlotInt64
            } else {
                RuntimeFn::MapProbeSlot
            };
            let slot = self
                .builder
                .call(self.runtime[probe], &[map, key, mutable])
                .results[0];
            self.branch_on_entry(slot, fast_block, slow_block);
            self.builder.switch_to_block(fast_block);
            self.builder.seal_block(fast_block);
            self.write_scalar_tuple_slot(elements, slot);
            if !int64 {
                self.release_opaque_handle(key);
            }
            self.builder.jump(join_block, &[]);
            self.builder.switch_to_block(slow_block);
            self.builder.seal_block(slow_block);
            join_block
        });
        let tuple = self.box_scalar_tuple(elements, value_ty.clone())?;
        let tuple = self.transfer_owned_opaque_value(&tuple);
        if int64 {
            self.builder.call(
                self.runtime[RuntimeFn::MapSetIndexInt64Key],
                &[map, key, tuple],
            );
        } else {
            let line = self.load_word(store.line, ScalarKind::Int32, false)?;
            let column = self.load_word(store.column, ScalarKind::Int32, false)?;
            let call = RuntimeOp::Dict(DictOp::SetIndex).runtime_call();
            let result = self
                .builder
                .call(
                    self.runtime[call.function],
                    &[map, key, tuple, line, column],
                )
                .results[0];
            self.release_opaque_handle(result);
        }
        self.release_temporary_owned_since(&baseline);
        self.layout_scratch = baseline;
        if let Some(join_block) = join {
            self.builder.jump(join_block, &[]);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
        }
        self.store_receiver_back(Some(store.map), &object)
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
        self.write_scalar_tuple_slot(elements, address);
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
        self.box_scalar_tuple(elements, ty)
    }
}

#[cfg(test)]
#[path = "native_codegen_scalar_tuples_tests.rs"]
mod tests;
