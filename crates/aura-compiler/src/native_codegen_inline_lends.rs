//! Lends of an object held in another object's field, as
//! `self.inner.get(i)` and `read(outer.inner)` make them.
//!
//! A class keeps an object it holds inline: the inner object's fields are
//! bytes of the outer one's block, and it has no box. A call takes an
//! object as a box, so without a lend the caller copies the inner object
//! out into a new box, and a call that may change it copies it back.
//! [`lend_inline_objects`] puts a `Lend` and an `EndLend` around such a
//! call instead, and the lend gives the callee a box whose list view names
//! the bytes in the outer block as its own (see
//! `aura_direct_instance_lend_inline` in the runtime). The callee reads and
//! changes the fields where they lie, with the code it runs for any object.
//!
//! The function makes the box at the first lend of a place and keeps it in
//! a variable of its own. A later lend of the place stores the new block's
//! address in it, so in a loop a lend costs a few loads and stores. The box
//! is kept while a call hands it back as it was: the same box, with no
//! other holder, showing the same block. Otherwise the runtime ends the
//! lend, and the next one makes a new box. The task's ledger holds the box,
//! so a failure frees it, and every return releases it.
//!
//! These lends differ from the ones the lending pass makes: the place
//! never becomes empty. A call may so read the outer object through another
//! argument, which can be the same instance under another name. When the
//! outer object is out of its layout, the lend copies the inner object and
//! its end stores or releases the copy, as the call did before.
//!
//! A use of a generic class with its type arguments, such as
//! `Deque[int64]`, has a layout like any other class. An object whose type
//! still names a type parameter, or one in such an object, has no fixed
//! layout, so it is never inline. A `mut` method called on it, as an iterator adapter calls
//! `self.source.next()`, takes the object out of its field for the call:
//! a copy would share the lists inside it, and the method's first change
//! of one would copy the list. The outer object is exclusively the call's
//! meanwhile, but after a failure a cleanup or a drop hook may read it, so
//! an object either could reach is copied (see `may_empty_place`).
//!
//! A call that may change an inline object must leave its box where it is: a
//! callee that swapped it with another would keep a box of bytes that are
//! no longer its own. [`box_keepers`] finds the parameters that qualify.

use std::collections::{HashMap, HashSet};

use super::classes::{ClassRecord, SlotKind};
use super::*;

/// The start of the names of the temporaries [`lend_inline_objects`] makes.
/// The lending pass numbers its own `%tN`.
const TEMPORARY_PREFIX: &str = "%inline";
/// The start of the names of the temporaries it makes for a collection in a
/// lent object.
const COLLECTION_PREFIX: &str = "%lent_in";

/// The start of the names of the loans [`select_whole_elements`] begins.
const ELEMENT_PREFIX: &str = "%element";

/// Whether any of `types` names a type parameter.
fn names_type_params(types: &[Type]) -> bool {
    let mut params = BTreeSet::new();
    for ty in types {
        collect_type_params_from_type(ty, &mut params);
    }
    !params.is_empty()
}

/// Whether `local` is a temporary [`lend_inline_objects`] made.
pub(super) fn is_inline_lend_temp(local: &str) -> bool {
    local.starts_with(TEMPORARY_PREFIX)
}

/// The inline lends of `function` by the box they may share: the
/// temporaries of one place's lends to different calls. A call that takes
/// one place twice needs two boxes for it.
pub(super) fn inline_lend_groups(function: &MirFunction) -> Vec<Vec<String>> {
    let mut groups = std::collections::BTreeMap::<(&str, usize), Vec<String>>::new();
    for block in &function.blocks {
        let mut open = Vec::<&str>::new();
        for instruction in &block.instructions {
            match instruction {
                Instruction::Lend { place, temp, .. } if is_inline_lend_temp(temp) => {
                    let taken = open.iter().filter(|other| *other == place).count();
                    open.push(place);
                    groups.entry((place, taken)).or_default().push(temp.clone());
                }
                Instruction::EndLend { temp, .. } if is_inline_lend_temp(temp) => {
                    open.pop();
                }
                _ => {}
            }
        }
    }
    groups.into_values().collect()
}

/// A parameter of a function: its name, or `self`.
pub(super) type Slot = (String, String);

/// The classes, functions and borrowed parameters a planned lend depends on.
pub(super) struct Program<'m> {
    classes: HashMap<String, MirClass>,
    enums: HashMap<&'m str, &'m crate::mir::MirEnum>,
    pub(super) functions: HashMap<&'m str, &'m MirFunction>,
    borrowing: std::collections::BTreeMap<String, crate::mir::ownership::BorrowingCallee>,
}

impl<'m> Program<'m> {
    pub(super) fn of(module: &'m MirModule) -> Self {
        Self {
            classes: module
                .classes
                .iter()
                .map(|class| (class.name.clone(), class.clone()))
                .collect(),
            enums: module
                .enums
                .iter()
                .map(|declared| (declared.name.as_str(), declared))
                .collect(),
            functions: module
                .functions
                .iter()
                .map(|function| (function.name.as_str(), function))
                .collect(),
            borrowing: crate::mir::ownership::kept_arguments(module),
        }
    }

    /// The class whose objects another class keeps inline: it is not Copy
    /// and has no C layout. A generic class is one when `ty` names what each
    /// of its type parameters stands for.
    pub(super) fn inline_class(&self, ty: &Type) -> Option<&MirClass> {
        let Type::Named(name, args) = ty else {
            return None;
        };
        self.classes.get(name).filter(|class| {
            class.type_params.len() == args.len()
                && !class.copy
                && class.c_layout.is_none()
                && !names_type_params(args)
        })
    }

    /// The type of `field` of an object of the inline class `ty`.
    pub(super) fn inline_class_field(&self, ty: &Type, field: &str) -> Option<Type> {
        let class = self.inline_class(ty)?;
        let field = class
            .fields
            .iter()
            .find(|candidate| candidate.name == field)?;
        let Type::Named(_, args) = ty else {
            return None;
        };
        if args.is_empty() {
            return Some(field.ty.clone());
        }
        let substitutions = class
            .type_params
            .iter()
            .cloned()
            .zip(args.iter().cloned())
            .collect();
        Some(substitute_type(&field.ty, &substitutions))
    }

    pub(super) fn root_type(&self, function: &MirFunction, root: &str) -> Option<Type> {
        function
            .params
            .iter()
            .find(|param| param.name == root)
            .map(|param| param.ty.clone())
            .or_else(|| {
                function
                    .local_types
                    .iter()
                    .find(|local| local.name == root)
                    .map(|local| local.ty.clone())
            })
    }

    pub(super) fn classes(&self) -> &HashMap<String, MirClass> {
        &self.classes
    }

    /// The type of the value the field path `path` reaches in a `ty` value,
    /// through generic classes too.
    pub(super) fn field_type(&self, ty: &Type, path: &str) -> Option<Type> {
        let mut ty = ty.clone();
        for field in path.split('.') {
            let Type::Named(name, args) = &ty else {
                return None;
            };
            let class = self
                .classes
                .get(name)
                .filter(|class| class.c_layout.is_none())?;
            let declared = &class
                .fields
                .iter()
                .find(|candidate| candidate.name == field)?
                .ty;
            let arguments = class
                .type_params
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect();
            ty = substitute_type(declared, &arguments);
        }
        Some(ty)
    }

    /// The type of the value at `place`, a local or a field path from one.
    pub(super) fn place_type(&self, function: &MirFunction, place: &str) -> Option<Type> {
        match place.split_once('.') {
            Some((root, path)) => self.field_type(&self.root_type(function, root)?, path),
            None => self.root_type(function, place),
        }
    }

    /// The type of the value a field path names, through generic classes
    /// too, unless it is a builtin collection or a Copy value.
    fn held_object_type(&self, function: &MirFunction, place: &str) -> Option<Type> {
        let (root, path) = place.split_once('.')?;
        let ty = self.field_type(&self.root_type(function, root)?, path)?;
        match &ty {
            Type::Named(name, _) => !self.classes.get(name)?.copy,
            Type::TypeParam(_) => true,
            _ => false,
        }
        .then_some(ty)
    }

    /// The type of the object `place` names as the payload of an optional
    /// or other union at the place around it, unless it is a Copy value.
    fn union_object_type(&self, function: &MirFunction, place: &str) -> Option<Type> {
        let (union, member) = union_payload_place(place)?;
        let Type::Union(union) = self.place_type(function, union)? else {
            return None;
        };
        let ty = union.members.get(member)?;
        self.inline_class(ty)?;
        Some(ty.clone())
    }

