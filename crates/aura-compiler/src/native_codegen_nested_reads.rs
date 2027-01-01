//! Reads of a collection that an object keeps in a field, where the object
//! is itself an element, as `contacts[c].points[k].x` and
//! `contacts[c].points.len()` make them, and of an `Array` in a field, as
//! `self.data[i]` makes them.
//!
//! The MIR of such a read takes the element, then the field, then releases
//! the element, and reads the field. Each step is a value of its own, so the
//! element is copied or its box counted, and the list in the field is given
//! a second holder. That costs several runtime calls, and a list with two
//! holders gives up its room for writes in place, so the next write to it
//! goes through the runtime too.
//!
//! [`borrow_nested_reads`] states the read as a loan instead: a shared loan
//! of the element, which generated code follows to the box in its slot, and
//! a lend of the field to the one operation that reads it (see
//! `native_codegen_element_loans.rs` and `native_codegen_classes.rs`). When
//! the operation is an element read that another field read follows, the
//! next element is a loan nested in the first.
//!
//! `solve(contacts[c])`, a call that may change the element, lends it the
//! box in the element's slot the same way, when the function leaves the box
//! where it is.
//!
//! A value generated code keeps as words, such as an object of two floats, is
//! read from its element before a call that takes it, and stored after one
//! that may change it.
//!
//! The loan lives from the first element read to the operation. A rewrite
//! happens only when all that lies between is straight-line code that calls
//! no function and names nothing that overlaps the list, so nothing could
//! change the list or see that it is borrowed. The checks and the order in
//! which they fail stay as they were.
//!
//! It runs on validated MIR: the emitter alone reads these loans.

use std::collections::{HashMap, HashSet};

use super::inline_lends::{box_keepers, is_list, replace_call_place, Program, Slot};
use super::*;
use crate::mir::{instruction_place_mentions, mir_place_paths_overlap, terminator_place_mentions};
use crate::runtime_ops::{ArrayOp, DictOp, ListOp, SetOp};

/// The start of the names of the temporaries [`borrow_nested_reads`] makes.
const TEMPORARY_PREFIX: &str = "%held";

pub(super) fn borrow_nested_reads(module: &mut MirModule) {
    if module.ownership != crate::mir::MirOwnership::Explicit {
        return;
    }
    let rewrites = {
        let program = Program::of(module);
        let keepers = box_keepers(module, &program);
        module
            .functions
            .iter()
            .chain(module.top_level.iter())
            .map(|function| Reads::new(&program, &keepers, function).rewrite())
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

pub(super) fn root(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap_or(place)
}

pub(super) fn is_collection(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if matches!(name.as_str(), "list" | "dict" | "set" | "Array"))
}

fn is_array(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if name == "Array")
}

/// Whether `op` only reads its receiver, and its result holds no view of it.
pub(super) fn only_reads(op: RuntimeOp) -> bool {
    matches!(
        op,
        RuntimeOp::List(
            ListOp::Len
                | ListOp::IsEmpty
                | ListOp::Get
                | ListOp::IndexOf
                | ListOp::Count
                | ListOp::Contains
                | ListOp::Index
                | ListOp::IndexScalar(_)
                | ListOp::IndexUnchecked
                | ListOp::IndexScalarUnchecked(_)
        ) | RuntimeOp::Dict(
            DictOp::Len
                | DictOp::IsEmpty
                | DictOp::Get
                | DictOp::GetStr
                | DictOp::GetInt64
                | DictOp::ContainsKey
                | DictOp::ContainsKeyInt64
                | DictOp::Index
        ) | RuntimeOp::Set(SetOp::Len | SetOp::IsEmpty | SetOp::Contains | SetOp::ContainsInt64)
            | RuntimeOp::Array(ArrayOp::Len | ArrayOp::Get | ArrayOp::Index | ArrayOp::ReadAt)
    )
}

/// Whether `op` replaces elements of its receiver where they lie.
fn replaces_elements(op: RuntimeOp) -> bool {
    matches!(
        op,
        RuntimeOp::List(ListOp::SetIndex | ListOp::SetIndexScalar(_) | ListOp::Swap)
            | RuntimeOp::Array(
                ArrayOp::Set
                    | ArrayOp::SetIndex
                    | ArrayOp::WriteAt
                    | ArrayOp::Fill
                    | ArrayOp::Assign
                    | ArrayOp::AssignWords
                    | ArrayOp::UpdateWords
            )
    )
}

