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
//! An object of a generic class, or in one, has no fixed layout, so it is
//! never inline. A `mut` method called on it, as an iterator adapter calls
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

use super::classes::ClassRecord;
use super::*;

/// The start of the names of the temporaries [`lend_inline_objects`] makes.
/// The lending pass numbers its own `%tN`.
const TEMPORARY_PREFIX: &str = "%inline";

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
            functions: module
                .functions
                .iter()
                .map(|function| (function.name.as_str(), function))
                .collect(),
            borrowing: crate::mir::ownership::kept_arguments(module),
        }
    }

    /// The class whose objects another class keeps inline: it is not Copy,
    /// takes no type arguments, and has no C layout.
    pub(super) fn inline_class(&self, ty: &Type) -> Option<&MirClass> {
        let Type::Named(name, args) = ty else {
            return None;
        };
        self.classes.get(name).filter(|class| {
            args.is_empty()
                && class.type_params.is_empty()
                && !class.copy
                && class.c_layout.is_none()
        })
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

    /// The type of the value a field path names, through generic classes
    /// too, unless it is a builtin collection or a Copy value.
    fn held_object_type(&self, function: &MirFunction, place: &str) -> Option<Type> {
        let (root, path) = place.split_once('.')?;
        let mut ty = self.root_type(function, root)?;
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
        match &ty {
            Type::Named(name, _) => !self.classes.get(name)?.copy,
            Type::TypeParam(name) => !name.starts_with("dyn "),
            _ => false,
        }
        .then_some(ty)
    }

    /// The type of the object `place` names when it lies inline in the
    /// instance at the place's root.
    fn inline_object_type(&self, function: &MirFunction, place: &str) -> Option<Type> {
        let (root, path) = place.split_once('.')?;
        let mut ty = self.root_type(function, root)?;
        for field in path.split('.') {
            let class = self.inline_class(&ty)?;
            ty = class
                .fields
                .iter()
                .find(|candidate| candidate.name == field)?
                .ty
                .clone();
        }
        self.inline_class(&ty)?;
        Some(ty)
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
                        && program.inline_class(&param.ty).is_some()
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
                        !named(instruction) || passes_on(instruction, name, program, &mut passed_to)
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
                    && program.inline_class(&param.ty).is_some() =>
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

struct Planner<'p, 'm> {
    program: &'p Program<'m>,
    keepers: &'p HashSet<Slot>,
}

impl Planner<'_, '_> {
    /// The lends of the call `instruction` makes. `views` holds the names
    /// of the function's loans: what one names is not known here, so
    /// nothing is lent through it.
    fn plan(
        &self,
        function: &MirFunction,
        views: &HashSet<&str>,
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
        let lends = self.plan_inline(function, views, target, &call);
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
        views: &HashSet<&str>,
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
        let away = |other: &str| {
            let named = other.split(['.', '[']).next().unwrap_or(other);
            named != root && !views.contains(named)
        };
        let args_stay_away = args.iter().all(|arg| {
            arg.writeback_place.as_deref().is_none_or(away)
                && match &arg.value {
                    Operand::Place(other) | Operand::MovePlace(other) => {
                        away(other)
                            && self
                                .program
                                .root_type(function, other)
                                .is_some_and(|ty| cannot_be_callable(&ty))
                    }
                    Operand::Function { .. } => false,
                    _ => true,
                }
        });
        if !changed || written != place || views.contains(root) || !away(target) || !args_stay_away
        {
            return None;
        }
        Some(PlannedLend {
            slot: None,
            place: place.clone(),
            ty: self.program.held_object_type(function, place)?,
            mutable: true,
        })
    }

    /// The lends of objects held inline that `call` takes.
    fn plan_inline(
        &self,
        function: &MirFunction,
        views: &HashSet<&str>,
        target: &str,
        call: &CallSlots<'_>,
    ) -> Vec<PlannedLend> {
        let (Some(callee), Some(borrowed)) = (
            self.program.functions.get(call.function),
            self.program.borrowing.get(call.function),
        ) else {
            return Vec::new();
        };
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
            if views.contains(place.split('.').next().unwrap_or(place)) {
                return None;
            }
            let ty = self.program.inline_object_type(function, place)?;
            Some((place.clone(), ty))
        };
        let mut lends = Vec::new();
        if let Some((operand, written)) = call.receiver {
            let mutable = match callee.receiver {
                Some(MirReceiverKind::Borrow)
                    if borrowed.receiver == Some(MirReceiverKind::Borrow) =>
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
                    if borrowed.params.get(index) == Some(&MirReceiverKind::Borrow) =>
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
        lends.retain(|lend| {
            replaced.iter().all(|(place, slot)| {
                *slot == Some(lend.slot)
                    || (!crate::mir::mir_place_paths_overlap(place, &lend.place)
                        && !views.contains(place.split(['.', '[']).next().unwrap_or(place)))
            })
        });
        lends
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
    let views = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginLoan { loan, .. }
            | Instruction::BeginElementLoan { loan, .. }
            | Instruction::BeginReturnedLoan { loan, .. }
            | Instruction::Reborrow { loan, .. }
            | Instruction::ReborrowElement { loan, .. } => Some(loan.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let mut locals = Vec::new();
    let mut blocks = Vec::with_capacity(function.blocks.len());
    for block in &function.blocks {
        let mut instructions = Vec::<Instruction>::with_capacity(block.instructions.len());
        for (position, instruction) in block.instructions.iter().enumerate() {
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
            // makes. The lend hands the callee its own.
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
                let retained = instructions[first..].iter().position(
                    |earlier| matches!(earlier, Instruction::Retain { place } if *place == lend.place),
                );
                if let Some(index) = retained {
                    instructions.remove(first + index);
                }
                retained.is_some()
            });
            if lends.is_empty() {
                instructions.push(instruction.clone());
                continue;
            }
            let mut call = instruction.clone();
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
        blocks.push(BasicBlock {
            label: block.label.clone(),
            instructions,
            terminator: block.terminator.clone(),
        });
    }
    (!locals.is_empty()).then_some((blocks, locals))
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
    /// The instance that holds the object.
    root: String,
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
        if self.view_places.contains_key(root) {
            return Ok(None);
        }
        let Some(DirectType::Opaque(Type::Named(outer, args))) = self.variable_types.get(root)
        else {
            return Ok(None);
        };
        if !args.is_empty() || !self.classes.contains_key(outer) {
            return Ok(None);
        }
        let outer = outer.clone();
        let Ok(DirectType::Opaque(Type::Named(inner, args))) = self.type_of_place(place) else {
            return Ok(None);
        };
        if !args.is_empty() || !self.classes.contains_key(&inner) {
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
        self.lent_temps.insert(temp.to_string(), mutable);
        let Some((root, outer, inner, offset)) = self.inline_object(place)? else {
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
        let object = self.load_root(&root)?.values[0];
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
                    root,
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
        if mutable {
            self.publish_mutable_root_write_through(&lend.root)?;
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
        let root = place.split('.').next().unwrap_or(place);
        if !mutable || !self.may_empty_place(place) {
            return self.lend_object_copy(place, temp);
        }
        let Some(index) = self.mutable_param_indices.get(root).copied() else {
            return self.take_lent_place_into(place, temp);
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
                self.take_lent_place_into(place, temp)?;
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

    /// Whether nothing reads the object that holds `place` after a failure
    /// while the place is empty: no cleanup of this function does, and no
    /// class with a drop hook can hold it.
    fn may_empty_place(&self, place: &str) -> bool {
        let root = place.split('.').next().unwrap_or(place);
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
        let Some(DirectType::Opaque(Type::Named(holder, _))) = self.variable_types.get(root) else {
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
        let value = self.load_static_place_slowly(place)?;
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
            self.store_place(place, value)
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