    /// The type of the object `place` names when it lies inline in the
    /// instance at the place's root.
    fn inline_object_type(&self, function: &MirFunction, place: &str) -> Option<Type> {
        let (root, path) = place.split_once('.')?;
        self.inline_field_type(&self.root_type(function, root)?, path)
    }

    /// The type of the object that `path` reaches inline in a `ty` value.
    fn inline_field_type(&self, ty: &Type, path: &str) -> Option<Type> {
        let mut ty = ty.clone();
        for field in path.split('.') {
            ty = self.inline_class_field(&ty, field)?;
        }
        self.inline_class(&ty)?;
        (!self.is_words(&ty)).then_some(ty)
    }

    /// Whether a `ty` value may lead to a `target` value: hold one, or keep
    /// something whose contents its type does not say, as a closure does.
    pub(super) fn may_reach(&self, ty: &Type, target: &Type) -> bool {
        let mut seen = Vec::new();
        let mut work = vec![ty.clone()];
        while let Some(ty) = work.pop() {
            if ty == *target {
                return true;
            }
            if seen.contains(&ty) {
                continue;
            }
            match &ty {
                Type::Unit => {}
                Type::Tuple(parts) => work.extend(parts.iter().cloned()),
                Type::Union(union) => work.extend(union.members.iter().cloned()),
                Type::Named(name, args) => {
                    let declared = if let Some(class) = self.classes.get(name) {
                        let fields = class.fields.iter().map(|field| &field.ty);
                        Some((&class.type_params, fields.collect::<Vec<_>>()))
                    } else {
                        self.enums.get(name.as_str()).map(|declared| {
                            let payloads = declared
                                .variants
                                .iter()
                                .flat_map(|variant| &variant.payloads);
                            (&declared.type_params, payloads.collect())
                        })
                    };
                    match declared {
                        Some((params, parts)) => {
                            let arguments = params.iter().cloned().zip(args.iter().cloned());
                            let arguments = arguments.collect();
                            // A type that names itself with ever larger
                            // arguments never ends.
                            if seen.len() > 256 {
                                return true;
                            }
                            work.extend(
                                parts
                                    .into_iter()
                                    .map(|part| substitute_type(part, &arguments)),
                            );
                        }
                        None if matches!(name.as_str(), "list" | "dict" | "set" | "Array") => {
                            work.extend(args.iter().cloned());
                        }
                        None if matches!(
                            direct_type(&ty, &self.classes),
                            Some(DirectType::Scalar(_))
                        ) || name == "str" => {}
                        None => return true,
                    }
                }
                _ => return true,
            }
            seen.push(ty);
        }
        false
    }

    /// Whether generated code keeps a `ty` value as the words of its
    /// scalars, with no box: a call takes it as those words.
    pub(super) fn is_words(&self, ty: &Type) -> bool {
        matches!(
            direct_type(ty, &self.classes),
            Some(DirectType::PlainClass(_))
        )
    }
}

/// The function a call runs and what it passes: the receiver, when it has
/// one, then each argument, with the place each is written back to.
struct CallSlots<'i> {
    function: &'i str,
    receiver: Option<(&'i Operand, Option<&'i String>)>,
    args: &'i [MirArg],
}

fn call_slots(value: &Rvalue) -> Option<CallSlots<'_>> {
    let Rvalue::Call { callee, args, .. } = value else {
        return None;
    };
    match callee {
        CallTarget::Name(function) => Some(CallSlots {
            function,
            receiver: None,
            args,
        }),
        CallTarget::Member {
            object,
            receiver_place,
            dispatch: Some(MethodDispatch::Static { function }),
            ..
        }
        | CallTarget::TraitMember {
            object,
            receiver_place,
            dispatch: Some(MethodDispatch::Static { function }),
            ..
        } => Some(CallSlots {
            function,
            receiver: Some((object, receiver_place.as_ref())),
            args,
        }),
        _ => None,
    }
}

/// The `mut` receivers and parameters whose function hands back the box it
/// was given and stores it nowhere: it names the whole parameter only to
/// pass it on to a parameter of this kind, or to one its callee borrows.
/// A list may also be read, changed, and resized: its box stays the same
/// one through each operation [`keeps_list_box`] names.
pub(super) fn box_keepers(module: &MirModule, program: &Program<'_>) -> HashSet<Slot> {
    // Each candidate, with the slots its function passes it on to.
    let mut keepers = HashMap::<Slot, Vec<Slot>>::new();
    for function in &module.functions {
        let mut names = Vec::new();
        if function.receiver == Some(MirReceiverKind::BorrowMut) {
            names.push("self");
        }
        names.extend(
            function
                .params
                .iter()
                .filter(|param| {
                    param.passing == MirReceiverKind::BorrowMut
                        && (program.inline_class(&param.ty).is_some() || is_list(&param.ty))
                })
                .map(|param| param.name.as_str()),
        );
        for name in names {
            let quoted = format!("{name:?}");
            let named = |node: &dyn std::fmt::Debug| format!("{node:?}").contains(&quoted);
            let mut passed_to = Vec::new();
            let keeps = function.blocks.iter().all(|block| {
                block
                    .instructions
                    .iter()
                    .filter(|instruction| {
                        !matches!(
                            instruction,
                            Instruction::SourceLocation { .. } | Instruction::SourceName { .. }
                        )
                    })
                    .all(|instruction| {
                        !named(instruction)
                            || keeps_list_box(instruction, name)
                            || passes_on(instruction, name, program, &mut passed_to)
                    })
                    && !named(&block.terminator)
            });
            if keeps {
                keepers.insert((function.name.clone(), name.to_string()), passed_to);
            }
        }
    }
    loop {
        let dropped = keepers
            .iter()
            .filter(|(_, passed_to)| passed_to.iter().any(|slot| !keepers.contains_key(slot)))
            .map(|(slot, _)| slot.clone())
            .collect::<Vec<_>>();
        if dropped.is_empty() {
            return keepers.into_keys().collect();
        }
        for slot in dropped {
            keepers.remove(&slot);
        }
    }
}

pub(super) fn is_list(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if name == "list" && args.len() == 1)
}

/// Whether `instruction`, which names the list `name`, works on the list in
/// its box: an operation on the list that hands out no reference to the
/// box, a fact about it, or a loan of one of its elements.
fn keeps_list_box(instruction: &Instruction, name: &str) -> bool {
    let away = |operand: &Operand| {
        !matches!(operand, Operand::Place(place) | Operand::MovePlace(place)
            if place.split(['.', '[']).next() == Some(name))
    };
    match instruction {
        Instruction::IndexInRange { list, index } => list == name && index != name,
        Instruction::BeginElementLoan {
            loan,
            source,
            selector,
            ..
        } => source == name && loan != name && away(selector),
        Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::List(op),
                            receiver: Some(Operand::Place(receiver)),
                            receiver_place,
                        },
                    args,
                    ..
                },
        } => {
            receiver == name
                && receiver_place.as_ref().is_none_or(|place| place == name)
                && target != name
                && args
                    .iter()
                    .all(|arg| away(&arg.value) && arg.writeback_place.is_none())
                && matches!(
                    op,
                    ListOp::Len
                        | ListOp::IsEmpty
                        | ListOp::Contains
                        | ListOp::Index
                        | ListOp::IndexUnchecked
                        | ListOp::IndexScalar(_)
                        | ListOp::IndexScalarUnchecked(_)
                        | ListOp::SetIndex
                        | ListOp::SetIndexScalar(_)
                        | ListOp::Swap
                        | ListOp::Push
                        | ListOp::PushScalar(_)
                )
        }
        _ => false,
    }
}