/// A runtime operation on a receiver it names as a place.
pub(super) struct Operation<'i> {
    target: &'i str,
    pub(super) op: RuntimeOp,
    pub(super) receiver: &'i str,
    args: &'i [MirArg],
}

pub(super) fn operation(instruction: &Instruction) -> Option<Operation<'_>> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op,
                        receiver: Some(Operand::Place(receiver)),
                        receiver_place,
                    },
                args,
                ..
            },
    } = instruction
    else {
        return None;
    };
    (receiver_place
        .as_ref()
        .is_none_or(|place| place == receiver))
    .then_some(Operation {
        target,
        op: *op,
        receiver,
        args,
    })
}

impl<'i> Operation<'i> {
    pub(super) fn target(&self) -> &'i str {
        self.target
    }

    /// The element this operation reads by position: the selector, where
    /// the read stands, and whether it checks the position.
    pub(super) fn selected(&self) -> Option<(Operand, Span, bool)> {
        let selector = self.args.first()?.value.clone();
        if !matches!(selector, Operand::Place(_) | Operand::Int(_)) {
            return None;
        }
        match (self.op, self.args) {
            (RuntimeOp::List(ListOp::Index), [_, line, column]) => {
                let (Operand::Int(line), Operand::Int(column)) = (&line.value, &column.value)
                else {
                    return None;
                };
                let span = Span {
                    line: usize::try_from(*line).ok()?,
                    column: usize::try_from(*column).ok()?,
                };
                Some((selector, span, true))
            }
            _ => None,
        }
    }

    /// The dictionary entry this operation reads: the key, and where the
    /// read stands.
    pub(super) fn selected_entry(&self) -> Option<(Operand, Span)> {
        let (RuntimeOp::Dict(DictOp::Index), [key, line, column]) = (self.op, self.args) else {
            return None;
        };
        let (Operand::Int(line), Operand::Int(column)) = (&line.value, &column.value) else {
            return None;
        };
        let span = Span {
            line: usize::try_from(*line).ok()?,
            column: usize::try_from(*column).ok()?,
        };
        matches!(
            key.value,
            Operand::Place(_) | Operand::Int(_) | Operand::String(_)
        )
        .then(|| (key.value.clone(), span))
    }

    /// Whether the operation names nothing that overlaps `place` but its
    /// receiver. Another field of the same object is a slot of its own.
    fn leaves_place(&self, place: &str) -> bool {
        let apart = |other: &str| !other.contains('[') && !mir_place_paths_overlap(other, place);
        apart(self.target)
            && self.args.iter().all(|arg| {
                arg.writeback_place.is_none()
                    && match &arg.value {
                        Operand::Place(other) | Operand::MovePlace(other) => apart(other),
                        _ => true,
                    }
            })
    }

    /// Whether the operation names `place`'s root only as its receiver.
    pub(super) fn stays_away_from(&self, place: &str) -> bool {
        let away = |other: &str| root(other) != root(place);
        away(self.target)
            && self.args.iter().all(|arg| {
                arg.writeback_place.is_none()
                    && match &arg.value {
                        Operand::Place(other) | Operand::MovePlace(other) => away(other),
                        _ => true,
                    }
            })
    }
}

pub(super) fn names_of(instruction: &Instruction) -> Vec<&str> {
    let mut names = Vec::new();
    instruction_place_mentions(instruction, &mut names);
    if let Instruction::Assign { target, .. } = instruction {
        names.push(target);
    }
    names
}

/// The rewritten read that starts at an instruction: what stands in place
/// of it and of everything up to `end`.
struct Rewrite {
    instructions: Vec<Instruction>,
    end: usize,
}

struct Reads<'p, 'm, 'f> {
    program: &'p Program<'m>,
    keepers: &'p HashSet<Slot>,
    function: &'f MirFunction,
    /// How many instructions and terminators name each root.
    mentions: HashMap<&'f str, usize>,
    /// The loans of the function, and those of an element or a place in
    /// one, by whether they may change it.
    views: HashSet<&'f str>,
    elements: HashMap<&'f str, bool>,
    /// The loans of a field of an element. A row of a list of lists that is
    /// only read is not one: generated code has forms of its own for those.
    fields: HashSet<&'f str>,
    /// The place each `view mut` borrows, for a view begun at one place of
    /// the function.
    viewed: HashMap<&'f str, Option<&'f str>>,
    locals: Vec<crate::mir::MirLocalType>,
    changed: bool,
}

