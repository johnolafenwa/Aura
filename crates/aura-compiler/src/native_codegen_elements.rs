//! Finds the list element reads native code lends instead of copying.
//!
//! `xs[i]` on a list of handles reads the element into a local that holds
//! a box. Native code used to copy the element into a new box. A local
//! assigned once from such a read, and otherwise only read, holds the box
//! the list keeps the element in instead (see `aura_direct_vec_lend`), with
//! a flag that says the local does not own it, so its release releases
//! nothing. `str` elements keep the copying read, which their list view
//! makes cheap.
//!
//! The box lives as long as the list keeps it. A callee reaches a local
//! list or a parameter only when it is passed in, so only an instruction
//! that names the list can change, free, copy, or share it. Before each
//! such instruction that does more than read the list, a lent local that
//! is still to be read copies the element into a box of its own, so the
//! list's box is reached only while the list is unchanged (see
//! `native_element_boxes.rs` in the runtime). A mutable loan of the list
//! names it when it begins, so a lent local still to be read copies its
//! element there, and nothing reads the list while the loan lives. A list
//! that a closure or a task can reach is never lent from.
//!
//! A list read out of a field, such as `self.asks[level][head]`, is the
//! temporary a `Lend` of the field fills, and its `EndLend` puts the same
//! list back. When the temporary is only read, the element stays lent past
//! the `EndLend`, and from then on the instructions that may change the
//! field or free the root it lies in end the loan instead.

use std::collections::{HashMap, HashSet};

use crate::mir::ownership::{instruction_accesses, instruction_accesses_with, Access};
use crate::mir::{
    instruction_place_mentions, terminator_place_mentions, BasicBlock, CallTarget, Instruction,
    MirFunction, Operand, Rvalue, Terminator,
};
use crate::runtime_ops::{DictOp, ListOp, RuntimeOp, SetOp};

/// The loan reads of `function` whose value is only called: each maps the
/// temporary it fills to the loan it reads. The temporary is filled by one
/// `ReadLoan`, named as the callee of the call that follows it in the same
/// block, released right after that call, and named nowhere else. Only
/// simple, non-trapping computations of arguments may stand between the read
/// and the call. Native code calls such a callee through its loan.
pub(super) fn called_loan_reads(function: &MirFunction) -> HashMap<String, String> {
    let mut mentions = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let mut places = Vec::new();
            instruction_place_mentions(instruction, &mut places);
            for place in places {
                *mentions.entry(root(place)).or_default() += 1;
            }
        }
        for place in terminator_place_mentions(&block.terminator) {
            *mentions.entry(root(place)).or_default() += 1;
        }
    }
    let mut loan_sources = HashMap::<&str, &str>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            match instruction {
                Instruction::BeginLoan { loan, source, .. }
                | Instruction::BeginElementLoan { loan, source, .. } => {
                    loan_sources.insert(loan.as_str(), root(source));
                }
                Instruction::Reborrow { loan, parent, .. }
                | Instruction::ReborrowElement { loan, parent, .. } => {
                    loan_sources.insert(loan.as_str(), root(parent));
                }
                _ => {}
            }
        }
    }
    fn resolve_loan_root<'a>(
        loan_sources: &HashMap<&'a str, &'a str>,
        mut current: &'a str,
    ) -> &'a str {
        for _ in 0..loan_sources.len() {
            let Some(next) = loan_sources.get(current).copied() else {
                break;
            };
            if next == current {
                break;
            }
            current = next;
        }
        current
    }
    let mut reads = HashMap::new();
    for block in &function.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let Instruction::ReadLoan { target, loan } = instruction else {
                continue;
            };
            if target.contains('.') || loan.contains('.') {
                continue;
            }
            let loan_root = resolve_loan_root(&loan_sources, loan.as_str());
            let mut rest = block.instructions[index + 1..].iter();
            let independent = |operand: &Operand| {
                !matches!(
                    operand,
                    Operand::Place(place) | Operand::MovePlace(place)
                        if root(place) == target || root(place) == loan || root(place) == loan_root
                )
            };
            let call = rest.find(|later| {
                let Instruction::Assign {
                    target: temp,
                    value,
                } = later
                else {
                    return true;
                };
                if !temp.starts_with("%t") || temp.contains('.') || temp == target || temp == loan {
                    return true;
                }
                match value {
                    Rvalue::Use(operand) => !independent(operand),
                    Rvalue::Binary {
                        op:
                            crate::ast::BinaryOp::BitAnd
                            | crate::ast::BinaryOp::BitOr
                            | crate::ast::BinaryOp::BitXor,
                        left,
                        right,
                        trap: crate::mir::ArithmeticTrap::None,
                        ..
                    } => {
                        !independent(left)
                            || !independent(right)
                            || !function.local_types.iter().any(|local| {
                                local.name == *temp
                                    && crate::integer::integer_type_bounds(&local.ty).is_some()
                            })
                    }
                    _ => true,
                }
            });
            let called = matches!(
                call,
                Some(Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Value(Operand::Place(callee)),
                        args,
                        ..
                    },
                    ..
                }) if callee == target
                    && args.iter().all(|arg| {
                        let aliases_arg = matches!(
                            &arg.value,
                            Operand::Place(place) | Operand::MovePlace(place)
                                if root(place) == target
                                    || root(place) == loan
                                    || root(place) == loan_root
                        );
                        let aliases_wb = arg.writeback_place.as_deref().is_some_and(|place| {
                            root(place) == target
                                || root(place) == loan
                                || root(place) == loan_root
                        });
                        !aliases_arg && !aliases_wb
                    })
            );
            let released = matches!(
                rest.next(),
                Some(Instruction::Release { place }) if place == target
            );
            // The read, the call, and the release.
            if called && released && mentions.get(target.as_str()) == Some(&3) {
                reads.insert(target.clone(), loan.clone());
            }
        }
    }
    reads
}

/// The lent element and payload reads of one function.
#[derive(Debug, Default)]
pub(super) struct LentElements {
    /// Each local that holds a lent element, with the list it reads.
    pub(super) lists: HashMap<String, String>,
    /// Each local that holds a lent payload, with the scrutinee it reads.
    /// See [`lent_payload_reads`].
    pub(super) payloads: HashMap<String, String>,
    /// The lent locals that copy their element, or take a reference to
    /// their payload, before the instruction at each block label and index.
    pub(super) promotions: HashMap<(String, usize), Vec<String>>,
    /// The locals of `lists` that shared loans read parts of. None of them
    /// is in `promotions`, so each holds the list's box, and nothing else,
    /// for as long as it is read.
    pub(super) viewed: HashSet<String>,
    /// Each lent list a `Lend` fills, with the place it lends.
    lent_places: HashMap<String, String>,
    /// Each loan, with the place it borrows.
    loans: HashMap<String, String>,
}

fn root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