/// Whether `instruction`, which names the whole parameter `name`, is a call
/// that borrows it or takes it as `mut` and writes it back. The `mut` ones
/// go to `passed_to`. The retain before such a call is part of it.
fn passes_on(
    instruction: &Instruction,
    name: &str,
    program: &Program<'_>,
    passed_to: &mut Vec<Slot>,
) -> bool {
    let (target, value) = match instruction {
        Instruction::Retain { .. } => return true,
        Instruction::Assign { target, value } => (target, value),
        _ => return false,
    };
    let Some(call) = call_slots(value) else {
        return false;
    };
    let Some(callee) = program.functions.get(call.function) else {
        return false;
    };
    let borrowed = program.borrowing.get(call.function);
    let is_name = |operand: &Operand| matches!(operand, Operand::Place(place) | Operand::MovePlace(place) if place == name);
    if target == name || call.args.len() != callee.params.len() {
        return false;
    }
    let is_place = |place: Option<&String>| place.is_some_and(|place| place == name);
    if let Some((_, written)) = call
        .receiver
        .filter(|(object, written)| is_name(object) || is_place(*written))
    {
        match callee.receiver {
            Some(MirReceiverKind::Borrow)
                if borrowed
                    .is_some_and(|callee| callee.receiver == Some(MirReceiverKind::Borrow)) => {}
            Some(MirReceiverKind::BorrowMut) if is_place(written) => {
                passed_to.push((callee.name.clone(), "self".to_string()));
            }
            _ => return false,
        }
    }
    for (index, (arg, param)) in call.args.iter().zip(&callee.params).enumerate() {
        if !is_name(&arg.value) {
            if is_place(arg.writeback_place.as_ref()) {
                return false;
            }
            continue;
        }
        match param.passing {
            MirReceiverKind::Borrow
                if borrowed.is_some_and(|callee| {
                    callee.params.get(index) == Some(&MirReceiverKind::Borrow)
                }) && arg.writeback_place.is_none() => {}
            MirReceiverKind::BorrowMut
                if arg.writeback_place.as_deref() == Some(name)
                    && (program.inline_class(&param.ty).is_some() || is_list(&param.ty)) =>
            {
                passed_to.push((callee.name.clone(), param.name.clone()));
            }
            _ => return false,
        }
    }
    true
}

/// One object a call takes from a field: the receiver (`None`) or the
/// argument at an index.
struct PlannedLend {
    slot: Option<usize>,
    place: String,
    ty: Type,
    mutable: bool,
}

/// A call the lending pass put lends around, some of which become inline
/// lends (see [`Planner::lent_fields`]).
struct LentCall {
    call: Instruction,
    inline: Vec<PlannedLend>,
    /// The other lends, each with its end.
    kept: Vec<(Instruction, Instruction)>,
    /// How many instructions the call and its lends were.
    replaced: usize,
}

struct Planner<'p, 'm> {
    program: &'p Program<'m>,
    keepers: &'p HashSet<Slot>,
}

impl Planner<'_, '_> {
    /// The lends of the call `instruction` makes. `views` holds the names
    /// of the function's loans, and whether each selects an element. What any
    /// other loan names is not known here, so nothing is lent through it.
    fn plan(
        &self,
        function: &MirFunction,
        views: &HashMap<&str, bool>,
        instruction: &Instruction,
    ) -> Vec<PlannedLend> {
        let Instruction::Assign { target, value } = instruction else {
            return Vec::new();
        };
        let Some(call) = call_slots(value) else {
            return self
                .plan_held_receiver(function, views, target, value)
                .into_iter()
                .collect();
        };
        let mut lends = self.plan_inline(function, views, target, &call);
        if lends.is_empty() {
            lends = self.plan_payloads(function, views, target, &call);
        }
        if !lends.is_empty() {
            return lends;
        }
        self.plan_held_receiver(function, views, target, value)
            .into_iter()
            .collect()
    }

    /// The lend of an object no layout holds inline to a `mut` method, which
    /// is all the call names of the outer object.
    fn plan_held_receiver(
        &self,
        function: &MirFunction,
        views: &HashMap<&str, bool>,
        target: &str,
        value: &Rvalue,
    ) -> Option<PlannedLend> {
        let Rvalue::Call {
            callee:
                CallTarget::Member {
                    object: Operand::Place(place),
                    receiver_place: Some(written),
                    dispatch: Some(dispatch),
                    ..
                }
                | CallTarget::TraitMember {
                    object: Operand::Place(place),
                    receiver_place: Some(written),
                    dispatch: Some(dispatch),
                    ..
                },
            args,
            ..
        } = value
        else {
            return None;
        };
        let changes = |name: &String| {
            self.program
                .functions
                .get(name.as_str())
                .is_some_and(|callee| callee.receiver == Some(MirReceiverKind::BorrowMut))
        };
        let changed = match dispatch {
            MethodDispatch::Static { function } => changes(function),
            MethodDispatch::Candidates { candidates, .. } => {
                !candidates.is_empty() && candidates.iter().all(|one| changes(&one.function))
            }
            _ => false,
        };
        let root = place.split('.').next().unwrap_or(place);
        // Another field of the object that holds an optional one is a slot of
        // its own, and a call that takes it reaches no other.
        let payload = union_payload_place(place).map(|(union, _)| union);
        let away = |other: &str| {
            let named = other.split(['.', '[']).next().unwrap_or(other);
            match payload {
                Some(union) => names_apart(other, union, views),
                None => named != root && !views.contains_key(named),
            }
        };
        let args_stay_away = args.iter().all(|arg| {
            arg.writeback_place.as_deref().is_none_or(away)
                && match &arg.value {
                    Operand::Place(other) | Operand::MovePlace(other) => {
                        away(other)
                            && self
                                .program
                                .place_type(function, other)
                                .is_some_and(|ty| cannot_be_callable(&ty))
                    }
                    Operand::Function { .. } => false,
                    _ => true,
                }
        });
        if !changed
            || written != place
            || !lends_from(views, root, payload.is_some())
            || !away(target)
            || !args_stay_away
        {
            return None;
        }
        // An object kept as words is passed as those words and written back.
        let ty = self
            .program
            .held_object_type(function, place)
            .or_else(|| self.program.union_object_type(function, place))
            .filter(|ty| !self.program.is_words(ty))?;
        Some(PlannedLend {
            slot: None,
            place: place.clone(),
            ty,
            mutable: true,
        })
    }

    /// The lends of the payloads of unions that `call` takes as `mut`
    /// arguments, when it names nothing else of any of those unions.
    fn plan_payloads(
        &self,
        function: &MirFunction,
        views: &HashMap<&str, bool>,
        target: &str,
        call: &CallSlots<'_>,
    ) -> Vec<PlannedLend> {
        let Some(callee) = self.program.functions.get(call.function) else {
            return Vec::new();
        };
        if call.args.len() != callee.params.len()
            || !callee
                .params
                .iter()
                .all(|param| cannot_be_callable(&param.ty))
        {
            return Vec::new();
        }
        let named = |operand: &Operand| match operand {
            Operand::Place(place) | Operand::MovePlace(place) => Some(place.clone()),
            _ => None,
        };
        let receiver = call.receiver.map(|(object, written)| {
            let names = named(object).into_iter().chain(written.cloned());
            names.collect::<Vec<_>>()
        });
        let args = call.args.iter().map(|arg| {
            let names = named(&arg.value)
                .into_iter()
                .chain(arg.writeback_place.clone());
            names.collect::<Vec<_>>()
        });
        let args = args.collect::<Vec<_>>();
        let mut lends = Vec::new();
        for (index, (arg, param)) in call.args.iter().zip(&callee.params).enumerate() {
            let (Operand::Place(place), Some(written), MirReceiverKind::BorrowMut) =
                (&arg.value, &arg.writeback_place, param.passing)
            else {
                continue;
            };
            let Some((union, _)) = union_payload_place(place) else {
                continue;
            };
            let root = place.split('.').next().unwrap_or(place);
            let others = args
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .flat_map(|(_, names)| names)
                .chain(receiver.iter().flatten());
            let apart = |other: &str| names_apart(other, union, views);
            let Some(ty) = self
                .program
                .union_object_type(function, place)
                .filter(|ty| !self.program.is_words(ty) && *ty == param.ty)
            else {
                continue;
            };
            if written == place
                && lends_from(views, root, true)
                && apart(target)
                && others.map(String::as_str).all(apart)
            {
                lends.push(PlannedLend {
                    slot: Some(index),
                    place: place.clone(),
                    ty,
                    mutable: true,
                });
            }
        }
        lends
    }

    /// The runtime operation `instruction` when it changes a collection in
    /// the payload of a union, `self.graph.layers.append(x)` for an optional
    /// `graph`, with the lend of the payload and the collection's type.
    fn plan_payload_collection(
        &self,
        function: &MirFunction,
        views: &HashMap<&str, bool>,
        instruction: &Instruction,
    ) -> Option<(PlannedLend, String, Type)> {
        let changed = super::nested_reads::operation(instruction)?;
        if super::nested_reads::only_reads(changed.op) {
            return None;
        }
        let place = changed.receiver;
        let segments = place.split('.').collect::<Vec<_>>();
        let at = segments
            .iter()
            .rposition(|segment| crate::mir::union_payload_projection_index(segment).is_some())?;
        if at + 1 == segments.len() || place.contains('[') {
            return None;
        }
        let payload = segments[..=at].join(".");
        let path = segments[at + 1..].join(".");
        let (union, _) = union_payload_place(&payload)?;
        let object = self.program.union_object_type(function, &payload)?;
        let ty = self.program.field_type(&object, &path)?;
        let mut names = Vec::new();
        crate::mir::instruction_place_mentions(instruction, &mut names);
        if let Instruction::Assign { target, .. } = instruction {
            names.push(target);
        }
        let lends = !self.program.is_words(&object)
            && lends_from(views, segments[0], true)
            && super::nested_reads::is_collection(&ty)
            && names
                .into_iter()
                .all(|name| name == place || names_apart(name, union, views));
        lends.then_some((
            PlannedLend {
                slot: None,
                place: payload,
                ty: object,
                mutable: true,
            },
            path,
            ty,
        ))
    }