impl<'p, 'm, 'f> Reads<'p, 'm, 'f> {
    fn new(
        program: &'p Program<'m>,
        keepers: &'p HashSet<Slot>,
        function: &'f MirFunction,
    ) -> Self {
        let mut mentions = HashMap::new();
        let mut views = HashSet::new();
        let mut elements = HashMap::new();
        let mut fields = HashSet::new();
        let mut viewed = HashMap::new();
        for block in &function.blocks {
            for instruction in &block.instructions {
                let roots = names_of(instruction)
                    .into_iter()
                    .map(root)
                    .collect::<HashSet<_>>();
                for name in roots {
                    *mentions.entry(name).or_insert(0) += 1;
                }
                match instruction {
                    Instruction::BeginLoan {
                        loan,
                        source,
                        mutable,
                        ..
                    } => {
                        views.insert(loan.as_str());
                        viewed
                            .entry(loan.as_str())
                            .and_modify(|source| *source = None)
                            .or_insert(mutable.then_some(source.as_str()));
                    }
                    Instruction::BeginReturnedLoan { loan, .. } => {
                        views.insert(loan.as_str());
                        viewed.insert(loan.as_str(), None);
                    }
                    Instruction::Reborrow {
                        loan,
                        parent,
                        projection,
                        mutable,
                        ..
                    } => {
                        views.insert(loan.as_str());
                        if !projection.is_empty() {
                            fields.insert(loan.as_str());
                        }
                        if elements.contains_key(parent.as_str()) {
                            elements.insert(loan.as_str(), *mutable);
                        }
                    }
                    Instruction::BeginElementLoan {
                        loan,
                        projection,
                        mutable,
                        ..
                    }
                    | Instruction::ReborrowElement {
                        loan,
                        projection,
                        mutable,
                        ..
                    } => {
                        views.insert(loan.as_str());
                        if !projection.is_empty() {
                            fields.insert(loan.as_str());
                        }
                        elements.insert(loan.as_str(), *mutable);
                    }
                    _ => {}
                }
            }
            for name in terminator_place_mentions(&block.terminator) {
                *mentions.entry(root(name)).or_insert(0) += 1;
            }
        }
        Self {
            program,
            keepers,
            function,
            mentions,
            views,
            elements,
            fields,
            viewed,
            locals: Vec::new(),
            changed: false,
        }
    }

    fn rewrite(mut self) -> Option<(Vec<BasicBlock>, Vec<crate::mir::MirLocalType>)> {
        let function = self.function;
        let blocks = function
            .blocks
            .iter()
            .map(|block| BasicBlock {
                label: block.label.clone(),
                instructions: self.rewrite_block(&block.instructions),
                terminator: block.terminator.clone(),
            })
            .collect();
        self.changed.then_some((blocks, self.locals))
    }

    fn rewrite_block(&mut self, instructions: &[Instruction]) -> Vec<Instruction> {
        let mut rewritten = Vec::with_capacity(instructions.len());
        let mut index = 0;
        while index < instructions.len() {
            let rewrite = self
                .element_read(instructions, index)
                .or_else(|| self.loan_read(instructions, index))
                .or_else(|| self.held_operation(instructions, index))
                .or_else(|| self.passed_words(instructions, index))
                .or_else(|| self.changed_element(instructions, index));
            match rewrite {
                Some(rewrite) => {
                    self.changed = true;
                    rewritten.extend(rewrite.instructions);
                    index = rewrite.end;
                }
                None => {
                    rewritten.push(instructions[index].clone());
                    index += 1;
                }
            }
        }
        rewritten
    }

    fn type_of(&self, place: &str) -> Option<Type> {
        let (root, path) = place.split_once('.').unwrap_or((place, ""));
        let mut ty = self.program.root_type(self.function, root)?;
        for field in path.split('.').filter(|field| !field.is_empty()) {
            ty = self.program.inline_class_field(&ty, field)?;
        }
        Some(ty)
    }

    /// `local` is named by the instruction that sets it, one that reads it,
    /// and its release.
    fn is_read_once(&self, local: &str) -> bool {
        !local.contains('.')
            && !self.views.contains(local)
            && self.mentions.get(local).copied() == Some(3)
    }