/// The list a lendable element read reads: `List(Index)` or
/// `List(IndexUnchecked)` on a root local.
fn element_read_list(value: &Rvalue) -> Option<&str> {
    match value {
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::Index | ListOp::IndexUnchecked),
                    receiver: Some(Operand::Place(list)),
                    ..
                },
            ..
        } if !list.contains('.') => Some(list),
        _ => None,
    }
}

/// Whether `instruction` only reads `list`, which a lent element of it
/// outlives.
fn only_reads_list(instruction: &Instruction, list: &str) -> bool {
    match instruction {
        _ if releases_on_error_only(instruction, list) => true,
        Instruction::IndexInRange { list: read, index } => read == list && root(index) != list,
        Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::List(op),
                            receiver: Some(Operand::Place(receiver)),
                            ..
                        },
                    args,
                    ..
                },
        } => {
            receiver == list
                && root(target) != list
                && reads_list(*op)
                && args.iter().all(|arg| {
                    arg.writeback_place.is_none()
                        && !matches!(
                            &arg.value,
                            Operand::Place(place) | Operand::MovePlace(place) if root(place) == list
                        )
                })
        }
        _ => false,
    }
}

/// The temporaries of `temps` (see `classes::field_lend_temps`) that hold
/// a list their one operation only reads. Such a lend of a field of a lent
/// element needs no copy: the field's box stays where it is until the lend
/// ends.
pub(super) fn field_lends_only_read(
    function: &MirFunction,
    temps: &HashSet<String>,
) -> HashSet<String> {
    let mut read = HashSet::new();
    for block in &function.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let Instruction::Lend { temp, .. } = instruction else {
                continue;
            };
            let only_read = temps.contains(temp)
                && block.instructions[index + 1..]
                    .iter()
                    .take_while(|later| {
                        !matches!(later, Instruction::EndLend { temp: ended, .. } if ended == temp)
                    })
                    .all(|later| only_reads_list(later, temp));
            if only_read {
                read.insert(temp.clone());
            }
        }
    }
    read
}

/// The roots `instruction` names, as targets, operands, or places it reads.
fn mentioned_roots(instruction: &Instruction) -> HashSet<&str> {
    let mut mentions = Vec::new();
    instruction_place_mentions(instruction, &mut mentions);
    let mut roots = mentions.into_iter().map(root).collect::<HashSet<_>>();
    roots.extend(
        instruction_accesses(instruction)
            .into_iter()
            .map(|(place, _)| root(place)),
    );
    roots
}

/// Whether `instruction` is a `try` that names the local `name` only to
/// release it on its way out with an error. A `try` that goes on leaves the
/// local as it is, and one that leaves reads no lent local again: the
/// release of a lent local releases nothing.
fn releases_on_error_only(instruction: &Instruction, name: &str) -> bool {
    let (Instruction::Assign {
        value: Rvalue::Try {
            releases_on_error, ..
        },
        ..
    }
    | Instruction::WriteLoan {
        value: Rvalue::Try {
            releases_on_error, ..
        },
        ..
    }) = instruction
    else {
        return false;
    };
    let mut mentions = Vec::new();
    instruction_place_mentions(instruction, &mut mentions);
    let named = mentions.iter().filter(|place| root(place) == name).count();
    let released = releases_on_error
        .iter()
        .filter(|place| *place == name)
        .count();
    released > 0
        && named == released
        && instruction_accesses(instruction)
            .iter()
            .all(|(place, _)| root(place) != name)
}

/// Whether `instruction`, which names the lent local `temp`, only reads
/// it or its parts, or is its own release. `borrowed` are the operands its
/// callee borrows where they lie.
fn reads_lent(instruction: &Instruction, temp: &str, borrowed: &[&Operand]) -> bool {
    match instruction {
        _ if releases_on_error_only(instruction, temp) => true,
        Instruction::Release { place } => place == temp,
        // A copy of a part, which the consumer that follows owns.
        Instruction::Retain { place } => place != temp,
        // The part is copied into the temporary, which owns the copy.
        Instruction::Lend {
            place,
            mutable: false,
            ..
        }
        | Instruction::EndLend {
            place,
            mutable: false,
            ..
        } => place != temp,
        Instruction::Lend { .. }
        | Instruction::EndLend { .. }
        | Instruction::BeginLoan { .. }
        | Instruction::BeginElementLoan { .. }
        | Instruction::BeginReturnedLoan { .. }
        | Instruction::Reborrow { .. }
        | Instruction::ReborrowElement { .. }
        | Instruction::PushCleanup { .. }
        | Instruction::PopCleanup { .. }
        | Instruction::Assign {
            value: Rvalue::Closure { .. } | Rvalue::StartTask { .. },
            ..
        } => false,
        _ => {
            let receiver =
                read_receiver(instruction).or_else(|| borrowed_receiver(instruction, borrowed));
            let accesses = instruction_accesses_with(instruction, borrowed)
                .into_iter()
                .filter(|(place, _)| root(place) == temp)
                .collect::<Vec<_>>();
            // Consuming a part reads it out of the box: the consumer gets a
            // copy or a reference to the part, never the box.
            !accesses.is_empty()
                && accesses.iter().all(|(place, access)| match access {
                    Access::Read => true,
                    Access::Consume => *place != temp,
                    Access::Writeback => Some(*place) == receiver,
                    Access::Move | Access::TakePart | Access::Assign => false,
                })
        }
    }
}

/// Whether `instruction`, which names `local`, leaves the box `local`
/// holds with its keeper. `local` holds a boxed value of a Copy type, which
/// the MIR copies freely and never retains or releases, so only these uses
/// are known to take no reference to the box: a callee that borrows it, a
/// match on it or a read of a variant's payload, a comparison or other
/// binary operation, an operation on the queue or the task it is, and a
/// read of one of its parts.
fn reads_kept_copy(instruction: &Instruction, local: &str, borrowed: &[&Operand]) -> bool {
    if matches!(
        instruction,
        Instruction::Lend { .. } | Instruction::EndLend { .. }
    ) {
        return false;
    }
    let reads_whole = matches!(
        instruction,
        Instruction::Assign {
            value: Rvalue::VariantPayload { .. } | Rvalue::Binary { .. },
            ..
        }
    );
    let handle = handle_receiver(instruction);
    reads_lent(instruction, local, borrowed)
        && crate::mir::ownership::operand_roles(instruction)
            .into_iter()
            .all(|(operand, _)| match operand {
                Operand::Place(place) | Operand::MovePlace(place) if place == local => {
                    reads_whole
                        || borrowed
                            .iter()
                            .copied()
                            .chain(handle)
                            .any(|kept| std::ptr::eq(kept, operand))
                }
                _ => true,
            })
}

