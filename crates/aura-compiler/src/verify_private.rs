//! Which private methods may assume the invariants of objects in fields.
//!
//! A method that is not `public` may be a helper that repairs an object, so
//! nothing holds of its receiver on entry by itself, and no run checks a
//! class invariant around it. But a private method that calls
//! `self.counter.bump()` has to prove the invariant of `self.counter`, and
//! it can know that only from its callers.
//!
//! This module picks, for each private method, the classes whose objects in
//! fields of the receiver hold their invariants on entry: those of the
//! objects it hands on to a function that assumes as much. Each call then
//! proves the same of the receiver it passes, and a `mut self` method proves
//! it again on return. Both sides ask this module, so nothing is assumed
//! that is not also proved. The receiver's own class invariant is never
//! among them.
//!
//! A private method is visible in its own module only, and the choice reads
//! only that module's functions, so every module that is verified makes the
//! same one. A method is left as it was, assuming nothing, when
//!
//! - it is reached in a way that proves nothing, such as a function value or
//!   module-level code (`verify_guard`), or
//! - it, or a function that calls it, writes inside an object of such a
//!   class. The object may then be in the middle of a change, which is what
//!   private helpers are for.

use std::collections::{BTreeMap, BTreeSet};

use super::exec::{root_of, rvalue_writes, union_payload_index};
use super::{guard, VerifyContext};
use crate::ast::ReceiverKind;
use crate::mir::{
    CallTarget, Instruction, MethodDispatch, MirFunction, MirReceiverKind, Operand, Rvalue,
};
use crate::sema::Type;

/// For each private method, the classes whose objects in fields of its
/// receiver hold their invariants on entry.
pub(crate) type FieldInvariants = BTreeMap<String, BTreeSet<String>>;

/// One call of a function of the program, by the place of its receiver.
struct Call<'a> {
    callee: &'a str,
    receiver: String,
}

/// What this module reads from one function.
struct Body<'a> {
    function: &'a MirFunction,
    types: BTreeMap<&'a str, &'a Type>,
    /// The place each loan borrows from. A loan of a list element has none.
    loans: BTreeMap<&'a str, BTreeSet<String>>,
    calls: Vec<Call<'a>>,
    /// The classes of the objects it hands on to a function that starts
    /// from their invariants, when they lie in fields of `self`.
    passed: BTreeSet<String>,
    /// The classes with invariants inside whose objects it may write.
    broken: BTreeSet<String>,
}

fn joined(place: &str, projection: &str) -> String {
    if projection.is_empty() {
        place.to_string()
    } else {
        format!("{place}.{projection}")
    }
}

impl<'a> Body<'a> {
    fn new(function: &'a MirFunction) -> Self {
        let types = function
            .local_types
            .iter()
            .map(|local| (local.name.as_str(), &local.ty))
            .chain(
                function
                    .params
                    .iter()
                    .map(|param| (param.name.as_str(), &param.ty)),
            )
            .collect();
        let mut loans: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for instruction in instructions(function) {
            let (loan, source) = match instruction {
                Instruction::BeginLoan { loan, source, .. } => (loan, source.clone()),
                Instruction::BeginReturnedLoan {
                    loan,
                    origin,
                    projections,
                    ..
                } => {
                    let sources = loans.entry(loan.as_str()).or_default();
                    sources.extend(
                        projections
                            .iter()
                            .map(|projection| joined(origin, projection)),
                    );
                    continue;
                }
                Instruction::Reborrow {
                    loan,
                    parent,
                    projection,
                    ..
                } => (loan, joined(parent, projection)),
                _ => continue,
            };
            loans.entry(loan.as_str()).or_default().insert(source);
        }
        Self {
            function,
            types,
            loans,
            calls: Vec::new(),
            passed: BTreeSet::new(),
            broken: BTreeSet::new(),
        }
    }

    /// `place`, and each place it borrows from through loans.
    fn sources(&self, place: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut roots = BTreeSet::new();
        let mut work = vec![place.to_string()];
        while let Some(place) = work.pop() {
            let root = root_of(&place).to_string();
            let rest = place[root.len()..].trim_start_matches('.').to_string();
            if roots.insert(root.clone()) {
                for source in self.loans.get(root.as_str()).into_iter().flatten() {
                    work.push(joined(source, &rest));
                }
            }
            found.insert(place);
        }
        found
    }
}

fn operand_place(operand: &Operand) -> Option<&str> {
    match operand {
        Operand::Place(place) | Operand::MovePlace(place) => Some(place),
        _ => None,
    }
}

fn instructions(function: &MirFunction) -> impl Iterator<Item = &Instruction> {
    function.blocks.iter().flat_map(|block| &block.instructions)
}

impl<'a> VerifyContext<'a> {
    fn has_invariant(&self, class: &str) -> bool {
        self.class_invariant(class)
            .is_some_and(|(_, clauses)| !clauses.is_empty())
    }