    fn releases(&self, instruction: Option<&Instruction>, local: &str) -> bool {
        matches!(instruction, Some(Instruction::Release { place }) if place == local)
    }

    /// `list[i].field...`: the read of an element of a list of objects.
    fn element_read(&mut self, instructions: &[Instruction], index: usize) -> Option<Rewrite> {
        let (source, read, after) = match &instructions[index] {
            Instruction::Lend { place, temp, .. } => {
                let read = operation(instructions.get(index + 1)?)?;
                let ended = matches!(
                    instructions.get(index + 2),
                    Some(Instruction::EndLend { temp: ended, .. }) if ended == temp
                );
                if !ended || read.receiver != temp || !self.is_read_once(temp) {
                    return None;
                }
                (place.as_str(), read, index + 3)
            }
            instruction => {
                let read = operation(instruction)?;
                (read.receiver, read, index + 1)
            }
        };
        let (selector, span, checked) = read.selected()?;
        if source.contains('[')
            || self.views.contains(root(source))
            || !read.stays_away_from(source)
            || !matches!(self.type_of(source)?, Type::Named(name, _) if name == "list")
        {
            return None;
        }
        let element = read.target;
        let begin = Instruction::BeginElementLoan {
            loan: element.to_string(),
            source: source.to_string(),
            selector,
            projection: String::new(),
            mutable: false,
            span,
            checked,
            proved: false,
        };
        let mut rewrite = self.field_read(instructions, after, element, source)?;
        rewrite.instructions.insert(0, begin);
        rewrite.instructions.push(Instruction::EndLoan {
            loan: element.to_string(),
        });
        Some(rewrite)
    }

    /// What reads a collection field of the object `element`, a local that
    /// only that read and a release name, from `start` on. The object is to
    /// become a loan. Everything up to the read stays, except the
    /// instructions that copied the object and its field.
    fn field_read(
        &mut self,
        instructions: &[Instruction],
        start: usize,
        element: &str,
        source: &str,
    ) -> Option<Rewrite> {
        self.program
            .inline_class(&self.program.root_type(self.function, element)?)?;
        let mut held = element.to_string();
        let mut place = element.to_string();
        let mut next = start;
        loop {
            let Some(Instruction::Assign {
                target,
                value:
                    Rvalue::Member {
                        object: Operand::Place(object),
                        field,
                    },
            }) = instructions.get(next)
            else {
                return None;
            };
            if *object != held
                || !self.is_read_once(&held)
                || !self.releases(instructions.get(next + 1), &held)
            {
                return None;
            }
            place = format!("{place}.{field}");
            held.clone_from(target);
            next += 2;
            let ty = self.program.root_type(self.function, &held)?;
            if is_collection(&ty) {
                break;
            }
            self.program.inline_class(&ty)?;
        }
        self.collection_read(instructions, next, &held, &place, source)
    }

    /// What reads a field of the object `element` that is no collection, as
    /// `.hidden` does in `groups[g].items[i].hidden`, at `start`. The object
    /// is to become a loan, and the read names the place in it.
    fn value_read(
        &self,
        instructions: &[Instruction],
        start: usize,
        element: &str,
    ) -> Option<Rewrite> {
        self.program
            .inline_class(&self.program.root_type(self.function, element)?)?;
        let read = instructions.get(start)?;
        let Instruction::Assign {
            target,
            value:
                Rvalue::Member {
                    object: Operand::Place(object),
                    field,
                },
        } = read
        else {
            return None;
        };
        (object == element
            && self.is_read_once(element)
            && self.releases(instructions.get(start + 1), element))
        .then(|| Rewrite {
            instructions: vec![Instruction::Assign {
                target: target.clone(),
                value: Rvalue::Use(Operand::Place(format!("{element}.{field}"))),
            }],
            end: start + 2,
        })
    }