/// The queue or the task that `instruction` is an operation on, which the
/// operation reads where the local holds it.
fn handle_receiver(instruction: &Instruction) -> Option<&Operand> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::Queue(_) | RuntimeOp::Task(_),
                            receiver,
                            ..
                        },
                    ..
                },
            ..
        } => receiver.as_ref(),
        _ => None,
    }
}

/// Which of `function`'s parameters, followed by `self` for a method,
/// that `candidates` marks, each a boxed value of a Copy type, the
/// function only reads where the caller keeps it (see
/// [`reads_kept_copy`]). `borrowed` are the operands the callee of an
/// instruction borrows.
pub(super) fn kept_copy_params<'f>(
    function: &'f MirFunction,
    candidates: &[bool],
    borrowed: impl Fn(&'f Instruction) -> Vec<&'f Operand>,
) -> Vec<bool> {
    let assigned = assignments(function);
    let names = function
        .params
        .iter()
        .map(|param| param.name.as_str())
        .chain(function.receiver.map(|_| "self"))
        .collect::<Vec<_>>();
    let mut kept = names
        .iter()
        .zip(candidates)
        .map(|(name, candidate)| *candidate && !assigned.contains_key(name))
        .collect::<Vec<_>>();
    kept.resize(names.len(), false);
    for block in &function.blocks {
        for instruction in &block.instructions {
            let roots = mentioned_roots(instruction);
            let borrowed = borrowed(instruction);
            for (name, kept) in names.iter().zip(&mut kept) {
                if *kept && roots.contains(name) && !reads_kept_copy(instruction, name, &borrowed) {
                    *kept = false;
                }
            }
        }
        let match_scrutinee = match &block.terminator {
            Terminator::Match {
                scrutinee: Operand::Place(place),
                ..
            } => Some(place.as_str()),
            _ => None,
        };
        for place in terminator_place_mentions(&block.terminator) {
            for (name, kept) in names.iter().zip(&mut kept) {
                if root(place) == *name && Some(place) != match_scrutinee {
                    *kept = false;
                }
            }
        }
    }
    kept
}

/// The receiver place of a method call whose callee borrows its receiver,
/// one of `borrowed`: a method that only reads `self`, which the MIR names
/// as a writeback all the same.
fn borrowed_receiver<'i>(instruction: &'i Instruction, borrowed: &[&Operand]) -> Option<&'i str> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: object @ Operand::Place(receiver),
                        receiver_place: Some(place),
                        ..
                    }
                    | CallTarget::TraitMember {
                        object: object @ Operand::Place(receiver),
                        receiver_place: Some(place),
                        ..
                    },
                ..
            },
        ..
    } = instruction
    else {
        return None;
    };
    (place == receiver
        && borrowed
            .iter()
            .any(|operand| std::ptr::eq(*operand, object)))
    .then_some(place.as_str())
}

/// The receiver place of a runtime call that only reads its receiver, which
/// the MIR names as a writeback all the same: a `str` method, which never
/// changes the string, a read of a list, dict, or set, or an operation on a
/// queue or a task, whose handle stays the same while its state changes.
pub(super) fn read_receiver(instruction: &Instruction) -> Option<&str> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op,
                        receiver_place: Some(place),
                        ..
                    },
                ..
            },
        ..
    } = instruction
    else {
        return None;
    };
    let reads = match op {
        // `clone()`, `copy()` and `to_string()` make a new value.
        RuntimeOp::Str(_) | RuntimeOp::Value(_) => true,
        RuntimeOp::Queue(_) | RuntimeOp::Task(_) => true,
        RuntimeOp::List(op) => reads_list(*op),
        RuntimeOp::Dict(op) => matches!(
            op,
            DictOp::Len
                | DictOp::IsEmpty
                | DictOp::Get
                | DictOp::GetStr
                | DictOp::GetInt64
                | DictOp::ContainsKey
                | DictOp::ContainsKeyInt64
                | DictOp::Keys
                | DictOp::Values
                | DictOp::Items
                | DictOp::Index
        ),
        RuntimeOp::Set(op) => matches!(
            op,
            SetOp::Len
                | SetOp::IsEmpty
                | SetOp::Contains
                | SetOp::ContainsInt64
                | SetOp::IndexOption
        ),
        _ => false,
    };
    reads.then_some(place.as_str())
}

/// Whether the list op only reads the list.
fn reads_list(op: ListOp) -> bool {
    matches!(
        op,
        ListOp::Len
            | ListOp::IsEmpty
            | ListOp::Index
            | ListOp::IndexUnchecked
            | ListOp::IndexScalar(_)
            | ListOp::IndexScalarUnchecked(_)
            | ListOp::Get
            | ListOp::IndexOption
            | ListOp::Contains
            | ListOp::IndexOf
            | ListOp::Count
    )
}

/// Whether `instruction` makes a closure or a task that captures `owner`,
/// which may then reach it at any later point.
fn captures(instruction: &Instruction, owner: &str) -> bool {
    matches!(
        instruction,
        Instruction::Assign {
            value: Rvalue::Closure { .. } | Rvalue::StartTask { .. },
            ..
        }
    ) && mentioned_roots(instruction).contains(owner)
}

/// Whether `instruction` lets something other than the function's own
/// instructions reach `list` later: a closure or a task that captures it,
/// or a loan that can write it.
fn shares_list(instruction: &Instruction, list: &str) -> bool {
    match instruction {
        Instruction::Assign {
            value: Rvalue::Closure { .. } | Rvalue::StartTask { .. },
            ..
        } => mentioned_roots(instruction).contains(list),
        Instruction::BeginLoan {
            source, mutable, ..
        }
        | Instruction::BeginElementLoan {
            source, mutable, ..
        }
        | Instruction::Reborrow {
            parent: source,
            mutable,
            ..
        }
        | Instruction::ReborrowElement {
            parent: source,
            mutable,
            ..
        }
        | Instruction::BeginReturnedLoan {
            origin: source,
            mutable,
            ..
        } => *mutable && root(source) == list,
        _ => false,
    }
}