    /// The lends of objects held inline that `call` takes.
    fn plan_inline(
        &self,
        function: &MirFunction,
        views: &HashMap<&str, bool>,
        target: &str,
        call: &CallSlots<'_>,
    ) -> Vec<PlannedLend> {
        let Some(callee) = self.program.functions.get(call.function) else {
            return Vec::new();
        };
        // Only a function that takes a shared argument is listed there.
        let borrowed = self.program.borrowing.get(call.function);
        // What a callable captured could change the object while the call
        // only reads it.
        if call.args.len() != callee.params.len()
            || !callee
                .params
                .iter()
                .all(|param| cannot_be_callable(&param.ty))
        {
            return Vec::new();
        }
        let object = |operand: &Operand| {
            let Operand::Place(place) = operand else {
                return None;
            };
            if matches!(
                views.get(place.split('.').next().unwrap_or(place)),
                Some(false)
            ) {
                return None;
            }
            let ty = self.program.inline_object_type(function, place)?;
            Some((place.clone(), ty))
        };
        let mut lends = Vec::new();
        if let Some((operand, written)) = call.receiver {
            let mutable = match callee.receiver {
                Some(MirReceiverKind::Borrow)
                    if borrowed
                        .is_some_and(|callee| callee.receiver == Some(MirReceiverKind::Borrow)) =>
                {
                    Some(false)
                }
                Some(MirReceiverKind::BorrowMut) if self.keeps(callee, "self") => Some(true),
                _ => None,
            };
            if let (Some(mutable), Some((place, ty))) = (mutable, object(operand)) {
                if written.is_none_or(|written| *written == place)
                    && (!mutable || written.is_some())
                {
                    lends.push(PlannedLend {
                        slot: None,
                        place,
                        ty,
                        mutable,
                    });
                }
            }
        }
        for (index, (arg, param)) in call.args.iter().zip(&callee.params).enumerate() {
            let mutable = match (&arg.writeback_place, param.passing) {
                (None, MirReceiverKind::Borrow)
                    if borrowed.is_some_and(|callee| {
                        callee.params.get(index) == Some(&MirReceiverKind::Borrow)
                    }) =>
                {
                    false
                }
                (Some(_), MirReceiverKind::BorrowMut) if self.keeps(callee, &param.name) => true,
                _ => continue,
            };
            let Some((place, ty)) = object(&arg.value) else {
                continue;
            };
            if ty == param.ty
                && arg
                    .writeback_place
                    .as_ref()
                    .is_none_or(|written| *written == place)
            {
                lends.push(PlannedLend {
                    slot: Some(index),
                    place,
                    ty,
                    mutable,
                });
            }
        }
        // What the call replaces, or moves out, must not hold the object.
        let replaced = std::iter::once((target, None::<Option<usize>>))
            .chain(
                call.receiver
                    .and_then(|(_, written)| written)
                    .filter(|_| callee.receiver == Some(MirReceiverKind::BorrowMut))
                    .map(|place| (place.as_str(), Some(None))),
            )
            .chain(call.args.iter().enumerate().filter_map(|(index, arg)| {
                Some((arg.writeback_place.as_deref()?, Some(Some(index))))
            }))
            .chain(call.args.iter().filter_map(|arg| match &arg.value {
                Operand::MovePlace(place) => Some((place.as_str(), None)),
                _ => None,
            }))
            .collect::<Vec<_>>();
        // Two places a call changes are apart: the checker saw to that. A
        // target it assigns through a loan may still hold the object.
        lends.retain(|lend| {
            replaced.iter().all(|(place, slot)| {
                let view = views.get(place.split(['.', '[']).next().unwrap_or(place));
                *slot == Some(lend.slot)
                    || (!crate::mir::mir_place_paths_overlap(place, &lend.place)
                        && (view.is_none() || (slot.is_some() && view == Some(&true))))
            })
        });
        lends
    }

    /// The type of the elements of the list `source` names.
    fn element_type(&self, function: &MirFunction, source: &str) -> Option<Type> {
        let (root, path) = source.split_once('.').unwrap_or((source, ""));
        let mut ty = self.program.root_type(function, root)?;
        for field in path.split('.').filter(|field| !field.is_empty()) {
            ty = self.program.inline_class_field(&ty, field)?;
        }
        match ty {
            Type::Named(name, mut args) if name == "list" => args.pop(),
            _ => None,
        }
    }

    /// The call at the start of `instructions` with the lends the lending
    /// pass put around it, `write(self.env, self.store, i)` or
    /// `body.pos.add(v)` for `body in mut bodies`, when it lends objects
    /// their holders keep inline: the call on those places, with the inline
    /// lends for them, and the lends of other values as they are. The count
    /// is that of the instructions these replace.
    fn lent_fields(
        &self,
        function: &MirFunction,
        views: &HashMap<&str, bool>,
        instructions: &[Instruction],
    ) -> Option<LentCall> {
        let count = instructions
            .iter()
            .take_while(|instruction| matches!(instruction, Instruction::Lend { .. }))
            .count();
        let (lends, rest) = instructions.split_at(count);
        let (call, rest) = rest.split_first()?;
        let ends = rest.get(..count).filter(|_| count > 0)?;
        let mut direct = call.clone();
        let mut inline = Vec::new();
        let mut kept = Vec::new();
        for (lend, end) in lends.iter().zip(ends.iter().rev()) {
            let (
                Instruction::Lend {
                    place,
                    temp,
                    mutable,
                },
                Instruction::EndLend { temp: ended, .. },
            ) = (lend, end)
            else {
                return None;
            };
            if ended != temp {
                return None;
            }
            let Instruction::Assign { value, .. } = &mut direct else {
                return None;
            };
            if self.program.inline_object_type(function, place).is_some()
                && replace_call_place(value, temp, place)
            {
                inline.push((place, temp, *mutable));
            } else {
                kept.push((lend.clone(), end.clone()));
            }
        }
        // A place no inline lend can be made for keeps the lend it has.
        loop {
            let planned = self.plan(function, views, &direct);
            let refused = inline.iter().position(|(place, _, mutable)| {
                !planned
                    .iter()
                    .any(|lend| lend.place == **place && lend.mutable == *mutable)
            });
            let Some(refused) = refused else {
                let lends = planned
                    .into_iter()
                    .filter(|lend| inline.iter().any(|(place, ..)| lend.place == **place))
                    .collect::<Vec<_>>();
                return (!lends.is_empty() && lends.len() == inline.len()).then_some(LentCall {
                    call: direct,
                    inline: lends,
                    kept,
                    replaced: 2 * count + 1,
                });
            };
            let (place, temp, _) = inline.remove(refused);
            let Instruction::Assign { value, .. } = &mut direct else {
                return None;
            };
            replace_call_place(value, place, temp);
            let index = lends.iter().position(
                |lend| matches!(lend, Instruction::Lend { temp: lent, .. } if lent == temp),
            )?;
            kept.push((lends[index].clone(), ends[count - 1 - index].clone()));
        }
    }

    fn keeps(&self, callee: &MirFunction, parameter: &str) -> bool {
        self.keepers
            .contains(&(callee.name.clone(), parameter.to_string()))
    }
}

/// Lends the objects the calls of `module` take from the fields that hold
/// them inline (see the module documentation). It runs on validated MIR:
/// the emitter alone reads these lends.
pub(super) fn lend_inline_objects(module: &mut MirModule) {
    if module.ownership != crate::mir::MirOwnership::Explicit {
        return;
    }
    let rewrites = {
        let program = Program::of(module);
        let keepers = box_keepers(module, &program);
        let planner = Planner {
            program: &program,
            keepers: &keepers,
        };
        module
            .functions
            .iter()
            .chain(module.top_level.iter())
            .map(|function| lend_function(function, &planner))
            .collect::<Vec<_>>()
    };
    for (function, rewrite) in module
        .functions
        .iter_mut()
        .chain(module.top_level.as_mut())
        .zip(rewrites)
    {
        if let Some((blocks, locals)) = rewrite {
            function.blocks = blocks;
            function.local_types.extend(locals);
            function
                .local_types
                .sort_by(|left, right| left.name.cmp(&right.name));
        }
    }
}