    /// The one operation that reads the collection `held`, a copy of the one
    /// at `place`, from `start` on, on a lend of `place` instead.
    fn collection_read(
        &mut self,
        instructions: &[Instruction],
        start: usize,
        held: &str,
        place: &str,
        source: &str,
    ) -> Option<Rewrite> {
        if !self.is_read_once(held) {
            return None;
        }
        let distance = instructions[start..].iter().position(|instruction| {
            names_of(instruction)
                .into_iter()
                .any(|name| root(name) == held)
        })?;
        let at = start + distance;
        let between = &instructions[start..at];
        if !between
            .iter()
            .all(|instruction| leaves_alone(instruction, source))
        {
            return None;
        }
        let read = operation(&instructions[at])?;
        if read.receiver != held
            || !only_reads(read.op)
            || !read.stays_away_from(held)
            || !read.stays_away_from(place)
            || !read.stays_away_from(source)
            || !self.releases(instructions.get(at + 1), held)
        {
            return None;
        }
        // The reads in between may be nested ones too.
        let mut rewritten = self.rewrite_block(between);
        if let Some((selector, span, _)) = read.selected() {
            let nested = self
                .field_read(instructions, at + 2, read.target, source)
                .or_else(|| self.value_read(instructions, at + 2, read.target));
            if let Some(nested) = nested {
                let (parent, projection) = place.split_once('.')?;
                rewritten.push(Instruction::Reborrow {
                    loan: held.to_string(),
                    parent: parent.to_string(),
                    projection: projection.to_string(),
                    mutable: false,
                });
                rewritten.push(Instruction::ReborrowElement {
                    loan: read.target.to_string(),
                    parent: held.to_string(),
                    selector,
                    projection: String::new(),
                    mutable: false,
                    span,
                    proved: false,
                });
                rewritten.extend(nested.instructions);
                rewritten.push(Instruction::EndLoan {
                    loan: read.target.to_string(),
                });
                rewritten.push(Instruction::EndLoan {
                    loan: held.to_string(),
                });
                return Some(Rewrite {
                    instructions: rewritten,
                    end: nested.end,
                });
            }
        }
        rewritten.push(Instruction::Lend {
            place: place.to_string(),
            temp: held.to_string(),
            mutable: false,
        });
        rewritten.push(instructions[at].clone());
        rewritten.push(Instruction::EndLend {
            place: place.to_string(),
            temp: held.to_string(),
            mutable: false,
        });
        Some(Rewrite {
            instructions: rewritten,
            end: at + 2,
        })
    }

    /// A read of what an element loan selects, copied out to read a
    /// collection in it once: the collection itself, or a field of the
    /// object it is.
    fn loan_read(&mut self, instructions: &[Instruction], index: usize) -> Option<Rewrite> {
        let Instruction::ReadLoan { target, loan } = &instructions[index] else {
            return None;
        };
        if super::view_locals::is_view_local(target) {
            return None;
        }
        let ty = self.program.root_type(self.function, target)?;
        if !self.elements.contains_key(loan.as_str()) {
            // A `view mut` of a collection in an object stands for its
            // place, as in `held_operation`.
            self.viewed.get(loan.as_str())?.as_ref()?;
            let place = self.borrowed_place(loan)?;
            if !is_collection(&ty)
                || !place.contains('.')
                || place.contains('[')
                || self.views.contains(root(&place))
            {
                return None;
            }
            return self.collection_read(instructions, index + 1, target, &place, loan);
        }
        // A loan that ends once it is read lives on to the operation.
        let ended = matches!(
            instructions.get(index + 1),
            Some(Instruction::EndLoan { loan: ended }) if ended == loan
        );
        let start = index + 1 + usize::from(ended);
        let source = self.selected_list(loan)?;
        let mut rewrite = if is_collection(&ty) {
            self.collection_read(instructions, start, target, loan, &source)?
        } else {
            let mut rewrite = self.field_read(instructions, start, target, &source)?;
            for instruction in &mut rewrite.instructions {
                rename_parent(instruction, target, loan);
            }
            rewrite
        };
        if ended {
            rewrite
                .instructions
                .push(Instruction::EndLoan { loan: loan.clone() });
        }
        Some(rewrite)
    }

    /// The list the element loan `loan` is rooted in.
    fn selected_list(&self, loan: &str) -> Option<String> {
        let mut loan = loan;
        // A loan's parents began before it, so the walk ends.
        for _ in 0..self.views.len() {
            let begun = self
                .function
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .find_map(|instruction| match instruction {
                    Instruction::BeginElementLoan {
                        loan: begun,
                        source,
                        ..
                    } if begun == loan => Some((source, true)),
                    Instruction::Reborrow {
                        loan: begun,
                        parent,
                        ..
                    }
                    | Instruction::ReborrowElement {
                        loan: begun,
                        parent,
                        ..
                    } if begun == loan => Some((parent, false)),
                    _ => None,
                })?;
            match begun {
                (source, true) => return Some(source.clone()),
                (parent, false) => loan = parent,
            }
        }
        None
    }

