//! Reads the parts of a list's element where the element lies.
//!
//! `jobs[i].name.len()` begins a loan of the field `name` of an element, and
//! `data.pairs[1][i]` reads the list `data.pairs[1]` into a temporary to read
//! one element of it. Written with a view of the element, `view job =
//! jobs[i]` and then `job.name.len()`, the same reads find the element once
//! and its parts in place. This pass, which runs on native code's copy of the
//! module, gives the first two the form of the third:
//!
//! - A loan of a `str` or a collection inside an element becomes a loan of
//!   the element and a place, or a reborrow, inside it.
//! - A collection read from an element and released in the same block becomes
//!   a loan of the element with a view local (see `view_locals`).
//!
//! - An object read from an entry of a dictionary for one number in it
//!   becomes a loan of the entry.
//!
//! A list of lists of numbers stays as it is: generated code has forms of its
//! own for those.

use std::collections::{HashMap, HashSet};

use super::inline_lends::Program;
use super::nested_reads::{is_collection, names_of, only_reads, operation, root};
use super::view_locals::VIEW;
use super::*;
use crate::mir::{terminator_place_mentions, MirLocalType};

/// The start of the names of the loans this pass begins.
const ELEMENT: &str = "%opened";

pub(super) fn open_elements(module: &mut MirModule) {
    if module.ownership != crate::mir::MirOwnership::Explicit {
        return;
    }
    let opened = {
        let program = Program::of(module);
        module
            .functions
            .iter()
            .chain(module.top_level.iter())
            .map(|function| {
                let mut opener = Opener::new(&program, function);
                let blocks = opener.blocks();
                (!opener.locals.is_empty()).then_some((blocks, opener.locals))
            })
            .collect::<Vec<_>>()
    };
    for (function, opened) in module
        .functions
        .iter_mut()
        .chain(module.top_level.as_mut())
        .zip(opened)
    {
        if let Some((blocks, locals)) = opened {
            function.blocks = blocks;
            function.local_types.extend(locals);
            function
                .local_types
                .sort_by(|left, right| left.name.cmp(&right.name));
        }
    }
}

/// How the uses of a loan of a part of an element reach it now.
enum Part {
    /// By the place in the element.
    Place(String),
    /// By the loan, a reborrow of the element's.
    Reborrow(String),
}

struct Opener<'p, 'm, 'f> {
    program: &'p Program<'m>,
    function: &'f MirFunction,
    mentions: HashMap<&'f str, usize>,
    /// The locals a closure captures, and the loans of the function.
    captured: HashSet<&'f str>,
    loans: HashSet<&'f str>,
    /// The loans of a part of an element, by name.
    parts: HashMap<String, Part>,
    locals: Vec<MirLocalType>,
}