/// The lent element reads of `function`. `lendable` says which locals hold
/// a handle whose element a list may lend and the MIR releases. `lent_part`
/// says which locals already known to hold a lent element or payload the
/// function reads besides the ones found here.
///
/// A lend of a part of such a local fills its temporary with a copy that
/// its `EndLend` frees, so an element of that copy never outlives the
/// `EndLend`, as an element of a field lent where it lies does.
pub(super) fn lent_element_reads<'f>(
    function: &'f MirFunction,
    lendable: impl Fn(&str) -> bool,
    copies: impl Fn(&str) -> bool,
    borrowed: impl Fn(&'f Instruction) -> Vec<&'f Operand>,
    lent_part: impl Fn(&str) -> bool,
) -> LentElements {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let assigned = assignments(function);
    let params = param_names(function);
    let mut lists = HashMap::<&str, &str>::new();
    for instruction in instructions() {
        let Instruction::Assign { target, value } = instruction else {
            continue;
        };
        let Some(list) = element_read_list(value) else {
            continue;
        };
        if !target.contains('.')
            && target != list
            && !params.contains(target.as_str())
            && assigned.get(target.as_str()) == Some(&1)
            && lendable(target)
        {
            lists.insert(target, list);
        }
    }
    // The temporaries a `Lend` fills that are only read as lists until
    // its `EndLend`. A lend of a part of a lent element copies the part's
    // handle and puts nothing back, so such a lend only reads the element
    // even when the MIR calls it mutable.
    let mut read_lends = HashMap::<&str, bool>::new();
    for instruction in instructions() {
        let lends = matches!(
            instruction,
            Instruction::Lend { .. } | Instruction::EndLend { .. }
        );
        for root in mentioned_roots(instruction) {
            let read = lends || only_reads_list(instruction, root);
            *read_lends.entry(root).or_insert(true) &= read;
        }
    }
    let reads_part = |instruction: &Instruction, temp: &str| {
        matches!(
            instruction,
            Instruction::Lend { place, temp: lent, mutable: true }
                | Instruction::EndLend { place, temp: lent, mutable: true }
                if place != temp && read_lends.get(lent.as_str()) == Some(&true)
        )
    };
    let views = shared_views(function, &lists);
    let views_part = |instruction: &Instruction, temp: &str| {
        matches!(
            instruction,
            Instruction::BeginLoan { loan, source, .. }
                | Instruction::BeginElementLoan { loan, source, .. }
                if root(source) == temp
                    && views.get(temp).is_some_and(|views| views.contains(loan.as_str()))
        )
    };
    let mut rejected = HashSet::<&str>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let roots = mentioned_roots(instruction);
            // A call that borrows the element reads it where it lies.
            let borrowed = borrowed(instruction);
            for (&temp, &list) in &lists {
                let defines = matches!(
                    instruction,
                    Instruction::Assign { target, value }
                        if target == temp && element_read_list(value).is_some()
                );
                // A mutable loan of the list names it when it begins, which
                // copies a lent element still to be read, and nothing can
                // read the list while the loan lives.
                if captures(instruction, list)
                    || (roots.contains(temp)
                        && !defines
                        && !reads_part(instruction, temp)
                        && !(if copies(temp) {
                            reads_kept_copy(instruction, temp, &borrowed)
                        } else {
                            views_part(instruction, temp)
                                || reads_lent(instruction, temp, &borrowed)
                        }))
                {
                    rejected.insert(temp);
                }
            }
        }
        // A match reads its scrutinee in place; anything else that names a
        // lent local, such as returning it, would take it.
        let match_scrutinee = match &block.terminator {
            Terminator::Match {
                scrutinee: Operand::Place(place),
                ..
            } => Some(place.as_str()),
            _ => None,
        };
        for place in terminator_place_mentions(&block.terminator) {
            if Some(place) != match_scrutinee && lists.contains_key(root(place)) {
                rejected.insert(root(place));
            }
        }
    }
    lists.retain(|temp, _| !rejected.contains(temp));

    // The temporaries one `Lend` fills and that are only read until their
    // `EndLend`, each with the place it lends, when no closure or task can
    // reach that place's root. The element read of such a list outlives the
    // `EndLend` (see `ends_element_loan`). Each loan maps to the place it
    // borrows, so an instruction that uses a loan of the place ends it too.
    let mut lends = HashMap::<&str, usize>::new();
    let mut lent_places = HashMap::<&str, &str>::new();
    let mut loans = HashMap::<&str, &str>::new();
    for instruction in instructions() {
        match instruction {
            Instruction::Lend { place, temp, .. } => {
                *lends.entry(temp).or_default() += 1;
                lent_places.insert(temp, place);
            }
            Instruction::BeginLoan { loan, source, .. }
            | Instruction::BeginElementLoan { loan, source, .. }
            | Instruction::BeginReturnedLoan {
                loan,
                origin: source,
                ..
            }
            | Instruction::Reborrow {
                loan,
                parent: source,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                parent: source,
                ..
            } => {
                loans.insert(loan, source);
            }
            _ => {}
        }
    }
    // A loan of a loan borrows what its parent borrows.
    let borrowed = |loan: &str| {
        let mut place = loans[loan];
        for _ in 0..loans.len() {
            match loans.get(root(place)) {
                Some(parent) => place = parent,
                None => break,
            }
        }
        place
    };
    let loans = loans
        .keys()
        .map(|&loan| (loan, borrowed(loan)))
        .collect::<HashMap<_, _>>();
    lent_places.retain(|&temp, place| {
        lends[temp] == 1
            && assigned.get(temp) == Some(&1)
            && !loans.contains_key(root(place))
            && !lists.contains_key(root(place))
            && !lent_part(root(place))
            && instructions().all(|instruction| {
                !captures(instruction, root(place))
                    && (!mentioned_roots(instruction).contains(temp)
                        || only_reads_list(instruction, temp)
                        || matches!(
                            instruction,
                            Instruction::Lend { temp: lent, .. }
                                | Instruction::EndLend { temp: lent, .. } if lent == temp
                        ))
            })
    });

    let mut lent = LentElements {
        lent_places: lent_places
            .iter()
            .map(|(&temp, &place)| (temp.to_string(), place.to_string()))
            .collect(),
        loans: loans
            .iter()
            .map(|(&loan, &place)| (loan.to_string(), place.to_string()))
            .collect(),
        ..LentElements::default()
    };
    let mut temps = lists.iter().collect::<Vec<_>>();
    temps.sort();
    let no_views = HashSet::new();
    for (&temp, &list) in temps {
        let lent_place = lent_places.get(list).copied();
        // A view of a part of the element reads the element while it lives.
        let viewed = views.get(temp);
        let readers = viewed.unwrap_or(&no_views);
        let ends = lent.ends_while_read(function, temp, list, lent_place, readers);
        if viewed.is_some() {
            // A view holds the address of a part, which a copy made later
            // would leave behind. The lent place may turn out to be a copy
            // that its lend frees (see `lent_payload_reads`).
            let copied = || lent.ends_while_read(function, temp, list, None, readers);
            if !ends.is_empty() || (lent_place.is_some() && !copied().is_empty()) {
                continue;
            }
            lent.viewed.insert(temp.to_string());
        }
        lent.promote(temp, ends);
        lent.lists.insert(temp.to_string(), list.to_string());
    }
    for temps in lent.promotions.values_mut() {
        temps.sort();
    }
    lent
}