    fn temporary(&mut self, ty: Type) -> String {
        let name = format!("{TEMPORARY_PREFIX}{}", self.locals.len());
        self.locals.push(crate::mir::MirLocalType {
            name: name.clone(),
            ty,
        });
        name
    }

    /// A call that takes a value generated code keeps as words from an
    /// element a loan selects, `body.pos.add(v)` or `push(bodies[i].pos)`:
    /// the words are read before the call, and stored after a call that may
    /// change them, where the element lies.
    fn passed_words(&mut self, instructions: &[Instruction], index: usize) -> Option<Rewrite> {
        let selects = |reads: &Self, place: &str| {
            !place.contains('[') && reads.elements.contains_key(root(place))
        };
        // The lending pass may have lent the value already.
        if let [Instruction::Lend {
            place,
            temp,
            mutable,
        }, call, Instruction::EndLend { temp: ended, .. }, ..] = &instructions[index..]
        {
            if ended != temp
                || !selects(self, place)
                || !matches!(call, Instruction::Assign { .. })
                || names_of(call)
                    .into_iter()
                    .any(|name| root(name) == root(place))
                || !self.program.is_words(&self.type_of(place)?)
            {
                return None;
            }
            let mut rewritten = vec![read_words(temp, place), call.clone()];
            if *mutable {
                rewritten.push(write_words(place, temp));
            }
            return Some(Rewrite {
                instructions: rewritten,
                end: index + 3,
            });
        }
        let mut at = index;
        while matches!(instructions.get(at), Some(Instruction::Retain { .. })) {
            at += 1;
        }
        let retained = &instructions[index..at];
        let call = instructions.get(at)?;
        let Instruction::Assign {
            target,
            value: Rvalue::Call { callee, args, .. },
        } = call
        else {
            return None;
        };
        if matches!(
            instructions.get(at + 1),
            Some(Instruction::BeginReturnedLoan { .. })
        ) {
            return None;
        }
        let mut taken = Vec::new();
        if let CallTarget::Member {
            object: Operand::Place(place),
            receiver_place,
            dispatch: Some(MethodDispatch::Static { function }),
            ..
        } = callee
        {
            let changes = self
                .program
                .functions
                .get(function.as_str())?
                .receiver
                .is_some_and(|receiver| receiver == MirReceiverKind::BorrowMut);
            taken.push((place, changes.then_some(receiver_place.as_ref()).flatten()));
        } else if !matches!(callee, CallTarget::Name(function) if self.program.functions.contains_key(function.as_str()))
        {
            return None;
        }
        taken.extend(args.iter().filter_map(|arg| match &arg.value {
            Operand::Place(place) => Some((place, arg.writeback_place.as_ref())),
            _ => None,
        }));
        taken.retain(|(place, _)| selects(self, place));
        // The call reads any other value a loan selects, `plan.waste` in
        // `wear(tiles[i], plan.waste)`, where it lies.
        let changed = taken
            .iter()
            .filter(|(_, written)| written.is_some())
            .map(|(place, _)| root(place))
            .collect::<HashSet<_>>();
        taken.retain(|(place, written)| {
            written.is_some()
                || changed.contains(root(place))
                || self
                    .type_of(place)
                    .is_none_or(|ty| self.program.is_words(&ty))
        });
        let mut reads = Vec::new();
        let mut writes = Vec::new();
        let mut rewritten = call.clone();
        for (position, (place, written)) in taken.iter().enumerate() {
            let ty = self.type_of(place)?;
            // One place taken twice would need one temporary for both.
            if !self.program.is_words(&ty)
                || written.is_some_and(|written| written != *place)
                || taken[..position].iter().any(|(other, _)| other == place)
                || root(target) == root(place)
            {
                return None;
            }
            let temp = self.temporary(ty);
            let Instruction::Assign { value, .. } = &mut rewritten else {
                return None;
            };
            replace_call_place(value, place, &temp);
            reads.push(read_words(&temp, place));
            if written.is_some() {
                writes.push(write_words(place, &temp));
            }
        }
        if reads.is_empty() {
            return None;
        }
        // The words hold no reference.
        reads.splice(
            0..0,
            retained
                .iter()
                .filter(|retain| {
                    !matches!(retain, Instruction::Retain { place } if taken.iter().any(|(other, _)| *other == place))
                })
                .cloned(),
        );
        reads.push(rewritten);
        reads.extend(writes);
        Some(Rewrite {
            instructions: reads,
            end: at + 1,
        })
    }