impl<'p, 'm, 'f> Opener<'p, 'm, 'f> {
    fn new(program: &'p Program<'m>, function: &'f MirFunction) -> Self {
        let mut mentions = HashMap::new();
        let mut captured = HashSet::new();
        let mut loans = HashSet::new();
        for block in &function.blocks {
            for instruction in &block.instructions {
                let roots = names_of(instruction)
                    .into_iter()
                    .map(root)
                    .collect::<HashSet<_>>();
                for name in &roots {
                    *mentions.entry(*name).or_insert(0) += 1;
                }
                match instruction {
                    Instruction::Assign {
                        value: Rvalue::Closure { .. },
                        ..
                    } => captured.extend(roots),
                    Instruction::BeginLoan { loan, .. }
                    | Instruction::BeginElementLoan { loan, .. }
                    | Instruction::BeginReturnedLoan { loan, .. }
                    | Instruction::Reborrow { loan, .. }
                    | Instruction::ReborrowElement { loan, .. } => {
                        loans.insert(loan.as_str());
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
            function,
            mentions,
            captured,
            loans,
            parts: HashMap::new(),
            locals: Vec::new(),
        }
    }

    fn blocks(&mut self) -> Vec<BasicBlock> {
        let function = self.function;
        let mut blocks = function.blocks.clone();
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            self.find_part(instruction);
        }
        for block in &mut blocks {
            let instructions = std::mem::take(&mut block.instructions);
            for instruction in instructions {
                self.open_part(instruction, &mut block.instructions);
            }
            self.open_collections(&mut block.instructions);
            self.open_entries(&mut block.instructions);
        }
        blocks
    }

    fn type_of(&self, place: &str) -> Option<Type> {
        let (root, path) = place.split_once('.').unwrap_or((place, ""));
        let ty = self
            .locals
            .iter()
            .find(|local| local.name == root)
            .map(|local| local.ty.clone())
            .or_else(|| self.program.root_type(self.function, root))?;
        self.part_type(ty, path)
    }

    /// The type of the place `path` in an object of the type `ty`.
    fn part_type(&self, mut ty: Type, path: &str) -> Option<Type> {
        for field in path.split('.').filter(|field| !field.is_empty()) {
            ty = self.program.inline_class_field(&ty, field)?;
        }
        Some(ty)
    }

    /// A new local named `prefix` and a number.
    fn local(&mut self, prefix: &str, ty: Type) -> String {
        let name = format!("{prefix}{}", self.locals.len());
        self.locals.push(MirLocalType {
            name: name.clone(),
            ty,
        });
        name
    }

    /// Notes `instruction` when it begins a loan of a part of an element
    /// that this pass opens.
    fn find_part(&mut self, instruction: &Instruction) {
        let (loan, list, projection) = match instruction {
            Instruction::BeginElementLoan {
                loan,
                source,
                projection,
                mutable: false,
                ..
            } => (loan, source, projection),
            Instruction::ReborrowElement {
                loan,
                parent,
                projection,
                mutable: false,
                ..
            } => (loan, parent, projection),
            _ => return,
        };
        if projection.is_empty() || self.parts.contains_key(loan) {
            return;
        }
        let Some(element) = self.type_of(list).as_ref().and_then(element_type) else {
            return;
        };
        let Some(part) = self.part_type(element.clone(), projection) else {
            return;
        };
        let is_text = part == Type::named("str");
        if !is_text && !is_collection(&part) || !self.reads_part(loan, is_text) {
            return;
        }
        let whole = self.local(ELEMENT, element);
        self.parts.insert(
            loan.clone(),
            if is_text {
                Part::Place(whole)
            } else {
                Part::Reborrow(whole)
            },
        );
    }

    /// Whether every use of `loan` can reach a part of a loan of the
    /// element: an operation that reads a text, or a loan of an element of a
    /// collection. The loan begins once.
    fn reads_part(&self, loan: &str, is_text: bool) -> bool {
        let mut begun = 0;
        for block in &self.function.blocks {
            if terminator_place_mentions(&block.terminator)
                .into_iter()
                .any(|name| root(name) == loan)
            {
                return false;
            }
            for instruction in &block.instructions {
                if let Instruction::BeginLoan { loan: begins, .. }
                | Instruction::BeginElementLoan { loan: begins, .. }
                | Instruction::BeginReturnedLoan { loan: begins, .. }
                | Instruction::Reborrow { loan: begins, .. }
                | Instruction::ReborrowElement { loan: begins, .. } = instruction
                {
                    begun += usize::from(begins == loan);
                }
                if !names_of(instruction)
                    .into_iter()
                    .any(|name| root(name) == loan)
                {
                    continue;
                }
                let reads = match instruction {
                    Instruction::ReborrowElement { .. } => !is_text,
                    Instruction::EndLoan { .. } => true,
                    Instruction::Assign {
                        value: Rvalue::Binary { .. },
                        ..
                    } => is_text,
                    instruction => {
                        is_text
                            && operation(instruction).is_some_and(|read| {
                                read.receiver == loan
                                    && matches!(read.op, RuntimeOp::Str(_))
                                    && read.stays_away_from(loan)
                            })
                    }
                };
                if !reads {
                    return false;
                }
            }
        }
        begun == 1
    }

    /// Adds `instruction` to `rewritten`, on the element where it begins,
    /// uses, or ends the loan of a part of one.
    fn open_part(&self, mut instruction: Instruction, rewritten: &mut Vec<Instruction>) {
        match &mut instruction {
            Instruction::BeginElementLoan {
                loan, projection, ..
            }
            | Instruction::ReborrowElement {
                loan, projection, ..
            } => {
                let Some(part) = self.parts.get(loan) else {
                    rewritten.push(instruction);
                    return;
                };
                let projection = std::mem::take(projection);
                match part {
                    Part::Place(whole) => {
                        loan.clone_from(whole);
                        rewritten.push(instruction);
                    }
                    Part::Reborrow(whole) => {
                        let loan = std::mem::replace(loan, whole.clone());
                        rewritten.push(instruction);
                        rewritten.push(Instruction::Reborrow {
                            loan,
                            parent: whole.clone(),
                            projection,
                            mutable: false,
                        });
                    }
                }
            }
            Instruction::EndLoan { loan } => match self.parts.get(loan) {
                Some(Part::Place(whole)) => {
                    loan.clone_from(whole);
                    rewritten.push(instruction);
                }
                Some(Part::Reborrow(whole)) => {
                    let whole = whole.clone();
                    rewritten.push(instruction);
                    rewritten.push(Instruction::EndLoan { loan: whole });
                }
                None => rewritten.push(instruction),
            },
            _ => {
                let renamed = names_of(&instruction)
                    .into_iter()
                    .filter_map(|name| match self.parts.get(root(name))? {
                        Part::Place(whole) => {
                            Some((root(name).to_string(), self.part_place(root(name), whole)?))
                        }
                        Part::Reborrow(_) => None,
                    })
                    .collect::<HashMap<_, _>>();
                if !renamed.is_empty() {
                    peeled_loops::rename_instruction(&mut instruction, &renamed);
                }
                rewritten.push(instruction);
            }
        }
    }

    /// The place in the element `whole` that `loan` lent.
    fn part_place(&self, loan: &str, whole: &str) -> Option<String> {
        self.function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                Instruction::BeginElementLoan {
                    loan: begins,
                    projection,
                    ..
                }
                | Instruction::ReborrowElement {
                    loan: begins,
                    projection,
                    ..
                } if begins == loan => Some(format!("{whole}.{projection}")),
                _ => None,
            })
    }