/// The shared loans of parts of each of `temps`, with the loans of those
/// loans. A temporary with a loan that can write, that is begun more than
/// once, or that a caller, a closure, or a task takes is left out.
fn shared_views<'f>(
    function: &'f MirFunction,
    temps: &HashMap<&'f str, &'f str>,
) -> HashMap<&'f str, HashSet<&'f str>> {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    // Each loan with what it borrows, or `None` when it must not lend.
    let mut parents = HashMap::<&str, Option<&str>>::new();
    let mut order = Vec::new();
    for instruction in instructions() {
        let (loan, source, shared) = match instruction {
            Instruction::BeginLoan {
                loan,
                source,
                mutable,
                ..
            }
            | Instruction::BeginElementLoan {
                loan,
                source,
                mutable,
                ..
            }
            | Instruction::Reborrow {
                loan,
                parent: source,
                mutable,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                parent: source,
                mutable,
                ..
            } => (loan, source, !mutable),
            Instruction::BeginReturnedLoan { loan, origin, .. } => (loan, origin, false),
            _ => continue,
        };
        let parent = root(source);
        order.push((loan.as_str(), parent));
        if parents.insert(loan, shared.then_some(parent)).is_some() {
            parents.insert(loan, None);
        }
    }
    for instruction in instructions() {
        match instruction {
            Instruction::ReturnLoan { loan, .. } => {
                parents.insert(root(loan), None);
            }
            Instruction::Assign {
                value: Rvalue::Closure { .. } | Rvalue::StartTask { .. },
                ..
            } => {
                for place in mentioned_roots(instruction) {
                    if let Some(parent) = parents.get_mut(place) {
                        *parent = None;
                    }
                }
            }
            _ => {}
        }
    }
    let mut views = HashMap::<&str, HashSet<&str>>::new();
    let mut refused = HashSet::new();
    for &(loan, begun_on) in &order {
        // The local at the end of the chain of loans.
        let mut local = begun_on;
        let mut shared = parents[loan].is_some();
        for _ in 0..parents.len() {
            match parents.get(local) {
                Some(Some(parent)) => local = parent,
                Some(None) => {
                    shared = false;
                    local = order
                        .iter()
                        .find(|(name, _)| *name == local)
                        .map_or(local, |(_, parent)| parent);
                }
                None => break,
            }
        }
        if !temps.contains_key(local) {
            continue;
        }
        if shared {
            views.entry(local).or_default().insert(loan);
        } else {
            refused.insert(local);
        }
    }
    views.retain(|temp, _| !refused.contains(temp));
    views
}

impl LentElements {
    /// The places where `temp`, which lends an element of `list`, or one of
    /// `readers` is still to be read and an instruction ends its loan (see
    /// [`ends_element_loan`]).
    fn ends_while_read<'f>(
        &self,
        function: &'f MirFunction,
        temp: &'f str,
        list: &str,
        lent_place: Option<&str>,
        readers: &HashSet<&'f str>,
    ) -> Vec<(String, usize)> {
        let blocks = function
            .blocks
            .iter()
            .map(|block| (block.label.as_str(), block))
            .collect::<HashMap<_, _>>();
        let live_in = live_blocks_with(function, &blocks, temp, readers);
        let mut ends = Vec::new();
        for block in &function.blocks {
            let mut live = live_at_end_with(block, &live_in, temp, readers);
            for (index, instruction) in block.instructions.iter().enumerate().rev() {
                live = live_before_with(instruction, temp, readers, live);
                if live && ends_element_loan(instruction, list, lent_place, &self.loans) {
                    ends.push((block.label.clone(), index));
                }
            }
        }
        ends
    }

    /// Copies the element `temp` lends before each of `ends`.
    fn promote(&mut self, temp: &str, ends: Vec<(String, usize)>) {
        for at in ends {
            self.promotions
                .entry(at)
                .or_default()
                .push(temp.to_string());
        }
    }
}

/// How many times each root of `function` is assigned.
fn assignments(function: &MirFunction) -> HashMap<&str, usize> {
    let mut assigned = HashMap::<&str, usize>::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        for (place, access) in instruction_accesses(instruction) {
            if access == Access::Assign {
                *assigned.entry(root(place)).or_default() += 1;
            }
        }
    }
    assigned
}

/// The temporaries of `function` whose box an append may take: each is
/// assigned once, and its one other mention is as the element a later
/// `List(Push)` in the same block adds, so nothing reads it after the
/// append. `owns` says which locals hold a box of their own that the MIR
/// never releases, as a boxed Copy value does.
pub(super) fn appended_temps(function: &MirFunction, owns: impl Fn(&str) -> bool) -> HashSet<&str> {
    let assigned = assignments(function);
    let mut mentions = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            let mut named = Vec::new();
            instruction_place_mentions(instruction, &mut named);
            for place in named {
                *mentions.entry(root(place)).or_default() += 1;
            }
        }
        for place in terminator_place_mentions(&block.terminator) {
            *mentions.entry(root(place)).or_default() += 1;
        }
    }
    let mut temps = HashSet::new();
    for block in &function.blocks {
        let mut defined = HashSet::new();
        for instruction in &block.instructions {
            if let Instruction::Assign { target, .. } = instruction {
                defined.insert(target.as_str());
            }
            let Instruction::Assign {
                target,
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                op: RuntimeOp::List(ListOp::Push),
                                receiver: Some(Operand::Place(receiver)),
                                ..
                            },
                        args,
                        ..
                    },
            } = instruction
            else {
                continue;
            };
            let [arg] = args.as_slice() else {
                continue;
            };
            let Operand::Place(temp) = &arg.value else {
                continue;
            };
            if temp.starts_with("%t")
                && arg.writeback_place.is_none()
                && defined.contains(temp.as_str())
                && root(receiver) != temp
                && root(target) != temp
                && assigned.get(temp.as_str()) == Some(&1)
                && mentions.get(temp.as_str()) == Some(&1)
                && owns(temp)
            {
                temps.insert(temp.as_str());
            }
        }
    }
    temps
}

/// The loans of `function` that hold a union member's payload of a root
/// local, each begun once, with that local. The union keeps the payload's
/// box while it is unchanged, as a variant does.
fn union_payload_loans(function: &MirFunction) -> HashMap<&str, &str> {
    let mut begun = HashMap::<&str, Option<&str>>::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let Some((loan, source)) = (match instruction {
            Instruction::BeginLoan { loan, source, .. }
            | Instruction::BeginElementLoan { loan, source, .. }
            | Instruction::Reborrow {
                loan,
                parent: source,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                parent: source,
                ..
            } => Some((loan.as_str(), source.as_str())),
            Instruction::BeginReturnedLoan { loan, .. } => Some((loan.as_str(), "")),
            _ => None,
        }) else {
            continue;
        };
        let payload_of = match instruction {
            Instruction::BeginLoan { mutable: false, .. } => source
                .split_once('.')
                .filter(|(root, field)| {
                    field.starts_with("__union_payload_")
                        && !field.contains('.')
                        && !root.is_empty()
                })
                .map(|(root, _)| root),
            _ => None,
        };
        if begun.insert(loan, payload_of).is_some() {
            // A loan begun twice may lend another place the second time.
            begun.insert(loan, None);
        }
    }
    begun
        .into_iter()
        .filter_map(|(loan, root)| root.map(|root| (loan, root)))
        .collect()
}

