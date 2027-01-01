//! `Result` locals that native code keeps as words, and the functions that
//! return a `Result` as words.
//!
//! A function that builds a `Result` and hands it straight to a caller that
//! matches on it, or unwraps it with `try`, would otherwise make a box for
//! the `Result` only for the caller to read and free it. A **result slot**
//! is a local of a `Result` type that is only ever built, moved, matched,
//! unwrapped and released. Native code keeps it as a tag word (0 for `Ok`)
//! and the payload of each variant in words of its own: a scalar, or the
//! payload's box. The payload words of the variant the slot does not hold
//! are zero.
//!
//! A function whose every `return` gives back a result slot gets a second
//! body, its **twin**, that returns the tag and the payload words instead
//! of a box. A call whose result goes into a result slot enters the twin.
//! Every other caller, the runtime included, enters the function's own
//! symbol, which builds the box from the slot when it returns.
//!
//! A `Lookup` whose payload is numbers alone is kept the same way: `Found`
//! stands where `Ok` does, and `Missing`, which has no payload, where `Err`
//! does with a payload of `None`. `list.get` fills such a slot from the
//! list's own words, so `Deque.at`, `front` and `back` make no box.
//!
//! A payload box in a slot is a box the frame owns, like the box of any
//! local, so the task's ledger frees it when the frame traps.

use std::collections::{HashMap, HashSet};

use crate::mir::{
    instruction_place_mentions, terminator_place_mentions, CallTarget, Instruction, MethodDispatch,
    MirFunction, MirModule, MirOwnership, Operand, Rvalue, Terminator,
};

use super::*;

/// The result slots of each function and the functions that have a twin.
#[derive(Default)]
pub(super) struct ResultSlotPlan {
    /// The result slots of each function that has any, in name order.
    pub(super) slots: HashMap<String, Vec<(String, Type)>>,
    /// The tuple slots of each function that has any, in name order (see
    /// `tuple_slots`).
    pub(super) tuples: HashMap<String, Vec<String>>,
    /// The functions that get a twin.
    pub(super) twins: HashSet<String>,
    /// The functions that get a view twin, each with the `str` parameters
    /// the twin takes as words (see `str_slots`).
    pub(super) views: HashMap<String, Vec<str_slots::ViewParam>>,
    /// Methods whose effects are confined to their own integer fields.
    pub(super) integer_methods: HashSet<String>,
    /// Direct formatters that can write their result into a caller's slot.
    pub(super) decimal_helpers: HashMap<String, decimal_views::Prefix>,
}

/// The enum a slot stands for, and its two variants: the one tag 0 names,
/// and the other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SlotEnum {
    name: &'static str,
    ok: &'static str,
    err: &'static str,
}

const RESULT: SlotEnum = SlotEnum {
    name: "Result",
    ok: "Ok",
    err: "Err",
};

const LOOKUP: SlotEnum = SlotEnum {
    name: "Lookup",
    ok: "Found",
    err: "Missing",
};

impl SlotEnum {
    fn of(ty: &Type) -> Option<SlotEnum> {
        let Type::Named(name, _) = ty else {
            return None;
        };
        [RESULT, LOOKUP].into_iter().find(|slot| slot.name == name)
    }

    fn variant(self, ok: bool) -> &'static str {
        if ok {
            self.ok
        } else {
            self.err
        }
    }

    /// Whether `variant_name` is one of the two.
    fn has(self, variant_name: &str) -> bool {
        variant_name == self.ok || variant_name == self.err
    }

    /// How many payloads `variant_name` has.
    fn payloads(self, variant_name: &str) -> usize {
        usize::from(variant_name != LOOKUP.err)
    }
}

/// One result slot: where its tag and its payloads are kept.
#[derive(Clone, Debug)]
pub(super) struct ResultSlot {
    /// The local the slot stands for.
    name: String,
    /// The enum the slot holds a value of.
    of: SlotEnum,
    /// 0 while the slot holds `Ok`, 1 while it holds `Err`.
    tag: Var,
    /// The root that holds the `Ok` payload.
    ok: String,
    /// The root that holds the `Err` payload.
    err: String,
}

/// Whether a value of type `ty` is words that own nothing: a scalar, or a
/// plain class whose fields are such words, which a slot keeps as they are,
/// as a local keeps them, instead of boxing the instance for a boxed
/// `Result` to hold.
pub(super) fn plain_words(ty: &DirectType) -> bool {
    match ty {
        DirectType::Scalar(_) => true,
        DirectType::PlainClass(class) => class.fields.iter().all(|field| plain_words(&field.ty)),
        _ => false,
    }
}

/// The direct types of the payloads of a `Lookup` of `payload` when a slot
/// can hold them. Only numbers: the box of any other payload is what a
/// lookup slot keeps (see `native_codegen_lookups.rs`).
fn lookup_parts(
    ty: &Type,
    payload: &Type,
    classes: &HashMap<String, MirClass>,
) -> Option<(DirectType, DirectType)> {
    let unit = DirectType::Scalar(ScalarKind::Unit);
    let payload = direct_type(payload, classes).filter(|ty| plain_words(ty) && *ty != unit)?;
    (!aura_core::layout::names_type_param(ty)).then_some((payload, unit))
}

/// The direct types of the payloads of the `Result` type `ty` when a slot
/// can hold them: each a scalar, `None`, one box, a plain class of
/// numbers, or an inline union of scalars and boxes, such as
/// `Item | None`, which keeps its tag and payload words.
pub(super) fn slot_parts(
    ty: &Type,
    classes: &HashMap<String, MirClass>,
) -> Option<(DirectType, DirectType)> {
    let Type::Named(name, args) = ty else {
        return None;
    };
    // An enum of numbers is words wherever it is.
    if word_enums::direct_enum(ty, classes).is_some() {
        return None;
    }
    if let (true, [payload]) = (name == LOOKUP.name, args.as_slice()) {
        return lookup_parts(ty, payload, classes);
    }
    let [ok, err] = args.as_slice() else {
        return None;
    };
    if name != "Result" || aura_core::layout::names_type_param(ty) {
        return None;
    }
    let part = |ty: &Type| {
        direct_type(ty, classes).filter(|direct| match direct {
            DirectType::Scalar(_) | DirectType::Opaque(_) => true,
            DirectType::PlainClass(_) => plain_words(direct),
            // A callable member's words need its descriptor to release,
            // and the slot's empty words name none.
            DirectType::Union(union) => union
                .members
                .iter()
                .all(|member| matches!(member.ty, DirectType::Scalar(_) | DirectType::Opaque(_))),
            _ => false,
        })
    };
    Some((part(ok)?, part(err)?))
}