    /// Views each collection that one of `instructions` reads from an
    /// element of a list and a later one releases.
    fn open_collections(&mut self, instructions: &mut Vec<Instruction>) {
        let mut index = 0;
        while index < instructions.len() {
            if let Some((start, read, end, begin)) = self.collection(instructions, index) {
                let (loan, ty) = begin;
                let held = operation(&instructions[read])
                    .map(|read| read.target().to_string())
                    .unwrap_or_default();
                self.locals.push(MirLocalType {
                    name: loan_name(&loan).to_string(),
                    ty: ty.clone(),
                });
                let view = self.local(&format!("{VIEW}_element"), ty);
                let renamed = HashMap::from([(held, view.clone())]);
                for instruction in &mut instructions[read + 1..end] {
                    peeled_loops::rename_instruction(instruction, &renamed);
                }
                let loan_ends = Instruction::EndLoan {
                    loan: loan_name(&loan).to_string(),
                };
                instructions.splice(
                    end..=end,
                    [
                        Instruction::Release {
                            place: view.clone(),
                        },
                        loan_ends,
                    ],
                );
                let reads = Instruction::ReadLoan {
                    target: view,
                    loan: loan_name(&loan).to_string(),
                };
                let after = if start == read { read } else { read + 1 };
                instructions.splice(start..=after, [loan, reads]);
            }
            index += 1;
        }
    }

    /// Reads the number that one of `instructions` takes from a copy of the
    /// object in a dictionary's entry in the entry.
    fn open_entries(&mut self, instructions: &mut Vec<Instruction>) {
        let mut index = 0;
        while index < instructions.len() {
            if let Some((end, ty, opened)) = self.entry(instructions, index) {
                self.local(ELEMENT, ty);
                instructions.splice(index..end, opened);
            }
            index += 1;
        }
    }

    /// `object = dict[key]`, `number = object.field`, and the release of
    /// `object` at `index`, the first maybe on a lend: where they end, the
    /// object's type, and the same read through a loan.
    fn entry(
        &self,
        instructions: &[Instruction],
        index: usize,
    ) -> Option<(usize, Type, Vec<Instruction>)> {
        let (source, at, next) = match &instructions[index] {
            Instruction::Lend { place, temp, .. } => {
                let ended = matches!(
                    instructions.get(index + 2),
                    Some(Instruction::EndLend { temp: ended, .. }) if ended == temp
                );
                let read = operation(instructions.get(index + 1)?)?;
                if !ended || read.receiver != temp {
                    return None;
                }
                (place.clone(), index + 1, index + 3)
            }
            instruction => (
                operation(instruction)?.receiver.to_string(),
                index,
                index + 1,
            ),
        };
        let read = operation(&instructions[at])?;
        let held = read.target();
        let (selector, span) = read.selected_entry()?;
        let Type::Named(name, _) = self.type_of(&source)? else {
            return None;
        };
        if name != "dict"
            || source.contains('[')
            || self.loans.contains(root(&source))
            || self.captured.contains(root(&source))
            || !read.stays_away_from(&source)
            || self.mentions.get(held) != Some(&3)
        {
            return None;
        }
        let ty = self.type_of(&source).as_ref().and_then(element_type)?;
        self.program.inline_class(&ty)?;
        // The release of a key made for the read may stand between.
        let mut kept = Vec::new();
        let mut next = next;
        while let Some(Instruction::Release { place }) = instructions.get(next) {
            if root(place) == held || root(place) == root(&source) {
                return None;
            }
            kept.push(instructions[next].clone());
            next += 1;
        }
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
        let released = matches!(
            instructions.get(next + 1),
            Some(Instruction::Release { place }) if place == held
        );
        if object != held
            || !released
            || target.contains('.')
            || !is_number(&self.program.inline_class_field(&ty, field)?)
        {
            return None;
        }
        let loan = format!("{ELEMENT}{}", self.locals.len());
        let mut opened = vec![
            Instruction::BeginElementLoan {
                loan: loan.clone(),
                source,
                selector,
                projection: String::new(),
                mutable: false,
                span,
                checked: true,
                proved: false,
            },
            Instruction::Assign {
                target: target.clone(),
                value: Rvalue::Use(Operand::Place(format!("{loan}.{field}"))),
            },
            Instruction::EndLoan { loan },
        ];
        opened.extend(kept);
        Some((next + 2, ty, opened))
    }