    /// `change(items[i])`, a call of a function whose `mut` parameter takes
    /// the object or list an element loan selects: the function gets the box the
    /// list keeps, and hands it back as it is (see `box_keepers`). The call
    /// names the list nowhere else, and no argument could reach it through a
    /// callable.
    fn changed_element(&mut self, instructions: &[Instruction], index: usize) -> Option<Rewrite> {
        let Instruction::Retain { place: loan } = &instructions[index] else {
            return None;
        };
        let call = instructions.get(index + 1)?;
        let Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee: CallTarget::Name(function),
                    args,
                    ..
                },
        } = call
        else {
            return None;
        };
        if self.elements.get(loan.as_str()) != Some(&true)
            || matches!(
                instructions.get(index + 2),
                Some(Instruction::BeginReturnedLoan { .. })
            )
        {
            return None;
        }
        let callee = self.program.functions.get(function.as_str())?;
        let source = self.selected_list(loan)?;
        let ty = self.program.root_type(self.function, loan)?;
        if self.program.inline_class(&ty).is_none() && !is_list(&ty) {
            return None;
        }
        let position = args
            .iter()
            .position(|arg| matches!(&arg.value, Operand::Place(place) if place == loan))?;
        let away = |place: &str| {
            root(place) != loan && root(place) != root(&source) && !self.views.contains(root(place))
        };
        let others_away = args.iter().enumerate().all(|(other, arg)| {
            other == position
                || (arg.writeback_place.as_deref().is_none_or(away)
                    && match &arg.value {
                        // A view of an element of another list borrows it.
                        Operand::Place(place)
                            if self.elements.get(place.as_str()) == Some(&false) =>
                        {
                            place != loan
                                && self
                                    .selected_list(place)
                                    .is_some_and(|other| root(&other) != root(&source))
                        }
                        Operand::Place(place) | Operand::MovePlace(place) => away(place),
                        Operand::Function { .. } => false,
                        _ => true,
                    })
        });
        let parameter = callee.params.get(position)?;
        if args.len() != callee.params.len()
            || args[position].writeback_place.as_ref() != Some(loan)
            || parameter.passing != MirReceiverKind::BorrowMut
            || parameter.ty != ty
            || !callee
                .params
                .iter()
                .all(|param| cannot_be_callable(&param.ty))
            || !self
                .keepers
                .contains(&(callee.name.clone(), parameter.name.clone()))
            || !away(target)
            || !others_away
        {
            return None;
        }
        let loan = loan.clone();
        let temp = self.temporary(ty);
        let mut call = call.clone();
        if let Instruction::Assign {
            value: Rvalue::Call { args, .. },
            ..
        } = &mut call
        {
            args[position].value = Operand::Place(temp.clone());
            args[position].writeback_place = Some(temp.clone());
        }
        Some(Rewrite {
            instructions: vec![
                Instruction::Lend {
                    place: loan.clone(),
                    temp: temp.clone(),
                    mutable: true,
                },
                call,
                Instruction::EndLend {
                    place: loan,
                    temp,
                    mutable: true,
                },
            ],
            end: index + 2,
        })
    }

    /// The place `place` names once each `view mut` it starts at is replaced
    /// by what it borrows.
    fn borrowed_place(&self, place: &str) -> Option<String> {
        let mut place = place.to_string();
        // A view's source began before it, so the walk ends.
        for _ in 0..=self.viewed.len() {
            let start = root(&place);
            let Some(source) = self.viewed.get(start) else {
                return Some(place);
            };
            place = format!("{}{}", (*source)?, &place[start.len()..]);
        }
        None
    }

    /// An operation on a collection inside an element a loan selects, on a
    /// whole collection a loan that may change it selects, such as the row of
    /// `for row in mut rows`, or on an `Array` in a field of a local object,
    /// which the operation would take a copy of. A `view mut` of such a place
    /// stands for the place: it is the only way to it while it lives.
    fn held_operation(&mut self, instructions: &[Instruction], index: usize) -> Option<Rewrite> {
        let operation = operation(&instructions[index])?;
        let place = self.borrowed_place(operation.receiver)?;
        let place = place.as_str();
        let ty = self.type_of(place)?;
        // A row of a list of lists that is only read has forms of its own; an
        // `Array` in a list or a dictionary has none.
        let selected = self.fields.contains(place)
            || match self.elements.get(place) {
                Some(mutable) => *mutable || is_array(&ty),
                None => false,
            };
        if place.contains('[')
            || !(place.contains('.') || selected)
            || !operation.leaves_place(operation.receiver)
            || !operation.leaves_place(place)
        {
            return None;
        }
        let mutable = match self.elements.get(root(place)) {
            Some(mutable) => is_collection(&ty).then_some(*mutable)?,
            None => {
                let held = is_array(&ty) && place.contains('.');
                (held && !self.views.contains(root(place))).then_some(true)?
            }
        };
        let writes = match operation.op {
            op if only_reads(op) => false,
            op if mutable && replaces_elements(op) => true,
            _ => return None,
        };
        let temp = self.temporary(ty);
        let mut call = instructions[index].clone();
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
        } = &mut call
        {
            *receiver = Some(Operand::Place(temp.clone()));
            if receiver_place.is_some() {
                *receiver_place = Some(temp.clone());
            }
        }
        let place = place.to_string();
        Some(Rewrite {
            instructions: vec![
                Instruction::Lend {
                    place: place.clone(),
                    temp: temp.clone(),
                    mutable: writes,
                },
                call,
                Instruction::EndLend {
                    place,
                    temp,
                    mutable: writes,
                },
            ],
            end: index + 1,
        })
    }
}

