//! Shared loans of plain values.
//!
//! `view top = values[best]` lends an element, and generic code has to write
//! it that way, since a `T` may be a type that `values[best]` cannot copy. When
//! the element is a number, a boolean, or a small record of them, nothing can
//! change it while the loan lives, so the loan reads the same value for its
//! whole life. Generated code that followed the loan would walk to the element
//! again for each use, and could not pass it to a function as a number.
//!
//! [`read_plain_loans`] reads such an element once, where the loan begins, into
//! a local with the loan's name. The check of the index stays there, so a trap
//! happens where it did.
//!
//! It runs on validated MIR: the validator still sees the loan.

use std::collections::{HashMap, HashSet};

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions, MirLocalType};

/// The start of the names of the loans that only read an element.
const LOAN_PREFIX: &str = "%read";

/// The most numbers a loan is replaced by a copy of.
const MAX_LEAVES: usize = 8;

pub(super) fn read_plain_loans(module: &mut MirModule) {
    let mut classes = module
        .classes
        .iter()
        .filter(|class| class.copy && class.c_layout.is_none() && class.type_params.is_empty())
        .map(|class| (class.name.clone(), class.clone()))
        .collect::<HashMap<_, _>>();
    word_enums::register(module, &mut classes);
    for function in module.functions.iter_mut().chain(module.top_level.as_mut()) {
        let loans = plain_loans(function, &classes);
        if !loans.is_empty() {
            rewrite(function, &loans);
        }
    }
}

/// How many numbers and booleans a `ty` value is made of, when it is made of
/// nothing else. A union counts its tag.
fn leaves(ty: &Type, classes: &HashMap<String, MirClass>) -> Option<usize> {
    let sum = |types: Vec<&Type>| {
        types
            .into_iter()
            .try_fold(0, |sum, ty| Some(sum + leaves(ty, classes)?))
    };
    match ty {
        Type::Unit => Some(0),
        Type::Named(name, args) => {
            if args.is_empty() && ScalarKind::of_name(name).is_some() {
                return Some(1);
            }
            let class = classes
                .get(name)
                .filter(|_| args.is_empty())
                .or_else(|| word_enums::record(ty, classes))?;
            sum(class.fields.iter().map(|field| &field.ty).collect())
        }
        Type::Tuple(elements) => sum(elements.iter().collect()),
        // The members of a union in words are numbers.
        Type::Union(union) => union
            .members
            .iter()
            .all(|member| {
                *member == Type::Unit
                    || matches!(member, Type::Named(name, args)
                        if args.is_empty() && ScalarKind::of_name(name).is_some())
            })
            .then_some(1 + union.members.len()),
        _ => None,
    }
    .filter(|leaves| *leaves <= MAX_LEAVES)
}

fn root(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap_or(place)
}

/// The shared element loans of `function` that lend a plain value and are
/// only read.
fn plain_loans(function: &MirFunction, classes: &HashMap<String, MirClass>) -> HashSet<String> {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let types = function
        .local_types
        .iter()
        .map(|local| (local.name.as_str(), &local.ty))
        .collect::<HashMap<_, _>>();
    let mut loans = instructions()
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan {
                loan,
                mutable: false,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                mutable: false,
                ..
            } => Some(loan.as_str()),
            _ => None,
        })
        .filter(|loan| {
            types
                .get(loan)
                .is_some_and(|ty| leaves(ty, classes).is_some())
        })
        .collect::<HashSet<_>>();
    if loans.is_empty() {
        return HashSet::new();
    }
    for instruction in instructions() {
        let mut others = Vec::new();
        match instruction {
            Instruction::ReadLoan { target, .. } => others.push(target.as_str()),
            Instruction::EndLoan { .. } | Instruction::SourceName { .. } => {}
            Instruction::BeginElementLoan {
                loan,
                source,
                mutable,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                parent: source,
                mutable,
                ..
            } => {
                others.push(source);
                if *mutable {
                    others.push(loan);
                }
            }
            Instruction::Eval { .. } => {}
            Instruction::Assign { target, value } => {
                others.push(target);
                if let Rvalue::Call { args, .. } = value {
                    others.extend(args.iter().filter_map(|arg| arg.writeback_place.as_deref()));
                }
            }
            Instruction::BeginLoan { loan, .. }
            | Instruction::BeginReturnedLoan { loan, .. }
            | Instruction::Reborrow { loan, .. } => {
                others.push(loan);
                instruction_place_mentions(instruction, &mut others);
            }
            _ => instruction_place_mentions(instruction, &mut others),
        }
        for place in others {
            loans.remove(root(place));
        }
    }
    for block in &function.blocks {
        // A returned view names its loan where the function returns.
        // A match on an enum in words reads them.
        if let Terminator::ForRange { .. } = &block.terminator {
            for place in terminator_place_mentions(&block.terminator) {
                loans.remove(root(place));
            }
        }
    }
    loans.into_iter().map(str::to_string).collect()
}

fn rewrite(function: &mut MirFunction, loans: &HashSet<String>) {
    let mut locals = Vec::new();
    for block in &mut function.blocks {
        let instructions = std::mem::take(&mut block.instructions);
        block.instructions.reserve(instructions.len());
        for mut instruction in instructions {
            match &mut instruction {
                Instruction::BeginElementLoan { loan, .. }
                | Instruction::ReborrowElement { loan, .. }
                    if loans.contains(loan) =>
                {
                    let value = loan.clone();
                    let read = format!("{LOAN_PREFIX}{}", locals.len());
                    *loan = read.clone();
                    locals.push((read.clone(), value.clone()));
                    block.instructions.extend([
                        instruction,
                        Instruction::ReadLoan {
                            target: value,
                            loan: read.clone(),
                        },
                        Instruction::EndLoan { loan: read },
                    ]);
                }
                Instruction::ReadLoan { target, loan } if loans.contains(root(loan)) => {
                    block.instructions.push(Instruction::Assign {
                        target: std::mem::take(target),
                        value: Rvalue::Use(Operand::Place(std::mem::take(loan))),
                    });
                }
                Instruction::EndLoan { loan } if loans.contains(loan) => {}
                _ => block.instructions.push(instruction),
            }
        }
    }
    let types = function
        .local_types
        .iter()
        .map(|local| (local.name.clone(), local.ty.clone()))
        .collect::<HashMap<_, _>>();
    function
        .local_types
        .extend(locals.into_iter().map(|(name, value)| MirLocalType {
            ty: types[&value].clone(),
            name,
        }));
    function
        .local_types
        .sort_by(|left, right| left.name.cmp(&right.name));
}

#[cfg(test)]
#[path = "native_codegen_value_loans_tests.rs"]
mod tests;