/// The parameters of `function`, with `self` for a method.
fn param_names(function: &MirFunction) -> HashSet<&str> {
    function
        .params
        .iter()
        .map(|param| param.name.as_str())
        .chain(function.receiver.map(|_| "self"))
        .collect()
}

/// Adds the payload reads of `function` that native code lends instead of
/// taking a reference to `lent`, which holds its lent element reads.
///
/// A payload that a variant keeps in place in a box of its own is read
/// into a local that holds the box. A local assigned once from a payload
/// read of a root local, or from a read of a loan of a union member's
/// payload of one, and otherwise only read, holds the box the scrutinee's
/// variant or union member holds instead of a reference of its own, with
/// the flag of a lent element, so its release releases nothing. The MIR keeps
/// the scrutinee live while the payload is (the ownership pass reads a
/// payload as a borrow of its scrutinee), and its variant holds the box
/// while the scrutinee is unchanged. Before each instruction that does
/// more than read the scrutinee, or that ends the loan of the element or
/// payload the scrutinee itself holds, a lent payload that is still to be
/// read takes a reference of its own. A scrutinee that a closure, a task,
/// or a mutable loan can reach is never lent from.
///
/// `lendable` says which locals may hold a lent payload, and `scrutinee`
/// which locals may be lent from. `borrowed` gives the operands of an
/// instruction that its callee borrows where they lie, which only read
/// the value.
pub(super) fn lent_payload_reads<'f>(
    function: &'f MirFunction,
    lent: &mut LentElements,
    lendable: impl Fn(&str) -> bool,
    scrutinee: impl Fn(&str) -> bool,
    borrowed: impl Fn(&'f Instruction) -> Vec<&'f Operand>,
) {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let assigned = assignments(function);
    let params = param_names(function);
    let union_loans = union_payload_loans(function);
    let keys = entry_loan_keys(function);
    let no_readers = HashSet::new();
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), block))
        .collect::<HashMap<_, _>>();
    let lent_places = std::mem::take(&mut lent.lent_places);
    // The keys that would have to take a reference of their own while
    // their loan lives, which copy their payload instead.
    let mut denied = HashSet::<&str>::new();
    let (sources, promotions) = loop {
        let mut sources = HashMap::<&str, &str>::new();
        for instruction in instructions() {
            let (target, source) = match instruction {
                Instruction::Assign {
                    target,
                    value:
                        Rvalue::VariantPayload {
                            scrutinee: Operand::Place(source),
                            ..
                        },
                } => (target, source.as_str()),
                Instruction::ReadLoan { target, loan } => match union_loans.get(loan.as_str()) {
                    Some(&source) => (target, source),
                    None => continue,
                },
                _ => continue,
            };
            if !target.contains('.')
                && !source.contains('.')
                && target != source
                && !params.contains(target.as_str())
                && assigned.get(target.as_str()) == Some(&1)
                && !lent.lists.contains_key(target.as_str())
                && !denied.contains(target.as_str())
                && lendable(target)
                && scrutinee(source)
            {
                sources.insert(target, source);
            }
        }
        let mut rejected = HashSet::<&str>::new();
        for block in &function.blocks {
            for instruction in &block.instructions {
                let roots = mentioned_roots(instruction);
                let borrowed = borrowed(instruction);
                for (&temp, &source) in &sources {
                    let defines = matches!(
                        instruction,
                        Instruction::Assign {
                            target,
                            value: Rvalue::VariantPayload { .. },
                        }
                        | Instruction::ReadLoan { target, .. } if target == temp
                    );
                    if shares_list(instruction, source)
                        || (roots.contains(temp)
                            && !defines
                            && !reads_lent(instruction, temp, &borrowed)
                            && !reads_entry_key(instruction, temp, &keys))
                    {
                        rejected.insert(temp);
                    }
                }
            }
            let match_scrutinee = match &block.terminator {
                Terminator::Match {
                    scrutinee: Operand::Place(place),
                    ..
                } => Some(place.as_str()),
                _ => None,
            };
            for place in terminator_place_mentions(&block.terminator) {
                if Some(place) != match_scrutinee && sources.contains_key(root(place)) {
                    rejected.insert(root(place));
                }
            }
        }
        sources.retain(|temp, _| !rejected.contains(temp));
        // A lend of a part of a lent payload fills its temporary with a
        // copy, which goes back to no place.
        lent.lent_places = lent_places
            .iter()
            .filter(|(_, place)| !sources.contains_key(root(place)))
            .map(|(list, place)| (list.clone(), place.clone()))
            .collect();

        let mut promotions = Vec::new();
        let mut moved = Vec::new();
        let mut temps = sources.iter().collect::<Vec<_>>();
        temps.sort();
        for (&temp, &source) in temps {
            // A loan that reads the payload as its key reads it until the
            // loan ends.
            let readers = keys.get(temp).unwrap_or(&no_readers);
            let live_in = live_blocks_with(function, &blocks, temp, readers);
            for block in &function.blocks {
                let mut live = live_at_end_with(block, &live_in, temp, readers);
                for (index, instruction) in block.instructions.iter().enumerate().rev() {
                    live = live_before_with(instruction, temp, readers, live);
                    if live && ends_payload_loan(instruction, source, &sources, lent, &borrowed) {
                        promotions.push(((block.label.clone(), index), temp.to_string()));
                        // The loan keeps the word its key held when it
                        // began, which a reference taken later would leave
                        // behind.
                        if !readers.is_empty() {
                            moved.push(temp);
                        }
                    }
                }
            }
        }
        if moved.is_empty() {
            break (sources, promotions);
        }
        denied.extend(moved);
    };
    for (at, temp) in promotions {
        lent.promotions.entry(at).or_default().push(temp);
    }
    // An element of such a copy ends its loan where the copy is freed.
    let copied = lent
        .lists
        .iter()
        .filter(|(_, list)| {
            lent_places.contains_key(*list) && !lent.lent_places.contains_key(*list)
        })
        .map(|(temp, list)| (temp.clone(), list.clone()))
        .collect::<Vec<_>>();
    for (temp, list) in copied {
        // An element a view reads is lent only when no copy frees it early.
        let ends = lent.ends_while_read(function, &temp, &list, None, &HashSet::new());
        lent.promote(&temp, ends);
    }
    lent.payloads.extend(
        sources
            .into_iter()
            .map(|(temp, source)| (temp.to_string(), source.to_string())),
    );
    for temps in lent.promotions.values_mut() {
        temps.sort();
        temps.dedup();
    }
}