fn lend_function(
    function: &MirFunction,
    planner: &Planner<'_, '_>,
) -> Option<(Vec<BasicBlock>, Vec<crate::mir::MirLocalType>)> {
    let selected = select_whole_elements(function, planner);
    let function = selected.as_ref().unwrap_or(function);
    let views = loans(function);
    let mut locals = Vec::new();
    let mut blocks = Vec::with_capacity(function.blocks.len());
    let viewed = viewed_objects(function, &views);
    for block in &function.blocks {
        let mut instructions = Vec::<Instruction>::with_capacity(block.instructions.len());
        let mut skipped = 0;
        for (position, instruction) in block.instructions.iter().enumerate() {
            if position < skipped {
                continue;
            }
            let on_viewed = call_on_viewed(instruction, &viewed);
            let instruction = on_viewed.as_ref().map_or(instruction, |(call, _)| call);
            if let Some(lent) =
                planner.lent_fields(function, &views, &block.instructions[position..])
            {
                skipped = position + lent.replaced;
                instructions.extend(lent.kept.iter().map(|(lend, _)| lend.clone()));
                push_lent_call(&mut instructions, &mut locals, lent.call, lent.inline);
                instructions.extend(lent.kept.into_iter().rev().map(|(_, end)| end));
                continue;
            }
            if let Some((lend, path, ty)) =
                planner.plan_payload_collection(function, &views, instruction)
            {
                push_lent_operation(&mut instructions, &mut locals, instruction, lend, &path, ty);
                continue;
            }
            // A view the call returns may look into the object, past the
            // lend's end.
            let returns_view = matches!(
                block.instructions.get(position + 1),
                Some(Instruction::BeginReturnedLoan { .. })
            );
            let mut lends = match returns_view {
                true => Vec::new(),
                false => planner.plan(function, &views, instruction),
            };
            // A `mut` call consumes a reference, which a retain before it
            // makes. The lend hands the callee its own. A call that picks its
            // implementation at run time makes the reference itself, unless
            // it is given one.
            lends.retain(|lend| {
                if !lend.mutable {
                    return true;
                }
                let retains = instructions
                    .iter()
                    .rev()
                    .take_while(|earlier| matches!(earlier, Instruction::Retain { .. }))
                    .count();
                let first = instructions.len() - retains;
                let retained = instructions[first..].iter().position(|earlier| {
                    matches!(earlier, Instruction::Retain { place }
                        if *place == lend.place
                            || on_viewed.as_ref().is_some_and(|(_, view)| place == view))
                });
                if let Some(index) = retained {
                    instructions.remove(first + index);
                }
                retained.is_some() || picks_implementation(instruction)
            });
            if lends.is_empty() {
                instructions.push(block.instructions[position].clone());
                continue;
            }
            push_lent_call(&mut instructions, &mut locals, instruction.clone(), lends);
        }
        blocks.push(BasicBlock {
            label: block.label.clone(),
            instructions,
            terminator: block.terminator.clone(),
        });
    }
    if let Some(selected) = &selected {
        // The loans of whole elements have names of their own.
        locals.extend(
            selected
                .local_types
                .iter()
                .filter(|local| local.name.starts_with(ELEMENT_PREFIX))
                .cloned(),
        );
    }
    (!locals.is_empty()).then_some((blocks, locals))
}

/// Whether `instruction` calls a method of a trait that the object's class
/// picks at run time.
fn picks_implementation(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Assign {
            value: Rvalue::Call {
                callee: CallTarget::TraitMember {
                    dispatch: Some(MethodDispatch::Candidates { .. }),
                    ..
                },
                ..
            },
            ..
        }
    )
}

/// Whether an object can be lent from a place that starts at `root`: a local,
/// or for the payload of a union (`payload`) an element a loan selects.
fn lends_from(views: &HashMap<&str, bool>, root: &str, payload: bool) -> bool {
    match views.get(root) {
        None => true,
        Some(selects) => payload && *selects,
    }
}

/// Whether `other` names a place no part of the union at `union` lies in,
/// and no loan of an unknown place.
fn names_apart(other: &str, union: &str, views: &HashMap<&str, bool>) -> bool {
    let named = other.split(['.', '[']).next().unwrap_or(other);
    let root = union.split('.').next().unwrap_or(union);
    !other.contains('[')
        && !crate::mir::mir_place_paths_overlap(other, union)
        && (named == root || !views.contains_key(named))
}

fn root_of_view(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap_or(place)
}

/// The union at the start of `place`, and the member whose payload `place`
/// names.
fn union_payload_place(place: &str) -> Option<(&str, usize)> {
    let (union, payload) = place.rsplit_once('.')?;
    Some((union, crate::mir::union_payload_projection_index(payload)?))
}

/// The payload each loan of `function` that may change it borrows, as the
/// one `match mut self.graph: case Graph as graph:` begins does. While such
/// a loan lives, it is the only way to the payload.
fn viewed_objects<'f>(
    function: &'f MirFunction,
    views: &HashMap<&str, bool>,
) -> HashMap<&'f str, &'f str> {
    let mut viewed = HashMap::new();
    let mut again = HashSet::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let (loan, source) = match instruction {
            Instruction::BeginLoan {
                loan,
                source,
                mutable: true,
            } => (loan, source.as_str()),
            Instruction::BeginLoan { loan, .. }
            | Instruction::BeginElementLoan { loan, .. }
            | Instruction::BeginReturnedLoan { loan, .. }
            | Instruction::Reborrow { loan, .. }
            | Instruction::ReborrowElement { loan, .. } => (loan, ""),
            _ => continue,
        };
        if viewed.insert(loan.as_str(), source).is_some() {
            again.insert(loan.as_str());
        }
    }
    viewed.retain(|loan, source| {
        !again.contains(loan)
            && union_payload_place(source).is_some()
            && !views.contains_key(source.split('.').next().unwrap_or(source))
    });
    viewed
}

/// The call `instruction` makes on a payload one of `viewed` borrows, as a
/// call on the payload's place, and the loan.
fn call_on_viewed(
    instruction: &Instruction,
    viewed: &HashMap<&str, &str>,
) -> Option<(Instruction, String)> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: Operand::Place(object),
                        ..
                    },
                ..
            },
        ..
    } = instruction
    else {
        return None;
    };
    let source = viewed.get(object.as_str())?;
    let view = object.clone();
    let mut call = instruction.clone();
    let Instruction::Assign { value, .. } = &mut call else {
        return None;
    };
    replace_call_place(value, &view, source);
    Some((call, view))
}

/// The loans of `function`, and whether each selects an element or a place
/// in one.
fn loans(function: &MirFunction) -> HashMap<&str, bool> {
    let mut loans = HashMap::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        match instruction {
            Instruction::BeginLoan { loan, .. }
            | Instruction::BeginReturnedLoan { loan, .. }
            | Instruction::Reborrow { loan, .. } => {
                loans.insert(loan.as_str(), false);
            }
            Instruction::BeginElementLoan { loan, .. }
            | Instruction::ReborrowElement { loan, .. } => {
                loans.insert(loan.as_str(), true);
            }
            _ => {}
        }
    }
    loans
}

/// A loan of a place inside an element, `push(bodies[i].pos)`, that begins
/// and ends in one block.
struct FieldLoan<'f> {
    block: usize,
    begin: usize,
    end: usize,
    loan: &'f str,
    source: &'f str,
    projection: &'f str,
    /// The name of the loan of the whole element.
    whole: String,
}

fn field_loans(function: &MirFunction) -> Vec<FieldLoan<'_>> {
    let mut found = Vec::new();
    for (block, body) in function.blocks.iter().enumerate() {
        for (begin, instruction) in body.instructions.iter().enumerate() {
            let Instruction::BeginElementLoan {
                loan,
                source,
                projection,
                ..
            } = instruction
            else {
                continue;
            };
            if projection.is_empty() || source.contains('[') {
                continue;
            }
            let end = body.instructions[begin..].iter().position(
                |instruction| matches!(instruction, Instruction::EndLoan { loan: ended } if ended == loan),
            );
            if let Some(length) = end {
                found.push(FieldLoan {
                    block,
                    begin,
                    end: begin + length,
                    loan,
                    source,
                    projection,
                    whole: format!("{ELEMENT_PREFIX}{block}_{begin}"),
                });
            }
        }
    }
    found
}