/// Reads the words at `place`, which a loan selects, into `temp`.
fn read_words(temp: &str, place: &str) -> Instruction {
    if place.contains('.') {
        Instruction::Assign {
            target: temp.to_string(),
            value: Rvalue::Use(Operand::Place(place.to_string())),
        }
    } else {
        Instruction::ReadLoan {
            target: temp.to_string(),
            loan: place.to_string(),
        }
    }
}

/// Stores the words `temp` holds at `place`, which a loan selects.
fn write_words(place: &str, temp: &str) -> Instruction {
    Instruction::WriteLoan {
        loan: place.to_string(),
        value: Rvalue::Use(Operand::Place(temp.to_string())),
    }
}

/// Whether `local` is a temporary [`borrow_nested_reads`] made.
pub(super) fn is_held_temp(local: &str) -> bool {
    local.starts_with(TEMPORARY_PREFIX)
}

/// Makes `instruction`, which reads the object `local`, read the one the
/// loan `loan` selects.
fn rename_parent(instruction: &mut Instruction, local: &str, loan: &str) {
    let rename = |place: &mut String| {
        if root(place) == local {
            *place = format!("{loan}{}", &place[local.len()..]);
        }
    };
    match instruction {
        Instruction::Lend { place, .. } | Instruction::EndLend { place, .. } => rename(place),
        Instruction::Reborrow { parent, .. } => rename(parent),
        _ => {}
    }
}

/// Whether `instruction` may run while an element of the list at `source` is
/// borrowed: it calls no function, moves nothing, and names no place that
/// overlaps the list.
pub(super) fn leaves_alone(instruction: &Instruction, source: &str) -> bool {
    let quiet = match instruction {
        Instruction::SourceLocation { .. }
        | Instruction::SourceName { .. }
        | Instruction::IndexInRange { .. }
        | Instruction::Lend { .. }
        | Instruction::EndLend { .. }
        | Instruction::Release { .. }
        | Instruction::Retain { .. } => true,
        Instruction::BeginElementLoan { mutable, .. }
        | Instruction::Reborrow { mutable, .. }
        | Instruction::ReborrowElement { mutable, .. } => !mutable,
        Instruction::ReadLoan { .. } | Instruction::EndLoan { .. } => true,
        Instruction::Assign { value, .. } => match value {
            Rvalue::Use(_)
            | Rvalue::Unary { .. }
            | Rvalue::Binary { .. }
            | Rvalue::Member { .. } => true,
            Rvalue::Call { .. } => {
                operation(instruction).is_some_and(|operation| only_reads(operation.op))
            }
            _ => false,
        },
        _ => false,
    };
    quiet
        && names_of(instruction)
            .into_iter()
            .all(|name| !name.contains('[') && !mir_place_paths_overlap(name, source))
}

#[cfg(test)]
#[path = "native_codegen_nested_reads_tests.rs"]
pub(super) mod tests;