/// The words of a payload of type `ty` in a twin's results: none for
/// `None`.
pub(super) fn part_abi(ty: &DirectType) -> Vec<ScalarType> {
    if matches!(ty, DirectType::Scalar(ScalarKind::Unit)) {
        Vec::new()
    } else {
        ty.abi_types()
    }
}

/// Whether the two payloads share one result word, which holds the payload
/// of the variant the tag names.
fn shares_word(ok: &[ScalarType], err: &[ScalarType]) -> bool {
    ok == [types::I64] && err == [types::I64]
}

/// The results of a twin that returns a `Result` with these payloads: the
/// tag, then the payload words.
pub(super) fn twin_results(ok: &DirectType, err: &DirectType) -> Vec<ScalarType> {
    let (ok, err) = (part_abi(ok), part_abi(err));
    let mut results = vec![types::I64];
    if shares_word(&ok, &err) {
        results.push(types::I64);
    } else {
        results.extend(ok);
        results.extend(err);
    }
    results
}

/// What a twin returns as words.
#[derive(Clone, Debug)]
pub(super) enum TwinShape {
    /// A `Result`, with the direct types of its `Ok` and `Err` payloads.
    Result(DirectType, DirectType),
    /// A tuple, with the direct types of its elements.
    Tuple(Vec<DirectType>),
}

impl TwinShape {
    /// The shape of the return type `ty` of a function with a twin.
    pub(super) fn of(ty: &Type, classes: &HashMap<String, MirClass>) -> Option<Self> {
        match ty {
            Type::Tuple(_) => tuple_slots::slot_elements(ty, classes).map(Self::Tuple),
            _ => slot_parts(ty, classes).map(|(ok, err)| Self::Result(ok, err)),
        }
    }

    /// The results of the twin.
    pub(super) fn results(&self) -> Vec<ScalarType> {
        match self {
            Self::Result(ok, err) => twin_results(ok, err),
            Self::Tuple(elements) => elements.iter().flat_map(part_abi).collect(),
        }
    }
}

/// The function a call runs when the call names it.
pub(super) fn static_callee(callee: &CallTarget) -> Option<&str> {
    match callee {
        CallTarget::Name(name) => Some(name),
        CallTarget::Member {
            dispatch: Some(MethodDispatch::Static { function }),
            ..
        } => Some(function),
        _ => None,
    }
}

/// The function `value` runs when it is a call that names one.
fn called_function(value: &Rvalue) -> Option<&str> {
    match value {
        Rvalue::Call { callee, .. } => static_callee(callee),
        _ => None,
    }
}