/// How often `instructions` name each root.
fn root_mentions<'i>(
    instructions: impl IntoIterator<Item = &'i Instruction>,
) -> HashMap<&'i str, usize> {
    let mut names = Vec::new();
    for instruction in instructions {
        crate::mir::instruction_place_mentions(instruction, &mut names);
        if let Instruction::Assign { target, .. } = instruction {
            names.push(target);
        }
    }
    let mut mentions = HashMap::new();
    for name in names {
        let root = name.split(['.', '[']).next().unwrap_or(name);
        *mentions.entry(root).or_insert(0) += 1;
    }
    mentions
}

/// `function` with each loan of an object that an element holds inline, as
/// `push(bodies[i].pos)` makes one, begun on the element instead, when every
/// use of the loan is a call that can take the object on an inline lend.
/// The element lies in a box, which generated code follows.
fn select_whole_elements(function: &MirFunction, planner: &Planner<'_, '_>) -> Option<MirFunction> {
    let mut candidates = field_loans(function);
    candidates.retain(|candidate| {
        planner
            .element_type(function, candidate.source)
            .is_some_and(|element| {
                planner
                    .program
                    .inline_field_type(&element, candidate.projection)
                    .is_some()
            })
    });
    if candidates.is_empty() {
        return None;
    }
    let mut mentions = root_mentions(function.blocks.iter().flat_map(|block| &block.instructions));
    for block in &function.blocks {
        for name in crate::mir::terminator_place_mentions(&block.terminator) {
            let root = name.split(['.', '[']).next().unwrap_or(name);
            *mentions.entry(root).or_insert(0) += 1;
        }
    }
    let mut views = loans(function);
    for candidate in &candidates {
        views.insert(&candidate.whole, true);
    }
    let mut selected = function.clone();
    let mut changed = false;
    for candidate in &candidates {
        let FieldLoan {
            block,
            begin,
            end,
            loan,
            ..
        } = *candidate;
        let mut body = selected.blocks[block].instructions[begin..=end].to_vec();
        if root_mentions(&body).get(loan) != mentions.get(loan) {
            continue;
        }
        let Some(ty) = planner.element_type(function, candidate.source) else {
            continue;
        };
        selected.local_types.push(crate::mir::MirLocalType {
            name: candidate.whole.clone(),
            ty,
        });
        let place = format!("{}.{}", candidate.whole, candidate.projection);
        let calls = select_whole_element(&mut body, candidate, &place);
        let every_use_lends = !root_mentions(&body).contains_key(loan)
            && body
                .iter()
                .enumerate()
                .all(|(at, instruction)| match instruction {
                    Instruction::Lend { place: held, .. } if *held == place => {
                        let outer = body[..at]
                            .iter()
                            .rev()
                            .take_while(|outer| matches!(outer, Instruction::Lend { .. }))
                            .count();
                        planner
                            .lent_fields(&selected, &views, &body[at - outer..])
                            .is_some_and(|lent| lent.inline.iter().any(|lend| lend.place == place))
                    }
                    instruction if calls.contains(&at) => planner
                        .plan(&selected, &views, instruction)
                        .iter()
                        .any(|lend| lend.place == place),
                    _ => true,
                });
        if every_use_lends {
            selected.blocks[block]
                .instructions
                .splice(begin..=end, body);
            changed = true;
        } else {
            selected.local_types.pop();
        }
    }
    changed.then_some(selected)
}

/// Restates the uses of `candidate` in `body` as uses of `place`, which its
/// loan of the whole element reaches. Returns the calls that name it.
fn select_whole_element(
    body: &mut [Instruction],
    candidate: &FieldLoan<'_>,
    place: &str,
) -> Vec<usize> {
    let mut calls = Vec::new();
    for (at, instruction) in body.iter_mut().enumerate() {
        match instruction {
            Instruction::BeginElementLoan {
                loan, projection, ..
            } if loan == candidate.loan => {
                loan.clone_from(&candidate.whole);
                projection.clear();
            }
            Instruction::EndLoan { loan } if loan == candidate.loan => {
                loan.clone_from(&candidate.whole);
            }
            Instruction::Retain { place: held }
            | Instruction::Lend { place: held, .. }
            | Instruction::EndLend { place: held, .. }
                if held == candidate.loan =>
            {
                *held = place.to_string();
            }
            Instruction::Assign { value, .. } => {
                calls.extend(replace_call_place(value, candidate.loan, place).then_some(at));
            }
            _ => {}
        }
    }
    calls
}

/// Replaces `from`, as a value a call takes or a place it writes back, by
/// `to`. Returns whether the call named it.
pub(super) fn replace_call_place(value: &mut Rvalue, from: &str, to: &str) -> bool {
    let Rvalue::Call { callee, args, .. } = value else {
        return false;
    };
    let mut replaced = false;
    let mut replace = |place: &mut String| {
        if place == from {
            *place = to.to_string();
            replaced = true;
        }
    };
    if let CallTarget::Member {
        object,
        receiver_place,
        ..
    }
    | CallTarget::TraitMember {
        object,
        receiver_place,
        ..
    } = callee
    {
        if let Operand::Place(place) = object {
            replace(place);
        }
        if let Some(place) = receiver_place {
            replace(place);
        }
    }
    for arg in args {
        if let Operand::Place(place) = &mut arg.value {
            replace(place);
        }
        if let Some(place) = &mut arg.writeback_place {
            replace(place);
        }
    }
    replaced
}

/// Puts `call` between the lends of what it takes and their ends.
fn push_lent_call(
    instructions: &mut Vec<Instruction>,
    locals: &mut Vec<crate::mir::MirLocalType>,
    mut call: Instruction,
    lends: Vec<PlannedLend>,
) {
    let mut ends = Vec::with_capacity(lends.len());
    for lend in lends {
        let temp = format!("{TEMPORARY_PREFIX}{}", locals.len());
        locals.push(crate::mir::MirLocalType {
            name: temp.clone(),
            ty: lend.ty.clone(),
        });
        pass_temporary(&mut call, &lend, &temp);
        instructions.push(Instruction::Lend {
            place: lend.place.clone(),
            temp: temp.clone(),
            mutable: lend.mutable,
        });
        ends.push(Instruction::EndLend {
            place: lend.place,
            temp,
            mutable: lend.mutable,
        });
    }
    instructions.push(call);
    instructions.extend(ends.into_iter().rev());
}

/// Puts `operation`, which changes the collection at `path` in the object
/// `lend` lends, between the lends of the object and of the collection in it.
fn push_lent_operation(
    instructions: &mut Vec<Instruction>,
    locals: &mut Vec<crate::mir::MirLocalType>,
    operation: &Instruction,
    lend: PlannedLend,
    path: &str,
    ty: Type,
) {
    let object = format!("{TEMPORARY_PREFIX}{}", locals.len());
    let collection = format!("{COLLECTION_PREFIX}{}", locals.len());
    for (name, ty) in [(&object, lend.ty), (&collection, ty)] {
        locals.push(crate::mir::MirLocalType {
            name: name.clone(),
            ty,
        });
    }
    let mut operation = operation.clone();
    if let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        receiver,
                        receiver_place,
                        ..
                    },
                ..
            },
        ..
    } = &mut operation
    {
        *receiver = Some(Operand::Place(collection.clone()));
        *receiver_place = Some(collection.clone());
    }
    let lends = [
        (lend.place, object.clone()),
        (format!("{object}.{path}"), collection),
    ];
    instructions.extend(lends.iter().map(|(place, temp)| Instruction::Lend {
        place: place.clone(),
        temp: temp.clone(),
        mutable: true,
    }));
    instructions.push(operation);
    instructions.extend(
        lends
            .into_iter()
            .rev()
            .map(|(place, temp)| Instruction::EndLend {
                place,
                temp,
                mutable: true,
            }),
    );
}

/// Makes `call` take the temporary `temp` where it took `lend`'s place.
fn pass_temporary(call: &mut Instruction, lend: &PlannedLend, temp: &str) {
    let Instruction::Assign {
        value: Rvalue::Call { callee, args, .. },
        ..
    } = call
    else {
        unreachable!("a planned lend has a call")
    };
    let (operand, written) = match (lend.slot, callee) {
        (
            None,
            CallTarget::Member {
                object,
                receiver_place,
                ..
            }
            | CallTarget::TraitMember {
                object,
                receiver_place,
                ..
            },
        ) => (object, receiver_place),
        (Some(index), _) => {
            let arg = &mut args[index];
            (&mut arg.value, &mut arg.writeback_place)
        }
        _ => unreachable!("a lent receiver has a member call"),
    };
    *operand = Operand::Place(temp.to_string());
    if let Some(written) = written {
        *written = temp.to_string();
    }
}