    /// The classes a value of type `ty` can hold an object of, at any
    /// depth, with the class of the value itself.
    fn classes_inside(&self, ty: &Type) -> BTreeSet<String> {
        let mut seen = vec![ty.clone()];
        let mut classes = BTreeSet::new();
        let mut next = 0;
        // A generic class can hold itself at ever larger types.
        while next < seen.len() && next < 256 {
            let inside: Vec<Type> = match &seen[next] {
                Type::Tuple(items) => items.clone(),
                Type::Union(union) => union.members.clone(),
                Type::Named(name, args) => {
                    let fields = self.class_fields(name, args);
                    if fields.is_some() {
                        classes.insert(name.clone());
                    }
                    let fields = fields.into_iter().flatten().map(|(_, field)| field);
                    let payloads = self.enum_variants(name, args).into_iter().flatten();
                    fields
                        .chain(payloads.flat_map(|(_, payloads)| payloads))
                        .chain(args.iter().cloned())
                        .collect()
                }
                _ => Vec::new(),
            };
            for ty in inside {
                if !seen.contains(&ty) {
                    seen.push(ty);
                }
            }
            next += 1;
        }
        classes
    }

    /// The type of each value on the way to `place`, from its root on, as
    /// far as each step is a field of an object.
    fn field_types(&self, body: &Body<'a>, place: &str) -> Vec<Type> {
        let mut segments = place.split('.');
        let root = segments.next().and_then(|root| body.types.get(root));
        let Some(mut ty) = root.map(|ty| (*ty).clone()) else {
            return Vec::new();
        };
        let mut found = vec![ty.clone()];
        for segment in segments {
            if union_payload_index(segment).is_some() {
                break;
            }
            let Type::Named(name, args) = &ty else {
                break;
            };
            let field = self
                .class_fields(name, args)
                .into_iter()
                .flatten()
                .find(|(field, _)| field == segment);
            let Some((_, next)) = field else {
                break;
            };
            ty = next;
            found.push(ty.clone());
        }
        found
    }

    /// The class of the object at `place`, when it lies in a field of
    /// `self` and it, or an object in it, has an invariant.
    fn field_object(&self, body: &Body<'a>, place: &str) -> Option<String> {
        let depth = place.split('.').count();
        let types = self.field_types(body, place);
        if root_of(place) != "self" || depth < 2 || types.len() != depth {
            return None;
        }
        let ty = types.last()?;
        let Type::Named(name, args) = ty else {
            return None;
        };
        self.class_fields(name, args)?;
        self.classes_inside(ty)
            .iter()
            .any(|class| self.has_invariant(class))
            .then(|| name.clone())
    }

    /// Notes the classes with invariants inside whose objects a write of
    /// `place` lies. A write of the whole object is not one: what it puts
    /// there holds its invariant.
    fn note_write(&self, body: &mut Body<'a>, place: &str) {
        for place in body.sources(place) {
            let mut types = self.field_types(body, &place);
            if types.len() == place.split('.').count() {
                types.pop();
            }
            for ty in types {
                if let Type::Named(name, _) = &ty {
                    if self.has_invariant(name) {
                        body.broken.insert(name.clone());
                    }
                }
            }
        }
    }

    /// Whether `callee` starts from a receiver whose objects hold their
    /// invariants because it is public or a trait implementation method.
    fn assumes_objects(&self, callee: &str) -> bool {
        self.impl_guard(callee).is_some()
            || self.decl(callee).is_some_and(|decl| {
                decl.public
                    && matches!(
                        decl.receiver,
                        Some(ReceiverKind::Borrow | ReceiverKind::BorrowMut)
                    )
            })
    }

    fn read_body(&self, function: &'a MirFunction) -> Body<'a> {
        let mut body = Body::new(function);
        for instruction in instructions(function) {
            let value = match instruction {
                Instruction::Assign { target, value } => {
                    // A loan that starts, or a new local, writes no object.
                    self.note_write(&mut body, target);
                    value
                }
                Instruction::WriteLoan { loan, value } => {
                    self.note_write(&mut body, loan);
                    value
                }
                _ => continue,
            };
            let Rvalue::Call { callee, args, .. } = value else {
                rvalue_writes(value, &mut |place| self.note_write(&mut body, place));
                continue;
            };
            let known = match callee {
                CallTarget::Name(name) => self.function(name).map(|callee| (callee, None)),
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
                } => {
                    let place = receiver_place.as_deref().or(operand_place(object));
                    self.function(function).map(|callee| (callee, place))
                }
                _ => None,
            };
            let Some((callee, receiver)) = known else {
                rvalue_writes(value, &mut |place| self.note_write(&mut body, place));
                continue;
            };
            let assumes = self.assumes_objects(&callee.name);
            if let Some(place) = receiver {
                for source in body.sources(place) {
                    if assumes {
                        let class = self.field_object(&body, &source);
                        body.passed.extend(class);
                    }
                    body.calls.push(Call {
                        callee: &callee.name,
                        receiver: source,
                    });
                }
                if callee.receiver == Some(MirReceiverKind::BorrowMut) {
                    // A private method of the object may leave it broken.
                    let whole = if assumes {
                        place.to_string()
                    } else {
                        format!("{place}.*")
                    };
                    self.note_write(&mut body, &whole);
                }
            }
            for arg in args {
                if let Some(place) = &arg.writeback_place {
                    self.note_write(&mut body, place);
                }
                let sources = operand_place(&arg.value).map(|place| body.sources(place));
                for source in sources.into_iter().flatten() {
                    let class = self.field_object(&body, &source);
                    body.passed.extend(class);
                }
            }
        }
        body
    }