/// The locals of `function` that an entry loan reads as its key and never
/// keeps, each with the loans that read it: that loan, and every loan of
/// it.
///
/// `d[key]` as a loan evaluates `key` once, into a word generated code
/// holds until the loan ends, and every walk to the entry reads the key
/// where its box holds it: `direct_element_step`, `map_value_slot` and
/// `map_probe_slot` in the runtime compare the key and keep nothing, and a
/// missing key is copied for its report. A loan handed to the caller is the
/// exception, since `ReturnLoan` hands over a reference to the key. So a
/// key is only read when its loan is begun once, on another root, and
/// neither the loan nor a loan of it is returned or captured.
fn entry_loan_keys(function: &MirFunction) -> HashMap<&str, HashSet<&str>> {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let mut begun = HashMap::<&str, usize>::new();
    let mut parents = Vec::<(&str, &str)>::new();
    let mut selected = Vec::<(&str, &str)>::new();
    for instruction in instructions() {
        let (loan, source) = match instruction {
            Instruction::BeginLoan { loan, source, .. }
            | Instruction::BeginElementLoan { loan, source, .. }
            | Instruction::BeginReturnedLoan {
                loan,
                origin: source,
                ..
            }
            | Instruction::Reborrow {
                loan,
                parent: source,
                ..
            }
            | Instruction::ReborrowElement {
                loan,
                parent: source,
                ..
            } => (loan.as_str(), root(source)),
            _ => continue,
        };
        *begun.entry(loan).or_default() += 1;
        parents.push((loan, source));
        if let Instruction::BeginElementLoan {
            selector: Operand::Place(key),
            ..
        } = instruction
        {
            if !key.contains('.') && key != source && key != loan {
                selected.push((key.as_str(), loan));
            }
        }
    }
    let mut keys = HashMap::<&str, HashSet<&str>>::new();
    let mut kept = HashSet::<&str>::new();
    for (key, loan) in selected {
        let readers = keys.entry(key).or_default();
        readers.insert(loan);
        // Each pass adds the loans of the loans found so far.
        for _ in 0..parents.len() {
            for (child, parent) in &parents {
                if readers.contains(parent) {
                    readers.insert(child);
                }
            }
        }
        let keeps = instructions().any(|instruction| match instruction {
            Instruction::ReturnLoan { loan, .. } => readers.contains(root(loan)),
            Instruction::Assign {
                value: Rvalue::Closure { .. } | Rvalue::StartTask { .. },
                ..
            } => {
                let roots = mentioned_roots(instruction);
                readers.iter().any(|reader| roots.contains(reader))
            }
            _ => false,
        });
        if keeps || readers.iter().any(|reader| begun[reader] != 1) {
            kept.insert(key);
        }
    }
    keys.retain(|key, _| !kept.contains(key));
    keys
}

/// Whether `instruction` begins an entry loan that only reads `temp` as its
/// key (see [`entry_loan_keys`]).
fn reads_entry_key(
    instruction: &Instruction,
    temp: &str,
    keys: &HashMap<&str, HashSet<&str>>,
) -> bool {
    matches!(
        instruction,
        Instruction::BeginElementLoan {
            loan,
            source,
            selector: Operand::Place(key),
            ..
        } if key == temp
            && root(source) != temp
            && keys.get(temp).is_some_and(|readers| readers.contains(loan.as_str()))
    )
}

/// Adds the `views` of `function` (see `json_views`) that may hold the box
/// of the `json.Value` they read, or the dict box its variant holds,
/// without a reference to the lent payloads of `lent`, and returns them.
///
/// A view may hold a box that is not a dict, so it can never take a
/// reference of its own as a lent payload does. It is adopted only when
/// nothing does more than read its scrutinee, or ends the loan of the
/// element or payload the scrutinee itself holds, from its payload read
/// through its last lookup and the ends of its entry loans, which may hold
/// the address of a value the scrutinee keeps. A scrutinee that a closure,
/// a task, or a mutable loan can reach is never read this way.
///
/// `borrowed` gives the operands of an instruction that its callee borrows
/// where they lie, which only read the value.
pub(super) fn adopt_object_views<'f>(
    function: &'f MirFunction,
    lent: &mut LentElements,
    views: &HashMap<String, super::json_views::ObjectView>,
    borrowed: impl Fn(&'f Instruction) -> Vec<&'f Operand>,
) -> HashSet<String> {
    let mut names = views.keys().collect::<Vec<_>>();
    names.sort();
    let mut adopted = HashSet::new();
    for name in names {
        let view = &views[name];
        let source = view.source.as_str();
        let loans = view
            .loans
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let payloads = lent
            .payloads
            .iter()
            .map(|(temp, source)| (temp.as_str(), source.as_str()))
            .collect::<HashMap<_, _>>();
        // The blocks the view is held at the start of, by a backward pass
        // to a fixed point.
        let held_at_end = |block: &BasicBlock, held_in: &HashSet<&str>| {
            successors(&block.terminator)
                .into_iter()
                .any(|label| held_in.contains(label))
        };
        let mut held_in = HashSet::<&str>::new();
        let mut changed = true;
        while changed {
            changed = false;
            for block in function.blocks.iter().rev() {
                let mut held = held_at_end(block, &held_in);
                for instruction in block.instructions.iter().rev() {
                    held = view_held_before(instruction, name, &loans, held);
                }
                if held && held_in.insert(block.label.as_str()) {
                    changed = true;
                }
            }
        }
        let lost = function.blocks.iter().any(|block| {
            let mut held = held_at_end(block, &held_in);
            block.instructions.iter().rev().any(|instruction| {
                held = view_held_before(instruction, name, &loans, held);
                shares_list(instruction, source)
                    || (held && ends_payload_loan(instruction, source, &payloads, lent, &borrowed))
            })
        });
        if !lost {
            adopted.insert(name.clone());
        }
    }
    lent.payloads.extend(
        adopted
            .iter()
            .map(|name| (name.clone(), views[name].source.clone())),
    );
    adopted
}

/// Whether `view`, or an entry loan of it in `loans`, is still to be read
/// before `instruction`, given whether one is after it: from the view's
/// payload read through its last lookup and the end of each loan. The
/// view's release reads nothing, since a view that holds a box of its
/// scrutinee's releases nothing.
fn view_held_before(
    instruction: &Instruction,
    view: &str,
    loans: &HashSet<&str>,
    held_after: bool,
) -> bool {
    match instruction {
        Instruction::Assign { target, .. } if target == view => false,
        Instruction::Release { place } if place == view => held_after,
        Instruction::EndLoan { loan } if loans.contains(loan.as_str()) => true,
        _ => held_after || mentioned_roots(instruction).contains(view),
    }
}