    /// The read of a collection from an element at `index`: where it starts
    /// and stands, where the collection is released, and the loan to begin.
    #[allow(clippy::type_complexity)]
    fn collection(
        &self,
        instructions: &[Instruction],
        index: usize,
    ) -> Option<(usize, usize, usize, (Instruction, Type))> {
        let (source, at) = match &instructions[index] {
            Instruction::Lend { place, temp, .. } => {
                let ended = matches!(
                    instructions.get(index + 2),
                    Some(Instruction::EndLend { temp: ended, .. }) if ended == temp
                );
                let read = operation(instructions.get(index + 1)?)?;
                if !ended || read.receiver != temp {
                    return None;
                }
                (place.clone(), index + 1)
            }
            instruction => (operation(instruction)?.receiver.to_string(), index),
        };
        let read = operation(&instructions[at])?;
        let held = read.target();
        let (selector, span, checked) = read.selected()?;
        let list = root(&source);
        if source.contains('[')
            || held.contains('.')
            || self.loans.contains(list)
            || self.captured.contains(list)
            || !read.stays_away_from(&source)
        {
            return None;
        }
        let ty = self.type_of(&source).as_ref().and_then(list_element)?;
        if !is_collection(&ty) || list_element(&ty).is_some_and(|element| is_number(&element)) {
            return None;
        }
        let mut named = 1;
        for (position, instruction) in instructions.iter().enumerate().skip(at + 1) {
            let names = names_of(instruction);
            let names_held = names.iter().any(|name| root(name) == held);
            // The end of the lend the read stood in names the list.
            let ends_lend = position == at + 1 && at != index;
            if !names_held {
                let names_list = names.iter().any(|name| root(name) == list);
                if names_list
                    && !ends_lend
                    && !operation(instruction).is_some_and(|read| only_reads(read.op))
                {
                    return None;
                }
                continue;
            }
            named += 1;
            match instruction {
                Instruction::Release { place } if place == held => {
                    let loan = format!("{ELEMENT}{}", self.locals.len());
                    let begin = Instruction::BeginElementLoan {
                        loan,
                        source,
                        selector,
                        projection: String::new(),
                        mutable: false,
                        span,
                        checked,
                        proved: false,
                    };
                    return (named > 2 && self.mentions.get(held) == Some(&named)).then_some((
                        index,
                        at,
                        position,
                        (begin, ty),
                    ));
                }
                Instruction::IndexInRange { list, index }
                    if list == held && root(index) != held => {}
                instruction => {
                    let read = operation(instruction)?;
                    if read.receiver != held || !only_reads(read.op) || !read.stays_away_from(held)
                    {
                        return None;
                    }
                }
            }
        }
        None
    }
}

fn loan_name(begin: &Instruction) -> &str {
    match begin {
        Instruction::BeginElementLoan { loan, .. } => loan,
        _ => "",
    }
}

fn list_element(ty: &Type) -> Option<Type> {
    match ty {
        Type::Named(name, args) if name == "list" => args.first().cloned(),
        _ => None,
    }
}

/// The type of the elements of a list, or of the values of a dictionary.
fn element_type(ty: &Type) -> Option<Type> {
    match ty {
        Type::Named(name, args) if name == "list" || name == "dict" => args.last().cloned(),
        _ => None,
    }
}

/// Whether a list keeps values of the type `ty` as plain words.
fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if args.is_empty()
        && (name == "bool" || name.starts_with("int") || name.starts_with("uint") || name.starts_with("float")))
}

#[cfg(test)]
#[path = "native_codegen_opened_elements_tests.rs"]
mod tests;