/// The state of one inline lend while its call is compiled.
#[derive(Clone, Debug)]
pub(super) struct InlineLend {
    /// The place the object lies in.
    pub(super) place: String,
    /// What the end of a lend of an object in its holder's layout needs, or
    /// `None` when the holder keeps the object another way, so the lend
    /// always copies.
    laid_out: Option<LaidOutLend>,
}

#[derive(Clone, Debug)]
struct LaidOutLend {
    /// The local instance that holds the object, or `None` for an element a
    /// loan selects.
    root: Option<String>,
    /// 1 while the temporary holds the lent box.
    lent: Var,
    /// The address of the inner object's bytes.
    block: Var,
    /// The access code of the inner object's class.
    access: i64,
    cell: DataHandle,
}

impl FunctionCompiler<'_> {
    /// Where the object at field path `place` lies in the block of the
    /// instance that holds it: the holder's local, the layouts of the
    /// holder and of the object, and the offset. `None` when the object has
    /// a box of its own, or its bytes there differ from those in a box.
    fn inline_object(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(String, ClassRecord, ClassRecord, i64)>, String> {
        let Some((root, path)) = place.split_once('.') else {
            return Ok(None);
        };
        // An element a loan selects lies in a box only when generated code
        // follows the loan to its slot.
        if self.view_places.contains_key(root) && !self.follows_box_slot(root) {
            return Ok(None);
        }
        let is_class =
            |ty: &Type| matches!(ty, Type::Named(name, _) if self.classes.contains_key(name));
        let Some(DirectType::Opaque(outer)) = self.variable_types.get(root).cloned() else {
            return Ok(None);
        };
        let Ok(DirectType::Opaque(inner)) = self.type_of_place(place) else {
            return Ok(None);
        };
        if !is_class(&outer) || !is_class(&inner) {
            return Ok(None);
        }
        let module = self.builder.module();
        let Some(outer) = self.plain_records.class_record(&outer, module)? else {
            return Ok(None);
        };
        let module = self.builder.module();
        let Some(inner) = self.plain_records.class_record(&inner, module)? else {
            return Ok(None);
        };
        let segments = path.split('.').collect::<Vec<_>>();
        Ok(outer
            .inline_object_offset(&segments, &inner)
            .map(|offset| (root.to_string(), outer, inner, offset)))
    }

    /// Lowers MIR `Lend` of an object held inline (see the module
    /// documentation). Returns false when the lend is not one of these.
    pub(super) fn lend_inline_object(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<bool, String> {
        let Some(kept) = self.inline_lend_boxes.get(temp).copied() else {
            return Ok(false);
        };
        let Some((root, outer, inner, offset)) = self.inline_object(place)? else {
            self.lent_temps.insert(temp.to_string(), mutable);
            self.lend_object_aside(place, temp, mutable)?;
            self.inline_lends.insert(
                temp.to_string(),
                InlineLend {
                    place: place.to_string(),
                    laid_out: None,
                },
            );
            return Ok(true);
        };
        self.lent_temps.insert(temp.to_string(), mutable);
        let lent = self.declare_word_var();
        let block_var = self.declare_word_var();
        let temp_var = self.local_vars(temp)?[0];
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let reuse_block = self.builder.create_block();
        let make_block = self.builder.create_block();
        let lent_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(lent_block, types::I64);
        let selected = self.view_places.contains_key(&root);
        let object = if selected {
            self.native_loan_element(place, slow_block)?
        } else {
            self.load_root(&root)?.values[0]
        };
        self.skip_class_check = self.confined_instances.contains(&root);
        self.class_check_snapshot = self.instance_snapshot(&root);
        self.emit_class_check(object, outer.access(), slow_block, fast_block);
        self.skip_class_check = false;

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let block = self.class_block(object);
        let block = self.builder.iadd_imm(block, offset);
        let held = self.builder.use_var(kept);
        self.builder.set_cold_block(make_block);
        self.builder.brif(held, reuse_block, &[], make_block, &[]);

        self.builder.switch_to_block(reuse_block);
        self.builder.seal_block(reuse_block);
        // The box keeps its block's address in two places: the one its
        // length word names, for the runtime, and its list view.
        let own_word = self.builder.load(
            types::I64,
            MemFlags::trusted_in(AliasClass::BoxLen),
            held,
            layout.len_offset,
        );
        self.builder.store(MemFlags::trusted(), block, own_word, 0);
        self.builder.store(
            MemFlags::trusted_in(AliasClass::BoxElements),
            block,
            held,
            layout.elements_offset,
        );
        self.builder.jump(lent_block, &[held]);

        self.builder.switch_to_block(make_block);
        self.builder.seal_block(make_block);
        let cell = self.builder.import_data(inner.cell());
        let cell = self.builder.symbol_value(types::I64, cell);
        let made = self
            .builder
            .call(self.runtime[RuntimeFn::InstanceLendInline], &[cell, block]);
        self.builder.def_var(kept, made.results[0]);
        self.builder.jump(lent_block, &[made.results[0]]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        let boxed = self.builder.block_params(lent_block)[0];
        self.builder.def_var(temp_var, boxed);
        let one = self.builder.iconst(types::I64, 1);
        self.builder.def_var(lent, one);
        self.builder.def_var(block_var, block);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.lend_object_aside(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(lent, zero);
        self.builder.def_var(block_var, zero);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.inline_lends.insert(
            temp.to_string(),
            InlineLend {
                place: place.to_string(),
                laid_out: Some(LaidOutLend {
                    root: (!selected).then_some(root),
                    lent,
                    block: block_var,
                    access: inner.access(),
                    cell: inner.cell(),
                }),
            },
        );
        Ok(true)
    }

    /// Lowers MIR `EndLend` of a lend [`Self::lend_inline_object`] lowered.
    pub(super) fn end_inline_object_lend(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<bool, String> {
        let Some(lend) = self.inline_lends.remove(temp) else {
            return Ok(false);
        };
        let Some(lend) = lend.laid_out else {
            self.end_object_copy(place, temp, mutable)?;
            return Ok(true);
        };
        let kept = self.inline_lend_boxes[temp];
        let temp_var = self.local_vars(temp)?[0];
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let ownership = ownership_layout();
        let lent_block = self.builder.create_block();
        let changed_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let ended_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.set_cold_block(slow_block);
        self.builder.set_cold_block(changed_block);
        let lent = self.builder.use_var(lend.lent);
        self.builder.brif(lent, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        let boxed = self.builder.use_var(temp_var);
        let held = self.builder.use_var(kept);
        let block = self.builder.use_var(lend.block);
        let same = self.builder.icmp(IntCC::Equal, boxed, held);
        let count = self
            .builder
            .uload32(MemFlags::trusted(), boxed, ownership.ref_count_offset);
        let alone = self.builder.icmp_imm(IntCC::Equal, count, 1);
        let access = self.emit_list_access(boxed, &layout);
        let laid_out = self.builder.icmp_imm(IntCC::Equal, access, lend.access);
        let shown = self.class_block(boxed);
        let in_place = self.builder.icmp(IntCC::Equal, shown, block);
        let unchanged = self.builder.band(same, alone);
        let unchanged = self.builder.band(unchanged, laid_out);
        let unchanged = self.builder.band(unchanged, in_place);
        // The box stays with the variable that keeps it.
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(temp_var, zero);
        self.builder
            .brif(unchanged, ended_block, &[], changed_block, &[]);

        self.builder.switch_to_block(changed_block);
        self.builder.seal_block(changed_block);
        let cell = self.builder.import_data(lend.cell);
        let cell = self.builder.symbol_value(types::I64, cell);
        self.builder.call(
            self.runtime[RuntimeFn::InstanceEndInline],
            &[cell, block, boxed],
        );
        self.builder.def_var(kept, zero);
        self.builder.jump(ended_block, &[]);

        self.builder.switch_to_block(ended_block);
        self.builder.seal_block(ended_block);
        // A cleanup that reads the holder sees the change, as it does when
        // the holder's field is stored.
        if let Some(root) = lend.root.filter(|_| mutable) {
            self.publish_mutable_root_write_through(&root)?;
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.end_object_copy(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// Lends an object its holder does not keep inline: takes it out of its
    /// place for a call that may change it, when the empty place is seen
    /// nowhere, and lends a copy otherwise.
    fn lend_object_aside(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<(), String> {
        // An element's payload is in the list the element's loan starts at.
        let place_root = place.split('.').next().unwrap_or(place);
        let root = match self.view_places.get(place_root) {
            None => place_root.to_string(),
            Some(view) => match view.alternatives.as_slice() {
                [one] if union_payload_place(place).is_some() => {
                    root_of_view(&one.place).to_string()
                }
                _ => return self.lend_object_copy(place, temp),
            },
        };
        let root = root.as_str();
        if !mutable
            || self.view_places.contains_key(root)
            || !self.may_empty_place(place_root, root)
        {
            return self.lend_object_copy(place, temp);
        }
        let Some(index) = self.mutable_param_indices.get(root).copied() else {
            return self.take_object_into(place, temp);
        };
        // The caller hands a sink over when a cleanup reads the object.
        let watched = self.current_mutable_sink(index);
        let copy_block = self.builder.create_block();
        let take_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.set_cold_block(copy_block);
        self.builder.brif(watched, copy_block, &[], take_block, &[]);
        let caller_owned = self.layout_scratch.clone();
        for (block, takes) in [(copy_block, false), (take_block, true)] {
            self.builder.switch_to_block(block);
            self.builder.seal_block(block);
            if takes {
                self.take_object_into(place, temp)?;
            } else {
                self.lend_object_copy(place, temp)?;
            }
            self.release_temporary_owned_since(&caller_owned);
            self.layout_scratch = caller_owned.clone();
            self.builder.jump(join_block, &[]);
        }
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(())
    }

    /// Moves the object at `place` out into `temp`. The payload of a union
    /// goes with the union, which its end makes again.
    fn take_object_into(&mut self, place: &str, temp: &str) -> std::result::Result<(), String> {
        let Some((held, member)) = union_payload_place(place) else {
            return self.take_lent_place_into(place, temp);
        };
        let union = match self.take_element_union(held)? {
            Some(union) => union,
            None if self
                .view_places
                .contains_key(held.split('.').next().unwrap_or(held)) =>
            {
                return self.lend_object_copy(place, temp);
            }
            None => self.take_place(held)?,
        };
        let DirectType::Union(ty) = union.ty.clone() else {
            return Err(format!("direct backend lent the payload of `{held}`"));
        };
        let payload = self.union_member_from_words(&ty, member, &union.values)?;
        self.clear_temporary_union_owned(&union);
        self.mark_temporary_opaque_owned(&payload);
        self.mark_emptied_store_root(temp);
        self.store_root(temp, payload)
    }

    /// Moves the optional at `place`, a field of the element a followed loan
    /// reaches, out of its slot, or copies it where the loan missed. `None`
    /// when generated code does not reach such a slot.
    fn take_element_union(&mut self, place: &str) -> std::result::Result<Option<ValueRef>, String> {
        let Some((slot, ty)) = self.native_loan_projection(place)? else {
            return Ok(None);
        };
        let SlotKind::Optional { none } = slot.kind else {
            return Ok(None);
        };
        let slow_block = self.builder.create_block();
        let own_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder.append_block_param(join_block, types::I64);
        let object = self.native_loan_element(place, slow_block)?;
        let fast_block = self.builder.create_block();
        self.emit_class_check(object, slot.access, slow_block, fast_block);
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(object);
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        let boxed = self.builder.load(types::I64, fields, block, slot.offset);
        self.builder.brif(boxed, own_block, &[], slow_block, &[]);
        self.builder.switch_to_block(own_block);
        self.builder.seal_block(own_block);
        let null = self.builder.iconst(types::I64, 0);
        self.builder.store(fields, null, block, slot.offset);
        let owned = self
            .builder
            .call(self.runtime[RuntimeFn::InstanceOwnField], &[boxed])
            .results[0];
        let tag = self.builder.iconst(types::I64, 1 - none);
        self.builder.jump(join_block, &[tag, owned]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let copy = self.load_place(place)?;
        let copy = self.owned_union_words(copy);
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &copy.values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let value = ValueRef {
            values: self.builder.block_params(join_block).to_vec(),
            ty,
        };
        self.mark_temporary_union_owned(&value);
        Ok(Some(value))
    }

    /// Whether nothing reads the object that holds `place` after a failure
    /// while the place is empty: no cleanup of this function does, and no
    /// class with a drop hook can hold it.
    /// `holder` is the local or loan of the object, and `root` the local it
    /// lies in.
    fn may_empty_place(&self, holder: &str, root: &str) -> bool {
        if self
            .cleanup_places
            .iter()
            .any(|cleanup| cleanup.split('.').next().unwrap_or(cleanup) == root)
        {
            return false;
        }
        let mut reached = HashSet::new();
        let mut open = self
            .classes
            .values()
            .filter(|class| class.methods.iter().any(|method| method.name == "__drop__"))
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>();
        if open.is_empty() {
            return true;
        }
        let Some(DirectType::Opaque(Type::Named(holder, _))) = self.variable_types.get(holder)
        else {
            return false;
        };
        // An enum's payloads and a type argument may hold any class.
        while let Some(name) = open.pop() {
            if name == holder {
                return false;
            }
            if !reached.insert(name) {
                continue;
            }
            let Some(class) = self.classes.get(name) else {
                return false;
            };
            for field in &class.fields {
                let mut names = Vec::new();
                collect_named_types(&field.ty, &mut names);
                for held in names {
                    if self.classes.contains_key(held) {
                        open.push(held);
                    } else if self.enums.contains_key(held) || held == ANY_TYPE {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Lends the object at `place` as a reference of its own: the box the
    /// holder keeps it in, or a new one with a copy. The place keeps its
    /// value.
    fn lend_object_copy(&mut self, place: &str, temp: &str) -> std::result::Result<(), String> {
        let root = place.split('.').next().unwrap_or(place);
        let value = if self.view_places.contains_key(root) {
            self.load_place(place)?
        } else {
            self.load_static_place_slowly(place)?
        };
        let value = self.ensure_opaque(value)?;
        let value = if self.temporary_owns_opaque(&value) {
            value
        } else {
            let retained = ValueRef {
                values: vec![self.retain_opaque_handle(value.values[0])],
                ty: value.ty,
            };
            self.mark_temporary_opaque_owned(&retained);
            retained
        };
        self.mark_emptied_store_root(temp);
        self.store_root(temp, value)
    }

    /// Ends a lend [`Self::lend_object_copy`] made: stores what the call
    /// left in the place it came from, or releases the copy it only read.
    fn end_object_copy(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<(), String> {
        if mutable {
            let value = self.take_place(temp)?;
            let Some((held, member)) = union_payload_place(place) else {
                return self.store_place(place, value);
            };
            let ty @ DirectType::Union(union) = &self.type_of_place(held)? else {
                return Err(format!("direct backend lent the payload of `{held}`"));
            };
            self.clear_temporary_opaque_owned(&value);
            let words = self.union_words_from_member(union, member, value)?;
            let whole = ValueRef {
                values: words,
                ty: ty.clone(),
            };
            self.mark_temporary_union_owned(&whole);
            self.store_place(held, whole)
        } else {
            self.release_root(temp)
        }
    }

    /// Releases the boxes the function's inline lends kept, where it
    /// returns.
    pub(super) fn release_inline_lend_boxes(&mut self) {
        let mut kept = self.inline_lend_boxes.values().copied().collect::<Vec<_>>();
        kept.sort_by_key(|variable| variable.0);
        kept.dedup_by_key(|variable| variable.0);
        for variable in kept {
            let held = self.builder.use_var(variable);
            self.release_opaque_handle(held);
        }
    }
}

/// Stands in [`collect_named_types`] for a type that may be any class.
const ANY_TYPE: &str = "";

/// The names of the classes, enums and builtins `ty` is made of.
fn collect_named_types<'t>(ty: &'t Type, names: &mut Vec<&'t str>) {
    match ty {
        Type::Named(name, args) => {
            names.push(name);
            for arg in args {
                collect_named_types(arg, names);
            }
        }
        Type::Tuple(items) => items
            .iter()
            .for_each(|item| collect_named_types(item, names)),
        Type::Union(union) => union
            .members
            .iter()
            .for_each(|member| collect_named_types(member, names)),
        Type::Unit => {}
        _ => names.push(ANY_TYPE),
    }
}

#[cfg(test)]
#[path = "native_codegen_inline_lends_tests.rs"]
mod tests;