/// Whether a local that lends a payload of `source` must take its own
/// reference before `instruction`: the instruction does more than read
/// `source`, or ends the loan of the payload or element `source` holds.
fn ends_payload_loan<'f>(
    instruction: &'f Instruction,
    source: &str,
    payloads: &HashMap<&str, &str>,
    lent: &LentElements,
    borrowed: &impl Fn(&'f Instruction) -> Vec<&'f Operand>,
) -> bool {
    let mut source = source;
    // Each step follows a payload to the scrutinee it reads, so the number
    // of payloads bounds the steps.
    for _ in 0..=payloads.len() {
        if mentioned_roots(instruction).contains(source)
            && !only_reads_scrutinee(instruction, source, &borrowed(instruction))
        {
            return true;
        }
        if let Some(list) = lent.lists.get(source) {
            return ends_element_loan(
                instruction,
                list,
                lent.lent_places.get(list).map(String::as_str),
                &lent.loans,
            );
        }
        match payloads.get(source) {
            Some(parent) => source = parent,
            None => return false,
        }
    }
    true
}

/// Whether `instruction`, which names the scrutinee `source`, only reads
/// it or its parts where they lie, which leaves its variant as it is.
fn only_reads_scrutinee(instruction: &Instruction, source: &str, borrowed: &[&Operand]) -> bool {
    match instruction {
        _ if releases_on_error_only(instruction, source) => true,
        Instruction::Retain { .. }
        | Instruction::Release { .. }
        | Instruction::Lend { .. }
        | Instruction::EndLend { .. }
        | Instruction::PushCleanup { .. }
        | Instruction::PopCleanup { .. }
        | Instruction::Assign {
            value: Rvalue::Closure { .. } | Rvalue::StartTask { .. },
            ..
        } => false,
        _ => {
            let accesses = instruction_accesses_with(instruction, borrowed)
                .into_iter()
                .filter(|(place, _)| root(place) == source)
                .collect::<Vec<_>>();
            !accesses.is_empty() && accesses.iter().all(|(_, access)| *access == Access::Read)
        }
    }
}

/// Whether a local that lends an element of `list` must own the element
/// before `instruction`: the instruction does more than read the list, so
/// it may change or free it. A list that a lend of `lent_place` filled
/// and that was only read goes back to that place unchanged at its
/// `EndLend`, and the element stays in it until an instruction may change
/// the place or free its root, or uses a loan of the place.
fn ends_element_loan(
    instruction: &Instruction,
    list: &str,
    lent_place: Option<&str>,
    loans: &HashMap<String, String>,
) -> bool {
    let roots = mentioned_roots(instruction);
    if let Some(place) = lent_place {
        if matches!(
            instruction,
            Instruction::EndLend { place: end, temp, .. } if temp == list && end == place
        ) {
            return false;
        }
        if roots.contains(root(place)) && !keeps_place(instruction, place) {
            return true;
        }
        if roots.iter().any(|mentioned| {
            loans
                .get(*mentioned)
                .is_some_and(|borrowed| !apart(borrowed, place))
        }) {
            return true;
        }
    }
    roots.contains(list) && !only_reads_list(instruction, list)
}

/// Whether `instruction` leaves `place` as it is and its root alive: a
/// lend of a part that cannot reach `place` mutably, or an assignment of
/// another root or of a part apart from `place` that only reads the rest
/// of the root, or takes a reference to a part apart from `place`.
fn keeps_place(instruction: &Instruction, place: &str) -> bool {
    let owner = root(place);
    match instruction {
        Instruction::Lend {
            place: lent,
            mutable,
            ..
        }
        | Instruction::EndLend {
            place: lent,
            mutable,
            ..
        } => !mutable || apart(lent, place),
        Instruction::Assign { target, value } => {
            (root(target) != owner || apart(target, place))
                && !matches!(value, Rvalue::Closure { .. } | Rvalue::StartTask { .. })
                && instruction_accesses(instruction)
                    .into_iter()
                    .filter(|(part, _)| root(part) == owner && part != target)
                    .all(|(part, access)| {
                        access == Access::Read || (access == Access::Consume && apart(part, place))
                    })
        }
        _ => false,
    }
}

/// Whether places `a` and `b` share no part: neither is `b` nor inside the
/// other.
fn apart(a: &str, b: &str) -> bool {
    let inside = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    !inside(a, b) && !inside(b, a)
}

/// Whether `temp` is still to be read before `instruction`, given whether
/// it is after it. Its assignment and release end what it held. The loans
/// `readers` read `temp`, as their key or as what they borrow, for as long
/// as they live, so an instruction that names one of them reads it too.
fn live_before_with(
    instruction: &Instruction,
    temp: &str,
    readers: &HashSet<&str>,
    live_after: bool,
) -> bool {
    match instruction {
        Instruction::Release { place } if place == temp => false,
        Instruction::Assign { target, .. } if target == temp => false,
        _ => {
            live_after || {
                let roots = mentioned_roots(instruction);
                roots.contains(temp) || readers.iter().any(|reader| roots.contains(reader))
            }
        }
    }
}

/// Whether `temp` is still to be read at the end of `block`, itself or
/// through `readers`: by its terminator, or before one of its successors.
fn live_at_end_with(
    block: &BasicBlock,
    live_in: &HashSet<&str>,
    temp: &str,
    readers: &HashSet<&str>,
) -> bool {
    successors(&block.terminator)
        .into_iter()
        .any(|label| live_in.contains(label))
        || terminator_place_mentions(&block.terminator)
            .into_iter()
            .any(|place| root(place) == temp || readers.contains(root(place)))
}

/// The blocks before which `temp` is still to be read, itself or through
/// `readers`, by a backward pass to a fixed point.
fn live_blocks_with<'f>(
    function: &'f MirFunction,
    blocks: &HashMap<&'f str, &'f BasicBlock>,
    temp: &str,
    readers: &HashSet<&str>,
) -> HashSet<&'f str> {
    let mut live_in = HashSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for block in function.blocks.iter().rev() {
            let label = block.label.as_str();
            if live_in.contains(label) {
                continue;
            }
            let block = blocks[label];
            let mut live = live_at_end_with(block, &live_in, temp, readers);
            for instruction in block.instructions.iter().rev() {
                live = live_before_with(instruction, temp, readers, live);
            }
            if live {
                live_in.insert(label);
                changed = true;
            }
        }
    }
    live_in
}

pub(super) fn successors(terminator: &Terminator) -> Vec<&str> {
    match terminator {
        Terminator::Goto(label) => vec![label],
        Terminator::Branch {
            then_label,
            else_label,
            ..
        } => vec![then_label, else_label],
        Terminator::ForRange {
            body_label,
            exit_label,
            ..
        } => vec![body_label, exit_label],
        Terminator::Match {
            arms, otherwise, ..
        } => arms
            .iter()
            .map(|arm| arm.label.as_str())
            .chain(std::iter::once(otherwise.as_str()))
            .collect(),
        Terminator::Return(_) | Terminator::AssertFail { .. } | Terminator::Unreachable => {
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "native_codegen_elements_tests.rs"]
mod tests;