pub(super) fn root_of(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

/// Whether `value` is a call that makes the box of a `Lookup` a slot reads
/// out: `list.get`, whose words native code reads instead when it can, or a
/// host function.
fn is_boxed_lookup(value: &Rvalue) -> bool {
    matches!(
        value,
        Rvalue::Call {
            callee: CallTarget::Runtime {
                op: RuntimeOp::List(ListOp::Get) | RuntimeOp::Host(_),
                ..
            },
            ..
        }
    )
}

/// The result slots of `function`, each with its type, and whether every `return` gives one
/// back. `holds` says whether a local may be a slot, `copies` whether a
/// `Result` type owns no box, so that a read of it is as good as a move,
/// and `returns` gives the return type of a function of the program.
fn function_slots<'a>(
    function: &'a MirFunction,
    holds: impl Fn(&str, &Type) -> bool,
    copies: impl Fn(&Type) -> bool,
    returns: impl Fn(&str) -> Option<&'a Type>,
) -> (HashMap<&'a str, &'a Type>, bool) {
    let params = function
        .params
        .iter()
        .map(|param| param.name.as_str())
        .collect::<HashSet<_>>();
    let mut candidates = function
        .local_types
        .iter()
        .filter(|local| {
            local.name != "self"
                && !params.contains(local.name.as_str())
                && holds(&local.name, &local.ty)
        })
        .map(|local| (local.name.as_str(), &local.ty))
        .collect::<HashMap<_, _>>();
    // `return Lookup.Missing` builds the variant in a temporary whose type
    // names no payload. It is moved into the local that does.
    let bare = |name: &str| {
        function
            .local_types
            .iter()
            .any(|local| local.name == name && local.ty == Type::named(LOOKUP.name))
    };
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        if let Instruction::Assign {
            target,
            value: Rvalue::Use(Operand::MovePlace(source)),
        } = instruction
        {
            if let Some(&ty) = candidates.get(target.as_str()) {
                if ty != &Type::named(LOOKUP.name) && bare(source) {
                    candidates.insert(source, ty);
                }
            }
        }
    }
    if candidates.is_empty() {
        return (HashMap::new(), false);
    }
    // Whether `operand` gives the whole of candidate `place` away: a move,
    // or a read of a `Result` that owns no box.
    let gives = |operand: &'a Operand| match operand {
        Operand::MovePlace(place) => Some(place.as_str()),
        Operand::Place(place) => candidates
            .get(place.as_str())
            .is_some_and(|ty| copies(ty))
            .then_some(place.as_str()),
        _ => None,
    };
    let mut rejected = HashSet::<&str>::new();
    let mut moves = Vec::<(&str, &str)>::new();
    let reject_mentions = |mentions: Vec<&'a str>, rejected: &mut HashSet<&'a str>| {
        for place in mentions {
            let root = root_of(place);
            if candidates.contains_key(root) {
                rejected.insert(root);
            }
        }
    };
    for block in &function.blocks {
        for instruction in &block.instructions {
            match instruction {
                Instruction::Release { place } if candidates.contains_key(place.as_str()) => {
                    continue
                }
                Instruction::Eval {
                    value: Operand::Place(place) | Operand::MovePlace(place),
                } if candidates.contains_key(place.as_str()) => continue,
                Instruction::Assign { target, value } => {
                    if let Some(ty) = candidates.get(target.as_str()) {
                        let built = match value {
                            Rvalue::EnumVariant {
                                enum_name,
                                variant_name,
                                payloads,
                            } => SlotEnum::of(ty).is_some_and(|slot| {
                                enum_name == slot.name
                                    && slot.has(variant_name)
                                    && payloads.len() == slot.payloads(variant_name)
                            }),
                            value if is_boxed_lookup(value) => SlotEnum::of(ty) == Some(LOOKUP),
                            Rvalue::Call {
                                callee, type_args, ..
                            } => {
                                type_args.is_empty()
                                    // A lookup slot keeps this one.
                                    && super::lookups::map_word_get(value).is_none()
                                    && static_callee(callee).and_then(&returns) == Some(*ty)
                            }
                            Rvalue::Use(source) => gives(source)
                                .is_some_and(|source| candidates.get(source) == Some(ty)),
                            _ => false,
                        };
                        if !built {
                            rejected.insert(target);
                        }
                    }
                    match value {
                        Rvalue::Use(source)
                            if candidates.contains_key(target.as_str())
                                && gives(source)
                                    .is_some_and(|source| candidates.contains_key(source)) =>
                        {
                            moves.push((target, gives(source).unwrap_or_default()));
                            continue;
                        }
                        Rvalue::VariantPayload {
                            scrutinee: Operand::Place(place) | Operand::MovePlace(place),
                            variant_name,
                            index: 0,
                        } if candidates
                            .get(place.as_str())
                            .and_then(|ty| SlotEnum::of(ty))
                            .is_some_and(|slot| slot.has(variant_name)) =>
                        {
                            continue
                        }
                        Rvalue::Try {
                            value,
                            releases_on_error,
                            ..
                        } if gives(value).is_some_and(|place| candidates.contains_key(place)) => {
                            let released = releases_on_error.iter().map(String::as_str).collect();
                            reject_mentions(released, &mut rejected);
                            continue;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::ReadLoan { target, .. } = instruction {
                mentions.push(target);
            }
            reject_mentions(mentions, &mut rejected);
        }
        match &block.terminator {
            Terminator::Match {
                scrutinee: Operand::Place(place),
                arms,
                ..
            } if candidates
                .get(place.as_str())
                .and_then(|ty| SlotEnum::of(ty))
                .is_some_and(|slot| {
                    arms.iter().all(|arm| {
                        !arm.wildcard
                            && arm
                                .variant_name
                                .as_deref()
                                .is_some_and(|name| slot.has(name))
                    })
                }) => {}
            Terminator::Return(operand)
                if gives(operand)
                    .is_some_and(|place| candidates.get(place) == Some(&&function.return_type)) => {
            }
            terminator => reject_mentions(terminator_place_mentions(terminator), &mut rejected),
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
        Terminator::Return(Operand::MovePlace(place) | Operand::Place(place)) => {
            candidates.contains_key(place.as_str())
        }
        // The fall-through of a match that covers every variant: nothing
        // reaches it.
        Terminator::Return(Operand::Unit) => true,
        Terminator::Return(_) => false,
        _ => true,
    });
    (candidates, returns_slots)
}

/// The result slots and twins of `module`. A module that does not state
/// ownership has none: its backends decide when a value is released, and a
/// slot follows the releases the module states.
pub(super) fn plan(
    module: &MirModule,
    classes: &HashMap<String, MirClass>,
    explicit_locals: &HashMap<String, crate::mir::ownership::ExplicitLocals>,
) -> ResultSlotPlan {
    let mut plan = ResultSlotPlan::default();
    if module.ownership != MirOwnership::Explicit {
        return plan;
    }
    plan.integer_methods = str_slots::integer_methods(module);
    plan.decimal_helpers = decimal_views::helpers(module);
    plan.views = str_slots::plan_views_for_formats(module, &plan.decimal_helpers);
    let return_types = module
        .functions
        .iter()
        .map(|function| (function.name.as_str(), &function.return_type))
        .collect::<HashMap<_, _>>();
    let mut called = HashSet::new();
    let mut candidates = Vec::new();
    for function in &module.functions {
        let locals = explicit_locals.get(&function.name);
        let (slots, returns_slots) = function_slots(
            function,
            |name, ty| {
                slot_parts(ty, classes).is_some_and(|(ok, err)| {
                    // A box in a slot is released where the module says.
                    locals.is_some_and(|locals| locals.tracked.contains(name))
                        || !(layout_owns_handles(&ok) || layout_owns_handles(&err))
                })
            },
            |ty| {
                slot_parts(ty, classes).is_some_and(|(ok, err)| {
                    !(layout_owns_handles(&ok) || layout_owns_handles(&err))
                })
            },
            |name| return_types.get(name).copied(),
        );
        if slots.is_empty() {
            continue;
        }
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            if let Instruction::Assign {
                target,
                value: Rvalue::Call { callee, .. },
            } = instruction
            {
                if slots.contains_key(target.as_str()) {
                    called.extend(static_callee(callee));
                }
            }
        }
        if returns_slots {
            candidates.push(function.name.as_str());
        }
        let mut slots = slots
            .into_iter()
            .map(|(name, ty)| (name.to_string(), ty.clone()))
            .collect::<Vec<_>>();
        slots.sort_by(|left, right| left.0.cmp(&right.0));
        plan.slots.insert(function.name.clone(), slots);
    }
    plan.twins = candidates
        .into_iter()
        .filter(|name| called.contains(name))
        .map(str::to_string)
        .collect();
    tuple_slots::add_to_plan(module, classes, explicit_locals, &mut plan);
    plan
}

/// Declares the storage of the result slots `names` of a function: for
/// each, a tag and a root for each payload. The roots are tracked, since a
/// slot releases them where the module releases the slot.
pub(super) fn declare_slots(
    builder: &mut dyn FunctionBackend,
    names: &[(String, Type)],
    classes: &HashMap<String, MirClass>,
    variable_index: &mut usize,
    variables: &mut HashMap<String, Vec<Var>>,
    variable_types: &mut HashMap<String, DirectType>,
    tracked: &mut HashSet<String>,
) -> HashMap<String, ResultSlot> {
    let mut slots = HashMap::new();
    for (name, ty) in names {
        let (of, (ok_ty, err_ty)) = SlotEnum::of(ty)
            .zip(slot_parts(ty, classes))
            .expect("a planned slot is a local of a type a slot can hold");
        let tag = Var(*variable_index as u32);
        *variable_index += 1;
        builder.declare_var(tag, types::I64);
        let zero = builder.iconst(types::I64, 0);
        builder.def_var(tag, zero);
        let ok = format!("{name}%ok");
        let err = format!("{name}%err");
        for (root, ty) in [(&ok, ok_ty), (&err, err_ty)] {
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
        }
        let slot = ResultSlot {
            name: name.clone(),
            of,
            tag,
            ok,
            err,
        };
        slots.insert(name.clone(), slot);
    }
    slots
}

impl FunctionCompiler<'_> {
    /// The result slot `operand` names.
    fn result_slot_of(&self, operand: &Operand) -> Option<ResultSlot> {
        match operand {
            Operand::Place(place) | Operand::MovePlace(place) => {
                self.result_slots.get(place.as_str()).cloned()
            }
            _ => None,
        }
    }

    /// The words a value of a payload's type goes into a slot as: the
    /// scalar, or a box the slot owns.
    pub(super) fn result_part_words(
        &mut self,
        value: ValueRef,
    ) -> std::result::Result<Vec<Val>, String> {
        if value.ty.owned_union().is_some() {
            return Ok(self.transfer_union_words(&value));
        }
        if !matches!(value.ty, DirectType::Opaque(_)) {
            return Ok(value.values);
        }
        let boxed = self.ensure_opaque(value)?;
        Ok(vec![self.transfer_owned_opaque_value(&boxed)])
    }

    /// The variables of `root`, a root a slot declared.
    pub(super) fn part_vars(&self, root: &str) -> Vec<Var> {
        self.local_vars(root)
            .expect("a slot declares its payload roots")
    }

    /// The type of `root`, a root a slot declared.
    pub(super) fn part_type(&self, root: &str) -> DirectType {
        self.local_type(root)
            .expect("a slot declares its payload roots")
    }

    /// A payload of a slot, from the root that holds it: taken when the
    /// read `moves` the slot. A slot that is read whole and not moved owns
    /// no box, so its words are the whole of the payload.
    fn read_result_part(&mut self, root: &str, moves: bool) -> ValueRef {
        let read = if moves {
            self.take_place(root)
        } else {
            self.load_root(root)
        };
        read.expect("a slot declares its payload roots")
    }

    /// Makes `slot`, which is empty, hold the variant `ok` names with the
    /// payload `words`.
    fn fill_result_slot(&mut self, slot: &ResultSlot, ok: bool, words: Vec<Val>) {
        let (held, other) = if ok {
            (&slot.ok, &slot.err)
        } else {
            (&slot.err, &slot.ok)
        };
        for (var, word) in self.part_vars(held).into_iter().zip(words) {
            self.builder.def_var(var, word);
        }
        let zeros = self.part_type(other).zero_values(&mut *self.builder);
        for (var, zero) in self.part_vars(other).into_iter().zip(zeros) {
            self.builder.def_var(var, zero);
        }
        let tag = self.builder.iconst(types::I64, i64::from(!ok));
        self.builder.def_var(slot.tag, tag);
    }

    /// Whether `slot` holds `Ok`, as a flag.
    fn result_slot_is_ok(&mut self, slot: &ResultSlot) -> Val {
        let tag = self.builder.use_var(slot.tag);
        self.builder.icmp_imm(IntCC::Equal, tag, 0)
    }

    /// Assigns to result slot `target`: a variant built in place, a move
    /// from another slot, or the result of a call, which comes back as
    /// words from a twin and as a box, read out here, from any other
    /// function.
    pub(super) fn compile_result_slot_assign(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> std::result::Result<(), String> {
        let slot = self.result_slots[target].clone();
        match value {
            Rvalue::EnumVariant {
                variant_name,
                payloads,
                ..
            } => {
                let ok = variant_name == slot.of.ok;
                let ty = self.part_type(if ok { &slot.ok } else { &slot.err });
                if payloads.is_empty() {
                    let words = ty.zero_values(&mut *self.builder);
                    self.fill_result_slot(&slot, ok, words);
                    return Ok(());
                }
                let loaded = self.load_operand_for_target(&payloads[0], &ty)?;
                let coerced = self.coerce_value(loaded, &ty)?;
                let words = self.result_part_words(coerced)?;
                self.fill_result_slot(&slot, ok, words);
                Ok(())
            }
            Rvalue::Use(operand) => {
                let moves = matches!(operand, Operand::MovePlace(_));
                let source = self
                    .result_slot_of(operand)
                    .expect("the plan moves a slot only into a slot");
                let tag = self.builder.use_var(source.tag);
                self.builder.def_var(slot.tag, tag);
                for (from, to) in [(&source.ok, &slot.ok), (&source.err, &slot.err)] {
                    let moved = self.read_result_part(from, moves);
                    let words = self.transfer_values(&moved);
                    for (var, word) in self.part_vars(to).into_iter().zip(words) {
                        self.builder.def_var(var, word);
                    }
                }
                Ok(())
            }
            // The plan leaves only a call.
            call => {
                let ty = self.type_of_place(target)?;
                self.lookup_words_wanted = slot.of == LOOKUP;
                let result = self.compile_call_for_slot(call, &ty);
                self.lookup_words_wanted = false;
                let (compiled, words) = result?;
                match words {
                    Some(words) => {
                        self.fill_result_slot_from_twin(&slot, &words);
                        Ok(())
                    }
                    None => self.unbox_into_result_slot(&slot, compiled),
                }
            }
        }
    }

    /// Compiles `call`, whose result of type `ty` goes into a slot: the
    /// words of the result when the call entered a twin, and otherwise the
    /// result itself.
    pub(super) fn compile_call_for_slot(
        &mut self,
        call: &Rvalue,
        ty: &DirectType,
    ) -> std::result::Result<(ValueRef, Option<Vec<Val>>), String> {
        self.result_twin_request = called_function(call)
            .filter(|name| self.result_twin_refs.contains(name))
            .map(str::to_string);
        let compiled = self.compile_rvalue_for_target(call, ty);
        self.result_twin_request = None;
        let words = self.result_twin_words.take();
        let compiled = compiled?;
        if words.is_some() {
            // The call's own result is the null the twin's words went in
            // place of.
            self.clear_temporary_opaque_owned(&compiled);
        }
        Ok((compiled, words))
    }

    /// `list.get(index)` where a `Lookup` of the element is kept in words,
    /// read where the list keeps the element. `None` for any other list.
    pub(super) fn compile_list_get_enum(
        &mut self,
        list: Val,
        index: Val,
        element_ty: &Type,
        element: &DirectType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let lookup = Type::Named(LOOKUP.name.to_string(), vec![element_ty.clone()]);
        let Some(ty) = word_enums::direct_enum(&lookup, &self.classes) else {
            return Ok(None);
        };
        self.lookup_words_wanted = true;
        let read = self.compile_list_get_words(list, index, element_ty, element)?;
        self.lookup_words_wanted = false;
        let (Some(_), Some(words)) = (read, self.result_twin_words.take()) else {
            return Ok(None);
        };
        let is_found = self.builder.icmp_imm(IntCC::Equal, words[0], 0);
        let payload = ValueRef {
            values: words[1..].to_vec(),
            ty: element.clone(),
        };
        self.lookup_in_words(ty, is_found, payload).map(Some)
    }

    /// The `Lookup` `ty`, kept in words, that holds `payload` when `is_found`.
    fn lookup_in_words(
        &mut self,
        ty: DirectType,
        is_found: Val,
        payload: ValueRef,
    ) -> std::result::Result<ValueRef, String> {
        let found = self.word_enum_from_values(&ty, LOOKUP.ok, vec![payload])?;
        let missing = self.word_enum_from_values(&ty, LOOKUP.err, Vec::new())?;
        let values = found
            .values
            .into_iter()
            .zip(missing.values)
            .map(|(found, missing)| self.builder.select(is_found, found, missing))
            .collect();
        Ok(ValueRef { values, ty })
    }

    /// The next element a `for` loop over a set of scalars reads, as a
    /// `Lookup` in words. `None` for a set of anything else.
    pub(super) fn compile_set_index_enum(
        &mut self,
        set: Val,
        index: Val,
        element_ty: &Type,
        element: &DirectType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let lookup = Type::Named(LOOKUP.name.to_string(), vec![element_ty.clone()]);
        let (Some(ty), Some(kind)) = (
            word_enums::direct_enum(&lookup, &self.classes),
            ScalarElement::of(element_ty),
        ) else {
            return Ok(None);
        };
        let kind = ScalarKind::of_element(kind).direct_kind_word();
        let kind = self.builder.iconst(types::I64, kind);
        let slot = self.builder.create_sized_stack_slot(8, 3);
        let slot = self.builder.stack_addr(types::I64, slot, 0);
        let is_found = self
            .builder
            .call(
                self.runtime[RuntimeFn::SetIndexScalar],
                &[set, index, kind, slot],
            )
            .results[0];
        let is_found = self.builder.icmp_imm(IntCC::NotEqual, is_found, 0);
        let abi = element.abi_types()[0];
        let value = self.builder.load(abi, MemFlags::trusted(), slot, 0);
        let payload = ValueRef {
            values: vec![value],
            ty: element.clone(),
        };
        self.lookup_in_words(ty, is_found, payload).map(Some)
    }

    /// `sync.Map[int64, int64].get(key)`: the number is copied out under the
    /// map's lock into the words of the `Lookup` `ty`.
    pub(super) fn compile_sync_map_get_words(
        &mut self,
        map: Val,
        key: Val,
        ty: &DirectType,
    ) -> std::result::Result<ValueRef, String> {
        let slot = self.builder.create_sized_stack_slot(8, 3);
        let slot = self.builder.stack_addr(types::I64, slot, 0);
        let is_found = self
            .builder
            .call(self.runtime[RuntimeFn::SyncMapGetWord], &[map, key, slot])
            .results[0];
        let is_found = self.builder.icmp_imm(IntCC::NotEqual, is_found, 0);
        let word = self.builder.load(types::I64, MemFlags::trusted(), slot, 0);
        let payload = ValueRef {
            values: vec![word],
            ty: DirectType::Scalar(ScalarKind::Int64),
        };
        self.lookup_in_words(ty.clone(), is_found, payload)
    }

    /// `list.get(index)` for a slot: the words of the `Lookup`, read where
    /// the list keeps the element, which leave a null in place of its box.
    /// `None` when no slot asked for them, or the list keeps no such words.
    pub(super) fn compile_list_get_words(
        &mut self,
        list: Val,
        index: Val,
        element_ty: &Type,
        element: &DirectType,
    ) -> std::result::Result<Option<ValueRef>, String> {
        if !std::mem::take(&mut self.lookup_words_wanted) || !plain_words(element) {
            return Ok(None);
        }
        let record = self.plain_record(element)?;
        let scalar = ScalarElement::of(element_ty);
        // `None` has no words to read.
        let empty = *element == DirectType::Scalar(ScalarKind::Unit);
        if record.is_none() && scalar.is_none() && !empty {
            return Ok(None);
        }
        let len = self.emit_list_len(list, record.is_some());
        // A negative index counts from the end.
        let from_end = self.builder.iadd(len, index);
        let negative = self.builder.icmp_imm(IntCC::SignedLessThan, index, 0);
        let position = self.builder.select(negative, from_end, index);
        let inside = self.builder.icmp(IntCC::UnsignedLessThan, position, len);
        let found_block = self.builder.create_block();
        let missing_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        for abi in element.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        self.builder
            .brif(inside, found_block, &[], missing_block, &[]);

        self.builder.switch_to_block(found_block);
        self.builder.seal_block(found_block);
        // The index is in range, so no read reports a place.
        let line = self.builder.iconst(types::I64, 0);
        let mut words = vec![self.builder.iconst(types::I64, 0)];
        match (record, scalar) {
            (Some(record), _) => {
                let read =
                    self.emit_plain_list_read(&record, list, position, true, line, line, element);
                words.extend(read.values);
            }
            (None, Some(kind)) => {
                let bits = self.emit_scalar_list_read(list, position, kind, true, line, line)?;
                words.push(if kind.is_float() {
                    self.builder.bitcast(types::F64, bits)
                } else {
                    bits
                });
            }
            (None, None) => words.push(self.builder.iconst(types::I64, 0)),
        }
        self.builder.jump(join_block, &words);

        self.builder.switch_to_block(missing_block);
        self.builder.seal_block(missing_block);
        let mut words = vec![self.builder.iconst(types::I64, 1)];
        words.extend(element.zero_values(&mut *self.builder));
        self.builder.jump(join_block, &words);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.result_twin_words = Some(self.builder.block_params(join_block).to_vec());
        Ok(Some(ValueRef {
            values: vec![self.builder.iconst(types::I64, 0)],
            ty: DirectType::Opaque(Type::Named(
                LOOKUP.name.to_string(),
                vec![element_ty.clone()],
            )),
        }))
    }

    /// Makes `slot` hold the `Result` a twin returned as `words`.
    fn fill_result_slot_from_twin(&mut self, slot: &ResultSlot, words: &[Val]) {
        let ok_ty = self.part_type(&slot.ok);
        let err_ty = self.part_type(&slot.err);
        let (ok_abi, err_abi) = (part_abi(&ok_ty), part_abi(&err_ty));
        let tag = words[0];
        self.builder.def_var(slot.tag, tag);
        let (ok_words, err_words) = if shares_word(&ok_abi, &err_abi) {
            let is_ok = self.builder.icmp_imm(IntCC::Equal, tag, 0);
            let zero = self.builder.iconst(types::I64, 0);
            (
                vec![self.builder.select(is_ok, words[1], zero)],
                vec![self.builder.select(is_ok, zero, words[1])],
            )
        } else {
            let (ok_words, err_words) = words[1..].split_at(ok_abi.len());
            (ok_words.to_vec(), err_words.to_vec())
        };
        for (root, ty, words) in [(&slot.ok, ok_ty, ok_words), (&slot.err, err_ty, err_words)] {
            // `None` travels in no word.
            let words = if words.is_empty() {
                ty.zero_values(&mut *self.builder)
            } else {
                words
            };
            for (var, word) in self.part_vars(root).into_iter().zip(words) {
                self.builder.def_var(var, word);
            }
        }
    }

    /// The words a twin returns for the `Result` `slot` holds. The slot's
    /// boxes go with them.
    fn result_slot_twin_words(&mut self, slot: &ResultSlot) -> Vec<Val> {
        let tag = self.builder.use_var(slot.tag);
        let ok = self.read_result_part(&slot.ok, true);
        let err = self.read_result_part(&slot.err, true);
        let (ok_abi, err_abi) = (part_abi(&ok.ty), part_abi(&err.ty));
        let ok_words = self.transfer_values(&ok);
        let err_words = self.transfer_values(&err);
        let mut words = vec![tag];
        if shares_word(&ok_abi, &err_abi) {
            let is_ok = self.builder.icmp_imm(IntCC::Equal, tag, 0);
            words.push(self.builder.select(is_ok, ok_words[0], err_words[0]));
        } else {
            // `None` travels in no word.
            words.extend(ok_words.into_iter().take(ok_abi.len()));
            words.extend(err_words.into_iter().take(err_abi.len()));
        }
        words
    }

    /// The body a call of `name` enters: its twin, when the call's result
    /// goes into a result slot.
    pub(super) fn result_twin_callee(&mut self, name: &str, callee: FuncRef) -> FuncRef {
        if self.result_twin_request.as_deref() != Some(name) {
            return callee;
        }
        // Only a function with a twin is asked for.
        self.result_twin_called = true;
        self.result_twin_refs
            .get(name, &mut *self.builder)
            .expect("a requested twin was declared")
    }

    /// Takes the words of the `Result` out of the results of a call that
    /// entered the twin of `name`, and leaves a null where the function's
    /// own symbol returns the `Result`'s box. Any other call's results stay
    /// as they are.
    pub(super) fn take_result_twin_words(&mut self, name: &str, mut results: Vec<Val>) -> Vec<Val> {
        if !std::mem::take(&mut self.result_twin_called) {
            return results;
        }
        let shape = self
            .function_return_types
            .get(name)
            .and_then(|ty| TwinShape::of(&direct_type_to_type(ty), &self.classes));
        let count = shape
            .expect("a twin returns a value a slot can hold")
            .results()
            .len();
        let rest = results.split_off(count);
        self.result_twin_words = Some(results);
        let mut results = vec![self.builder.iconst(types::I64, 0)];
        results.extend(rest);
        results
    }

    /// Reads the boxed `Result` `loaded` into `slot`: the payload of the
    /// variant it holds moves out of an owned box, or is copied from a
    /// borrowed one, and an owned box is released.
    fn unbox_into_result_slot(
        &mut self,
        slot: &ResultSlot,
        loaded: ValueRef,
    ) -> std::result::Result<(), String> {
        let value = self.ensure_opaque(loaded)?;
        let owned = self.temporary_owns_opaque(&value);
        if owned {
            // Each branch below releases the box itself.
            self.clear_temporary_opaque_owned(&value);
        }
        let object = value.values[0];
        let SlotEnum { name, ok, .. } = slot.of;
        let is_ok = match self.typed_variant_test(object, &value.ty, ok, |this| {
            this.variant_matches_value(object, name, ok)
        })? {
            Some(is_ok) => is_ok,
            None => self.variant_matches_value(object, name, ok)?,
        };
        let ok_block = self.builder.create_block();
        let err_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.brif(is_ok, ok_block, &[], err_block, &[]);
        // The call's arguments stay owned through both branches, and end
        // with the instruction.
        let caller_owned = self.layout_scratch.clone();
        for (block, ok) in [(ok_block, true), (err_block, false)] {
            self.builder.switch_to_block(block);
            self.builder.seal_block(block);
            self.layout_scratch = caller_owned.clone();
            if owned {
                self.mark_temporary_opaque_owned(&value);
            }
            let root = if ok { &slot.ok } else { &slot.err };
            let variant = slot.of.variant(ok);
            let ty = self.part_type(root);
            let payload = if slot.of.payloads(variant) == 0 {
                unit_value(&mut *self.builder)
            } else {
                self.compile_try_payload(&value, variant, &ty, owned)?
            };
            if owned {
                self.clear_temporary_opaque_owned(&value);
                self.release_opaque_handle(object);
            }
            let coerced = self.coerce_value(payload, &ty)?;
            let words = self.result_part_words(coerced)?;
            self.fill_result_slot(slot, ok, words);
            self.release_temporary_owned_since(&caller_owned);
            self.builder.jump(join_block, &[]);
        }
        self.restore_scratch_after_branches(caller_owned);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(())
    }

    /// The payload of variant `variant_name` of the result slot `scrutinee`
    /// names: the slot's own when the read moves the slot, and otherwise a
    /// scalar or the payload's box, which the reader shares. `None` when
    /// `scrutinee` names no result slot.
    pub(super) fn compile_result_slot_payload(
        &mut self,
        scrutinee: &Operand,
        variant_name: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(slot) = self.result_slot_of(scrutinee) else {
            return Ok(None);
        };
        let root = if variant_name == slot.of.ok {
            &slot.ok
        } else {
            &slot.err
        };
        let payload = self.read_result_part(root, matches!(scrutinee, Operand::MovePlace(_)));
        // The payload took its type's tag when it went into the slot.
        if let (DirectType::Opaque(_), [word]) = (&payload.ty, payload.values.as_slice()) {
            self.shaped_boxes.insert(*word);
        }
        Ok(Some(payload))
    }

    /// Releases the payload boxes result slot `place` holds and leaves it
    /// empty. Returns false when `place` is no result slot.
    pub(super) fn release_result_slot(&mut self, place: &str) -> std::result::Result<bool, String> {
        let Some(slot) = self.result_slots.get(place).cloned() else {
            return Ok(false);
        };
        for root in [&slot.ok, &slot.err] {
            self.release_slot_root(root)?;
        }
        Ok(true)
    }

    /// Releases the box `root`, a root a slot declared, holds, if it holds
    /// one, and leaves the root empty.
    pub(super) fn release_slot_root(&mut self, root: &str) -> std::result::Result<(), String> {
        let ty = self.part_type(root);
        if !layout_owns_handles(&ty) {
            return Ok(());
        }
        if ty.owned_union().is_some() {
            // The tag of the union names its active member, and the empty
            // words of a payload the slot does not hold hold a null handle,
            // which releases nothing.
            self.release_root_words(root)?;
            let zeros = ty.zero_values(&mut *self.builder);
            for (var, zero) in self.part_vars(root).into_iter().zip(zeros) {
                self.builder.def_var(var, zero);
            }
            return Ok(());
        }
        // Whether the root holds a box is known only when the program runs.
        let var = self.part_vars(root)[0];
        let held = self.builder.use_var(var);
        let release_block = self.builder.create_block();
        let done_block = self.builder.create_block();
        self.builder.brif(held, release_block, &[], done_block, &[]);
        self.builder.switch_to_block(release_block);
        self.builder.seal_block(release_block);
        self.release_opaque_handle(held);
        self.builder.jump(done_block, &[]);
        self.builder.switch_to_block(done_block);
        self.builder.seal_block(done_block);
        let null = self.builder.iconst(types::I64, 0);
        self.builder.def_var(var, null);
        Ok(())
    }

    /// The `try` of a result slot: `Ok`'s payload moves into `target`, and
    /// `Err`'s payload returns from the function. Returns false when
    /// `try_value` names no result slot.
    pub(super) fn compile_result_slot_try(
        &mut self,
        target: &str,
        target_ty: &DirectType,
        try_value: &Operand,
        releases_on_error: &[String],
        from: Option<&str>,
    ) -> std::result::Result<bool, String> {
        let Some(slot) = self.result_slot_of(try_value) else {
            return Ok(false);
        };
        let moves = matches!(try_value, Operand::MovePlace(_));
        let source_ty = self.type_of_place(&slot.name)?;
        let (source_error_ty, target_error_ty) = self.try_error_types(target, &source_ty)?;
        let is_ok = self.result_slot_is_ok(&slot);
        let ok_block = self.builder.create_block();
        let err_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.brif(is_ok, ok_block, &[], err_block, &[]);

        self.builder.switch_to_block(ok_block);
        self.builder.seal_block(ok_block);
        let payload = self.read_result_part(&slot.ok, moves);
        if let (DirectType::Opaque(_), [word]) = (&payload.ty, payload.values.as_slice()) {
            self.shaped_boxes.insert(*word);
        }
        let coerced = self.coerce_value(payload, target_ty)?;
        self.store_place(target, coerced)?;
        self.release_all_temporary_owned();
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(err_block);
        self.builder.seal_block(err_block);
        let error = self.read_result_part(&slot.err, moves);
        self.compile_result_error_return(
            error,
            &source_error_ty,
            &target_error_ty,
            releases_on_error,
            from,
        )?;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// The box of variant `variant` of the function's `Result`, which holds
    /// `payload`.
    fn box_returned_result(
        &mut self,
        of: SlotEnum,
        variant: &str,
        payload: ValueRef,
    ) -> std::result::Result<ValueRef, String> {
        let return_type = self.return_type.clone();
        if let Some(ty) = word_enums::direct_enum(&return_type, &self.classes) {
            return self.word_enum_from_values(&ty, variant, vec![payload]);
        }
        let payloads = if of.payloads(variant) == 0 {
            &[]
        } else {
            std::slice::from_ref(&payload)
        };
        let built = self.construct_variant_in_place_from_values(&return_type, variant, payloads)?;
        match built {
            Some(built) => Ok(built),
            // A `Result` that is not kept in place is built by the runtime.
            None => self.compile_enum_variant_from_values(
                of.name,
                variant,
                payloads.to_vec(),
                return_type,
            ),
        }
    }

    /// Returns `Result.Err(error)` from the function, with `error`
    /// converted when the function's error type differs: as words from a
    /// twin, and as a box from the function's own symbol.
    pub(super) fn compile_result_error_return(
        &mut self,
        error: ValueRef,
        source_error_ty: &Type,
        target_error_ty: &Type,
        releases_on_error: &[String],
        from: Option<&str>,
    ) -> std::result::Result<(), String> {
        let error = if source_error_ty == target_error_ty {
            error
        } else {
            let from = from.ok_or("direct backend `try` names no `From` conversion")?;
            self.convert_try_error_via_from(error, from, source_error_ty)?
        };
        let Some(TwinShape::Result(ok_ty, err_ty)) = self.result_twin_body.clone() else {
            let built = self.box_returned_result(RESULT, "Err", error)?;
            return self.emit_return_value(built, releases_on_error);
        };
        let coerced = self.coerce_value(error, &err_ty)?;
        let err_words = self.result_part_words(coerced)?;
        let mut words = vec![self.builder.iconst(types::I64, 1)];
        if shares_word(&part_abi(&ok_ty), &part_abi(&err_ty)) {
            words.extend(err_words);
        } else {
            // `None` travels in no word.
            let zeros = ok_ty.zero_values(&mut *self.builder);
            words.extend(zeros.into_iter().take(part_abi(&ok_ty).len()));
            words.extend(err_words.into_iter().take(part_abi(&err_ty).len()));
        }
        self.release_union_read_buffers();
        self.emit_return_words(words, releases_on_error)
    }

    /// The error return of a `try` in a twin whose operand is a boxed
    /// `Result`: the error moves out of the box and returns as words.
    pub(super) fn compile_twin_try_error_return(
        &mut self,
        value: &ValueRef,
        source_is_owned: bool,
        source_error_ty: &Type,
        target_error_ty: &Type,
        releases_on_error: &[String],
        from: Option<&str>,
    ) -> std::result::Result<(), String> {
        if source_is_owned {
            self.mark_temporary_opaque_owned(value);
        }
        let source_error = direct_type(source_error_ty, &self.classes)
            .unwrap_or(DirectType::Opaque(source_error_ty.clone()));
        let payload = self.compile_try_payload(value, "Err", &source_error, source_is_owned)?;
        if source_is_owned {
            self.clear_temporary_opaque_owned(value);
            self.release_opaque_handle(value.values[0]);
        }
        let payload = self.coerce_value(payload, &source_error)?;
        self.compile_result_error_return(
            payload,
            source_error_ty,
            target_error_ty,
            releases_on_error,
            from,
        )
    }

    /// A match on a result slot tests its tag. Returns false when
    /// `scrutinee` names no result slot.
    pub(super) fn compile_result_slot_match(
        &mut self,
        block_label: &str,
        scrutinee: &Operand,
        arms: &[crate::mir::MirMatchArm],
        otherwise: &str,
    ) -> std::result::Result<bool, String> {
        let Some(slot) = self.result_slot_of(scrutinee) else {
            return Ok(false);
        };
        self.release_all_temporary_owned();
        for arm in arms {
            let arm_block = self.compiled_block(&arm.label)?;
            let is_ok = self.result_slot_is_ok(&slot);
            let next_block = self.builder.create_block();
            if arm.variant_name.as_deref() == Some(slot.of.ok) {
                self.builder.brif(is_ok, arm_block, &[], next_block, &[]);
            } else {
                self.builder.brif(is_ok, next_block, &[], arm_block, &[]);
            }
            self.builder.switch_to_block(next_block);
            self.builder.seal_block(next_block);
        }
        if self.closed_matches.contains(block_label) {
            self.builder.trap(TrapCode::User(2));
        } else {
            let otherwise = self.compiled_block(otherwise)?;
            self.builder.jump(otherwise, &[]);
        }
        Ok(true)
    }

    /// Returns the `Result` a result slot holds: as words from a twin, and
    /// as a box, built here, from the function's own symbol. Returns false
    /// when `operand` names no result slot.
    pub(super) fn compile_result_slot_return(
        &mut self,
        operand: &Operand,
    ) -> std::result::Result<bool, String> {
        let Some(slot) = self.result_slot_of(operand) else {
            if self.result_twin_body.is_none() {
                return Ok(false);
            }
            // A twin returns only result slots, but for the fall-through
            // of a match that covers every variant, which nothing reaches.
            self.release_all_temporary_owned();
            self.builder.trap(TrapCode::User(2));
            return Ok(true);
        };
        self.flush_deferred_traps();
        self.release_unconsumed_retains();
        if self.result_twin_body.is_some() {
            let words = self.result_slot_twin_words(&slot);
            self.release_union_read_buffers();
            self.emit_return_words(words, &[])?;
            return Ok(true);
        }
        let return_type = self.return_type.clone();
        let is_ok = self.result_slot_is_ok(&slot);
        let ok_block = self.builder.create_block();
        let err_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder.brif(is_ok, ok_block, &[], err_block, &[]);
        for (block, root, variant) in [
            (ok_block, &slot.ok, slot.of.ok),
            (err_block, &slot.err, slot.of.err),
        ] {
            self.builder.switch_to_block(block);
            self.builder.seal_block(block);
            let payload = self.read_result_part(root, true);
            let built = self.box_returned_result(slot.of, variant, payload)?;
            let handle = self.transfer_opaque_arg(&built);
            self.release_all_temporary_owned();
            self.builder.jump(join_block, &[handle]);
        }
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let handle = self.builder.block_params(join_block)[0];
        let built = self.owned_opaque_result(vec![handle], return_type);
        self.emit_return_value(built, &[])?;
        Ok(true)
    }
}

#[cfg(test)]
#[path = "native_codegen_result_slots_tests.rs"]
mod tests;