    /// Finds the private methods that assume invariants of objects in
    /// fields, and the classes of those objects. `entry` is the module
    /// being verified.
    pub(super) fn find_field_invariants(
        &self,
        functions: &BTreeMap<&'a str, &'a MirFunction>,
        entry: &str,
        top_level: Option<&str>,
    ) -> (FieldInvariants, BTreeMap<String, String>) {
        let mut chosen = FieldInvariants::new();
        let candidate = |function: &MirFunction| {
            matches!(
                function.receiver,
                Some(MirReceiverKind::Borrow | MirReceiverKind::BorrowMut)
            ) && !function.name.contains('[')
                && !function.name.contains(" for ")
                && self.decl(&function.name).is_some_and(|decl| !decl.public)
                && !guard::is_generic(function)
        };
        let holds = |function: &MirFunction| {
            let receiver = function
                .local_types
                .iter()
                .find(|local| local.name == "self");
            receiver.is_some_and(|local| {
                let inside = self.classes_inside(&local.ty);
                let own =
                    |class: &&String| matches!(&local.ty, Type::Named(name, _) if name == *class);
                inside
                    .iter()
                    .filter(|class| !own(class))
                    .any(|class| self.has_invariant(class))
            })
        };
        let homes: BTreeSet<&str> = functions
            .values()
            .filter(|function| candidate(function) && holds(function))
            .map(|function| self.owner_module(function))
            .collect();
        if homes.is_empty() {
            return Default::default();
        }
        let bodies: Vec<Body<'a>> = functions
            .values()
            .filter(|function| {
                homes.contains(self.owner_module(function)) && !function.name.contains('[')
            })
            .map(|function| self.read_body(function))
            .collect();
        for body in &bodies {
            if candidate(body.function) && !body.passed.is_empty() {
                chosen.insert(body.function.name.clone(), body.passed.clone());
            }
        }
        if chosen.is_empty() {
            return Default::default();
        }
        // A private method that calls a chosen one on its own receiver, or
        // on a part of it, needs what that one assumes.
        loop {
            let mut added = Vec::new();
            for body in &bodies {
                let name = &body.function.name;
                if !candidate(body.function) {
                    continue;
                }
                for call in &body.calls {
                    if root_of(&call.receiver) != "self" {
                        continue;
                    }
                    for class in chosen.get(call.callee).into_iter().flatten() {
                        if !chosen.get(name).is_some_and(|own| own.contains(class)) {
                            added.push((name.clone(), class.clone()));
                        }
                    }
                }
            }
            if added.is_empty() {
                break;
            }
            for (name, class) in added {
                chosen.entry(name).or_default().insert(class);
            }
        }
        let names: BTreeSet<&str> = functions
            .keys()
            .copied()
            .filter(|name| chosen.contains_key(*name))
            .collect();
        let guards = guard::guards(functions, &names, entry, top_level, |function| {
            self.owner_module(function)
        });
        chosen.retain(|name, _| guards.guarded.contains(name));
        // Drop what a writer of such an object, or a caller that cannot
        // prove it, rules out, until nothing more is.
        let inside: BTreeMap<String, BTreeSet<String>> = chosen
            .values()
            .flatten()
            .map(|class| {
                let args = self.classes[class.as_str()].type_params.iter();
                let ty = Type::Named(
                    class.clone(),
                    args.map(|name| Type::TypeParam(name.clone())).collect(),
                );
                (class.clone(), self.classes_inside(&ty))
            })
            .collect();
        loop {
            let mut dropped = Vec::new();
            for body in &bodies {
                let name = &body.function.name;
                let breaks = |class: &String| !inside[class].is_disjoint(&body.broken);
                for class in chosen.get(name).into_iter().flatten() {
                    if breaks(class) {
                        dropped.push((name.clone(), class.clone()));
                    }
                }
                // A function that is not a method has a `self` only when it
                // is a closure, whose captures nothing is known of.
                let knows = |class: &String| {
                    self.assumes_objects(name)
                        || chosen.get(name).is_some_and(|own| own.contains(class))
                };
                for call in &body.calls {
                    let of_self = root_of(&call.receiver) == "self";
                    for class in chosen.get(call.callee).into_iter().flatten() {
                        if breaks(class) || (of_self && !knows(class)) {
                            dropped.push((call.callee.to_string(), class.clone()));
                        }
                    }
                }
            }
            if dropped.is_empty() {
                break;
            }
            for (name, class) in dropped {
                if let Some(classes) = chosen.get_mut(&name) {
                    classes.remove(&class);
                }
            }
            chosen.retain(|_, classes| !classes.is_empty());
        }
        let mut charged = guards.charged;
        charged.retain(|_, target| chosen.contains_key(target));
        (chosen, charged)
    }
}
