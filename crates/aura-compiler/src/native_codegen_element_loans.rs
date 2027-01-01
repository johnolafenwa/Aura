//! Element loans generated code follows to their place (typed-layout step
//! 2e, part 2).
//!
//! `counters[i].count += 1` begins a loan of `counters[i].count`, reads the
//! count through it, writes the sum through it, and ends it. Each read and
//! write used to walk the element path in the runtime. A loan that selects
//! one element of a local list, or of a list in a field box of a class kept
//! in place, is followed in generated code once, when it begins:
//!
//! - an element of a list that keeps its elements in boxes of its own (the
//!   `Boxes` form) is its box, and a scalar or plain-record place inside a
//!   class element kept in place lies at an offset in the element's block,
//!   after one access-code check each;
//! - an element of a list of scalars lies in the list's storage;
//! - a box slot, an element's or a field box's, is lent to one runtime
//!   operation as it is, as a field lend lends a field's box;
//! - the box in such a slot is passed as it is to a function that borrows
//!   the parameter, as a local list's lent element is (see
//!   `native_codegen_elements.rs`), when the loan only reads its place;
//! - a read-only loan matched on, as `match row[i]` is, tests its variant
//!   and reads its payload in that box.
//! - an element of a list of plain records, which keeps each record's
//!   bytes in place, lies in the list's storage, and so does a scalar or
//!   record place inside it, whether the loan selects it
//!   (`dots[i].r += 1`) or the function names it inside a loan of the
//!   whole element (`dot.r += 1` in `for dot in mut dots`);
//! - a method call on an element (`items[i].bump(1)`, or `item.bump(1)` in
//!   `for item in mut items`) reads a record's words where they lie and
//!   stores the updated receiver back there. A method that only reads its
//!   receiver borrows the box in a slot. A `mut self` method takes the
//!   reference the list holds of the box and hands it back as the updated
//!   receiver, so the box never leaves its slot; only a method that hands
//!   back the box it was given is called this way (see
//!   [`receiver_keepers`]), since one that assigns `self` releases it.
//!   Behind a trait object, an implementation for a plain class reads the
//!   record in the slot's box and writes it back there.
//!
//! A loan that selects inside another one, such as `row[i]` for
//! `view row = rows[slot]` or `contacts[c].points[k].impulse`, selects from
//! the list in its parent's slot.
//!
//! A loan that may change its place also checks the position against the
//! list's room, which only storage no other value shares has: after
//! `copy()`, the two lists share their storage, and their boxes, until
//! either changes, so a change in place would reach both.
//!
//! The loan keeps the place's address in a variable, 0 when a check
//! failed. Each read, write, and lend checks it, and a loan that missed
//! takes the runtime walk as before. Its probe counts the miss, so a list
//! that loans miss often enough moves its elements into boxes of its own
//! (see `aura_direct_element_path_promote`). Only a loan whose every use is
//! one of these is followed, and while it lives nothing else names its list
//! (the MIR's loan rules), so the address stays valid until it ends.

use std::collections::{HashMap, HashSet};

use super::classes::{receives_lent_field, ClassSlot, FieldLend, SlotKind};
use super::inline_lends::is_inline_lend_temp;
use super::nested_reads::is_held_temp;
use super::plain::{place_leaves, PlainLeaf, PlainRecord};
use super::view_locals::is_view_local;
use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

/// How a function uses one element loan generated code may follow.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct LoanUse {
    /// Whether the loan only lends its place, or passes it to borrowing
    /// parameters, rather than reading and writing it.
    lends: bool,
    /// Whether the function reads or writes a place inside the loan's
    /// place by name, as `item.count += 1` does in `for item in mut items`.
    projects: bool,
    /// Whether the function only writes the loan's place whole, as
    /// `rows[i].value = value` does: a box then goes into its slot.
    replaces: bool,
    /// Whether every method the loan lends its place to in a temporary
    /// leaves the receiver's box where it is, so the box in a slot may be
    /// lent as it is.
    keeps: bool,
    mutable: bool,
    /// Whether the loan may change its place and begins in a loop, as the
    /// element of `for row in mut rows` does. The loop is to reach most of
    /// the list, so the first loan that misses moves the elements into
    /// boxes of their own, and looks again.
    settles: bool,
    /// The loan a nested selection begins on.
    parent: Option<String>,
}

/// The element loans of `function` generated code may follow, and the
/// temporaries their lends lend to one runtime operation.
pub(super) fn native_element_loans<'f>(
    function: &'f MirFunction,
    borrowed: impl Fn(&'f Instruction) -> Vec<&'f Operand>,
    keeps_receiver: impl Fn(&str) -> bool,
    holds_record: impl Fn(&str) -> bool,
) -> (HashMap<String, LoanUse>, HashSet<String>) {
    let mut sources = HashMap::new();
    let mut rejected = HashSet::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::BeginElementLoan {
                loan,
                source,
                mutable,
                ..
            } = instruction
            {
                let begun = (root(source).to_string(), *mutable);
                if sources.insert(loan.clone(), begun).is_some() {
                    rejected.insert(loan.clone());
                }
            }
        }
    }
    // A loan that begins on another loan is a reborrow in all but name.
    rejected.extend(
        sources
            .iter()
            .filter(|(_, (source, _))| sources.contains_key(source))
            .map(|(loan, _)| loan.clone()),
    );
    // A nested selection names the list its parent selects from.
    let mut parents = HashMap::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::ReborrowElement {
                loan,
                parent,
                mutable,
                ..
            } = instruction
            {
                let Some((source, _)) = sources.get(parent).cloned() else {
                    continue;
                };
                if sources.insert(loan.clone(), (source, *mutable)).is_some() {
                    rejected.insert(loan.clone());
                }
                parents.insert(loan.clone(), parent.clone());
            }
        }
    }
    // So does a list field of an element, which nested loans select from.
    for (loan, parent, mutable) in selected_fields(function) {
        let Some((source, _)) = sources.get(parent).cloned() else {
            continue;
        };
        if sources
            .insert(loan.to_string(), (source, mutable))
            .is_some()
        {
            rejected.insert(loan.to_string());
        }
        parents.insert(loan.to_string(), parent.to_string());
    }
    for block in &function.blocks {
        for instruction in &block.instructions {
            let Instruction::ReborrowElement {
                loan,
                parent,
                mutable,
                ..
            } = instruction
            else {
                continue;
            };
            if parents.contains_key(loan) || !parents.contains_key(parent) {
                continue;
            }
            let (source, _) = sources[parent].clone();
            if sources.insert(loan.clone(), (source, *mutable)).is_some() {
                rejected.insert(loan.clone());
            }
            parents.insert(loan.clone(), parent.clone());
        }
    }
    let mut accesses = HashSet::new();
    // The loans read or written whole, rather than a place inside them.
    let mut whole = HashSet::new();
    // Those read whole.
    let mut loaded = HashSet::new();
    let mut lends = HashSet::new();
    // The loans passed to borrowing parameters, which must not change
    // their place.
    let mut reads = HashSet::new();
    let mut lend_temps = HashSet::new();
    // The loans lent to a method call, and the temporaries of those lends.
    let mut calls = HashSet::new();
    let mut call_temps = HashSet::new();
    // The loans lent to a method that may replace its receiver's box.
    let mut replaced = HashSet::new();
    // The mutable loans matched on, whose payloads an arm changes before it
    // writes the element back whole.
    let mut rebuilt = HashSet::new();
    // The mutable loans a place inside which is read or written by name.
    let mut projects = HashSet::new();
    for block in &function.blocks {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::Assign { target, .. } = instruction {
                mentions.push(target);
            }
            // The one mention of a loan the instruction may make.
            let allowed = match instruction {
                Instruction::ReadLoan { loan, .. }
                | Instruction::WriteLoan { loan, .. }
                | Instruction::EndLoan { loan } => Some(loan.as_str()),
                Instruction::Lend { place, .. } | Instruction::EndLend { place, .. } => {
                    Some(place.as_str())
                }
                _ => None,
            };
            let several = passed_loans(instruction, &borrowed, &sources);
            let passed = match several.as_slice() {
                [] => added_receiver_loan(instruction, &sources),
                [first, ..] => Some(*first),
            };
            let reborrowed = match instruction {
                Instruction::ReborrowElement { parent, .. } => Some(parent.as_str()),
                Instruction::Reborrow { loan, parent, .. } if parents.contains_key(loan) => {
                    Some(parent.as_str())
                }
                _ => None,
            };
            let called = match passed {
                Some(_) => None,
                None => called_on_loan(instruction, &sources),
            };
            // The retain the ownership pass puts before a `mut self` call
            // on the loan, which the call consumes or the emitter cancels.
            let retained = match instruction {
                Instruction::Retain { place } => block
                    .instructions
                    .get(index + 1)
                    .and_then(|next| called_on_loan(next, &sources))
                    .filter(|loan| loan == place)
                    .or_else(|| {
                        // A callable value takes its own reference to each
                        // argument, which its call adds.
                        let call = block.instructions[index + 1..]
                            .iter()
                            .find(|next| !matches!(next, Instruction::Retain { .. }))?;
                        calls_value(call)
                            .then(|| passed_loans(call, &borrowed, &sources))?
                            .into_iter()
                            .find(|loan| loan == place)
                    }),
                _ => None,
            };
            let allowed = allowed.or(passed).or(reborrowed).or(called).or(retained);
            let assigned = match instruction {
                Instruction::Assign { target, .. } => Some(target.as_str()),
                _ => None,
            };
            let mut allowed_seen = false;
            let mut others = several.into_iter().skip(1).collect::<Vec<_>>();
            for mention in mentions {
                let loan = root(mention);
                let Some((source, mutable)) = sources.get(loan) else {
                    continue;
                };
                // A read of a field of a read-only loan's element reads it
                // in the element's box, and a read-only lend of one lends
                // the field's box there.
                let read = allowed.is_none()
                    && assigned != Some(mention)
                    && matches!(instruction, Instruction::Assign { .. });
                let lent = allowed == Some(mention)
                    && matches!(
                        instruction,
                        Instruction::Lend { mutable: false, .. }
                            | Instruction::EndLend { mutable: false, .. }
                    );
                // A read-only loan matched on, or whose payload is read,
                // is read in its element's box.
                let matched = mention == loan
                    && matches!(
                        instruction,
                        Instruction::Assign {
                            value: Rvalue::VariantPayload {
                                scrutinee: Operand::Place(scrutinee),
                                ..
                            },
                            ..
                        } if scrutinee == loan
                    );
                // So is a trait object matched on by its class, and the
                // retain before the read that takes it.
                let matched = matched
                    || (!mutable
                        && mention == loan
                        && (matched_trait_object(instruction) == Some(loan)
                            || (matches!(instruction, Instruction::Retain { .. })
                                && block
                                    .instructions
                                    .get(index + 1)
                                    .and_then(matched_trait_object)
                                    == Some(loan))));
                if !mutable && ((mention != loan && (read || lent)) || matched) {
                    lends.insert(loan.to_string());
                    reads.insert(loan.to_string());
                    continue;
                }
                if *mutable && matched {
                    rebuilt.insert(loan.to_string());
                    continue;
                }
                // So does a lend of a field of a mutable loan's element. The
                // element's own box stays in its slot meanwhile.
                let lent = allowed == Some(mention)
                    && matches!(
                        instruction,
                        Instruction::Lend { temp, .. } | Instruction::EndLend { temp, .. }
                            if lends_in_place(function, temp)
                    );
                if *mutable && mention != loan && lent {
                    lends.insert(loan.to_string());
                    continue;
                }
                // A place inside a mutable loan's place is read and written
                // where the loan's place lies.
                let written = matches!(
                    instruction,
                    Instruction::ReadLoan { loan: named, .. }
                        | Instruction::WriteLoan { loan: named, .. } if named == mention
                );
                if *mutable && mention != loan && (read || written) {
                    accesses.insert(loan.to_string());
                    projects.insert(loan.to_string());
                    continue;
                }
                // A read-only loan of a whole plain record is read as the
                // record's words, whatever takes them: a call, a
                // comparison, or a new value.
                if !mutable
                    && mention == loan
                    && assigned != Some(mention)
                    && reads_record_words(instruction)
                    && holds_record(loan)
                {
                    accesses.insert(loan.to_string());
                    continue;
                }
                // An added-to receiver names its loan as the receiver and as
                // the receiver's place.
                if allowed_seen
                    && mention == loan
                    && (added_receiver_loan(instruction, &sources) == Some(loan)
                        || called == Some(loan)
                        || (passed == Some(loan) && dispatches_on_loan(instruction, loan)))
                {
                    continue;
                }
                // The call's other loans, each named once.
                if let Some(at) = others.iter().position(|other| *other == mention) {
                    others.remove(at);
                    lends.insert(loan.to_string());
                    reads.insert(loan.to_string());
                    continue;
                }
                if allowed_seen || allowed != Some(mention) || mention != loan {
                    rejected.insert(loan.to_string());
                    continue;
                }
                allowed_seen = true;
                match instruction {
                    // A view local reads the box in the loan's slot.
                    Instruction::ReadLoan { target, .. } if is_view_local(target) => {
                        lends.insert(loan.to_string());
                        reads.insert(loan.to_string());
                    }
                    Instruction::ReadLoan { .. } | Instruction::WriteLoan { .. } => {
                        if matches!(instruction, Instruction::ReadLoan { .. }) {
                            loaded.insert(loan.to_string());
                        }
                        accesses.insert(loan.to_string());
                        whole.insert(loan.to_string());
                    }
                    Instruction::Lend { temp, .. } => {
                        if lends_to_one_operation(&block.instructions, index, temp, loan, source) {
                            lends.insert(loan.to_string());
                            lend_temps.insert(temp.clone());
                        } else if let Some(method) =
                            lends_to_one_method_call(&block.instructions, index, temp, loan, source)
                        {
                            if !keeps_receiver(method) {
                                replaced.insert(loan.to_string());
                            }
                            calls.insert(loan.to_string());
                            call_temps.insert(temp.clone());
                        } else {
                            rejected.insert(loan.to_string());
                        }
                    }
                    // A nested selection a check fails for takes the
                    // runtime walk from the list's root. That leaves the
                    // box in the parent's slot where it is, whether it reads
                    // or writes: the parent's own checks found the boxes on
                    // the way to it unshared when it may change its place.
                    Instruction::ReborrowElement { .. } | Instruction::Reborrow { .. } => {
                        lends.insert(loan.to_string());
                    }
                    Instruction::Assign { .. } if called == Some(loan) => {
                        calls.insert(loan.to_string());
                    }
                    Instruction::Assign { .. } => {
                        lends.insert(loan.to_string());
                        if added_receiver_loan(instruction, &sources).is_none() {
                            reads.insert(loan.to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
        for mention in terminator_place_mentions(&block.terminator) {
            let matched = matches!(
                &block.terminator,
                Terminator::Match {
                    scrutinee: Operand::Place(scrutinee),
                    ..
                } if scrutinee == mention
            );
            // A branch reads a field of the element, as an assignment does.
            let tested =
                mention != root(mention) && matches!(&block.terminator, Terminator::Branch { .. });
            match sources.get(root(mention)) {
                Some((_, false)) if tested => {
                    lends.insert(root(mention).to_string());
                    reads.insert(root(mention).to_string());
                }
                Some((_, true)) if tested => {
                    accesses.insert(root(mention).to_string());
                    projects.insert(root(mention).to_string());
                }
                Some((_, false)) if matched && mention == root(mention) => {
                    lends.insert(mention.to_string());
                    reads.insert(mention.to_string());
                }
                Some((_, true)) if matched && mention == root(mention) => {
                    rebuilt.insert(mention.to_string());
                }
                Some(_) => {
                    rejected.insert(root(mention).to_string());
                }
                None => {}
            }
        }
    }
    let repeated = repeated_blocks(function);
    let in_loops = function
        .blocks
        .iter()
        .filter(|block| repeated.contains(block.label.as_str()))
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan { loan, .. }
            | Instruction::ReborrowElement { loan, .. } => Some(loan.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let mut uses = sources
        .into_iter()
        .filter(|(loan, _)| !rejected.contains(loan))
        .filter(|(loan, (_, mutable))| !(*mutable && reads.contains(loan)))
        // A loan lent only to method calls may also read and write its
        // place: a record's words are copied out for the call. A place
        // inside a lent one is read and written in the lent box.
        .filter(|(loan, _)| {
            accesses.contains(loan) != lends.contains(loan)
                || (lends.contains(loan) && !whole.contains(loan))
                || (calls.contains(loan) && !lends.contains(loan))
                || rebuilt.contains(loan)
        })
        .map(|(loan, (_, mutable))| {
            let calls = calls.contains(&loan);
            let lends = calls || lends.contains(&loan) || rebuilt.contains(&loan);
            let projects = projects.contains(&loan);
            let replaces = mutable && whole.contains(&loan) && !loaded.contains(&loan);
            let keeps = !replaced.contains(&loan);
            let parent = parents.get(&loan).cloned();
            let settles = mutable && in_loops.contains(loan.as_str());
            (
                loan,
                LoanUse {
                    lends,
                    projects,
                    replaces,
                    keeps,
                    mutable,
                    settles,
                    parent,
                },
            )
        })
        .collect::<HashMap<_, _>>();
    // A nested selection is followed only from a parent that lends its box.
    loop {
        let orphans = uses
            .iter()
            .filter(|(_, usage)| {
                usage.parent.as_ref().is_some_and(|parent| {
                    !uses
                        .get(parent)
                        .is_some_and(|parent| parent.lends && (parent.mutable || !usage.mutable))
                })
            })
            .map(|(loan, _)| loan.clone())
            .collect::<Vec<_>>();
        if orphans.is_empty() {
            break;
        }
        for orphan in orphans {
            uses.remove(&orphan);
        }
    }
    // A temporary lent to a method call is one only while its loan is
    // followed: the call takes it as any other receiver otherwise.
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::Lend { place, temp, .. } = instruction {
                if call_temps.contains(temp) && uses.contains_key(place) {
                    lend_temps.insert(temp.clone());
                }
            }
        }
    }
    (uses, lend_temps)
}

/// The labels of the blocks of `function` that lie on a cycle.
fn repeated_blocks(function: &MirFunction) -> HashSet<&str> {
    let nodes = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), ()))
        .collect::<HashMap<_, _>>();
    let edges = function
        .blocks
        .iter()
        .map(|block| {
            let next = direct_terminator_successors(&block.terminator);
            (block.label.as_str(), next)
        })
        .collect::<HashMap<_, _>>();
    super::list_snapshots::strongly_connected(&nodes, &edges)
        .into_iter()
        .filter(|part| part.len() > 1 || part.iter().any(|label| edges[label].contains(label)))
        .flatten()
        .collect()
}

/// Whether a lend to `temp` leaves what it lends in its place: a collection
/// is in a box of its own, and an inline lend names the object's bytes. The
/// runtime takes any other value out, which may move the element.
fn lends_in_place(function: &MirFunction, temp: &str) -> bool {
    is_inline_lend_temp(temp)
        || function.local_types.iter().any(|local| {
            local.name == temp
                && matches!(
                    &local.ty,
                    Type::Named(name, _)
                        if matches!(name.as_str(), "list" | "dict" | "set" | "Array")
                )
        })
}

/// The reborrows of a field of a loan's place that only nested element
/// loans select from, as `contact.points` is in `contact.points[k].x += 1`
/// for `contact in mut contacts`: each loan, its parent, and whether it may
/// change its place. So the field is a list, and nothing takes it out.
fn selected_fields(function: &MirFunction) -> Vec<(&str, &str, bool)> {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let mut found = instructions()
        .filter_map(|instruction| match instruction {
            Instruction::Reborrow {
                loan,
                parent,
                projection,
                mutable,
                ..
            } if !projection.is_empty() => Some((loan.as_str(), parent.as_str(), *mutable)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if found.is_empty() {
        return found;
    }
    let mut selecting = HashSet::new();
    let mut elsewhere = HashSet::new();
    for instruction in instructions() {
        let allowed = match instruction {
            Instruction::ReborrowElement { parent, .. } => {
                selecting.insert(parent.as_str());
                Some(parent)
            }
            Instruction::EndLoan { loan } => Some(loan),
            Instruction::ReadLoan { target, loan } if is_view_local(target) => {
                selecting.insert(loan.as_str());
                Some(loan)
            }
            _ => None,
        };
        let mut mentions = Vec::new();
        instruction_place_mentions(instruction, &mut mentions);
        if let Instruction::Assign { target, .. } = instruction {
            mentions.push(target);
        }
        elsewhere.extend(
            mentions
                .into_iter()
                .filter(|mention| allowed.map(String::as_str) != Some(*mention))
                .map(root),
        );
    }
    for block in &function.blocks {
        elsewhere.extend(
            terminator_place_mentions(&block.terminator)
                .into_iter()
                .map(root),
        );
    }
    found.retain(|(loan, ..)| selecting.contains(loan) && !elsewhere.contains(loan));
    found
}

fn root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

/// Whether `instruction` loads each value it names, so a loan of a plain
/// record it names may give the record's words from where the list keeps
/// them. A `Retain` counts no reference for a record.
fn reads_record_words(instruction: &Instruction) -> bool {
    match instruction {
        Instruction::Retain { .. } => true,
        Instruction::Assign { value, .. } => match value {
            Rvalue::Call { args, .. } => args.iter().all(|arg| arg.writeback_place.is_none()),
            Rvalue::Use(_)
            | Rvalue::Binary { .. }
            | Rvalue::Construct { .. }
            | Rvalue::EnumVariant { .. }
            | Rvalue::TupleLiteral { .. } => true,
            _ => false,
        },
        _ => false,
    }
}

/// The followed loans among `uses` that only lend the box a list of boxes
/// keeps one whole element in: a read-only loan of `list[i]` on a local
/// list, lent or passed on as it is. `boxed` says whether the local and
/// the loan hold a list native code follows and a box (see
/// `FunctionCompiler::begin_native_element_loan`, which follows such a
/// loan to the element's slot).
///
/// In a list that keeps its elements in boxes, such a loan finds its box
/// with one bound check, which stops the program when it fails, and each
/// use reads that box. So it never takes the runtime walk, the one way a
/// read-only loan may move a list's elements: by counting a miss, or by
/// taking an element out for a lend. A loan another selection begins on
/// may still take that walk from the list's root, so it is left out.
pub(super) fn box_lending_loans(
    function: &MirFunction,
    uses: &HashMap<String, LoanUse>,
    boxed: impl Fn(&str, &str) -> bool,
) -> HashSet<String> {
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    // A temporary a lend fills holds a box that is not the local's own.
    let lent = instructions()
        .filter_map(|instruction| match instruction {
            Instruction::Lend { temp, .. } => Some(temp.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let mut found = HashSet::new();
    for instruction in instructions() {
        let Instruction::BeginElementLoan {
            loan,
            source,
            projection,
            mutable: false,
            ..
        } = instruction
        else {
            continue;
        };
        let lends = uses.get(loan).is_some_and(|usage| {
            !usage.mutable
                && usage.keeps
                && usage.parent.is_none()
                && (usage.lends || usage.projects)
        });
        if lends
            && projection.is_empty()
            && !source.contains(['.', '['])
            && !lent.contains(source.as_str())
            && boxed(source, loan)
        {
            found.insert(loan.clone());
        }
    }
    for instruction in instructions() {
        if let Instruction::ReborrowElement { parent, .. } | Instruction::Reborrow { parent, .. } =
            instruction
        {
            found.remove(parent);
        }
    }
    found
}

/// The parameters of `module`'s functions that a direct call may pass an
/// element a list keeps in place as the element's bytes, with no box of
/// its own, by function and position, each with the fields its function
/// reads. Such a parameter is borrowed, its type is a class with no type
/// parameters, and every mention of it reads one scalar field of it into
/// a local, alone or as the operand of arithmetic, a comparison, or a
/// cast: the call passes a stand-in for the element's box whose layout
/// check holds (see `begin_native_element_loan`), so each read takes the
/// way that reads the field where it lies, and nothing else in the body
/// reaches the stand-in. A function that stores, returns, or passes its
/// parameter on, or reads anything but a scalar field of it, has none.
pub(super) fn block_params(
    module: &MirModule,
    classes: &HashMap<String, MirClass>,
) -> HashMap<(String, usize), BlockParam> {
    let mut params = HashMap::new();
    for function in module.functions.iter().filter(|f| f.receiver.is_none()) {
        for (index, param) in function.params.iter().enumerate() {
            let class = match &param.ty {
                Type::Named(name, args) if args.is_empty() => classes.get(name),
                _ => None,
            };
            let Some(class) = class.filter(|class| class.type_params.is_empty()) else {
                continue;
            };
            if param.passing != MirReceiverKind::Borrow {
                continue;
            }
            if let Some(fields) = block_param_fields(function, &param.name, class, classes) {
                let class = class.name.clone();
                params.insert((function.name.clone(), index), BlockParam { class, fields });
            }
        }
    }
    params
}

/// A parameter of [`block_params`]: its class, and the fields its function
/// reads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct BlockParam {
    pub(super) class: String,
    pub(super) fields: Vec<String>,
}

/// The scalar fields of `class` that `function` reads of its parameter
/// `param`, or `None` when it mentions the parameter any other way (see
/// [`block_params`]).
fn block_param_fields(
    function: &MirFunction,
    param: &str,
    class: &MirClass,
    classes: &HashMap<String, MirClass>,
) -> Option<Vec<String>> {
    let scalar_field = |place: &str| {
        let (_, field) = place.split_once('.')?;
        let scalar = !field.contains('.')
            && class.fields.iter().any(|candidate| {
                candidate.name == field
                    && matches!(
                        super::direct_type(&candidate.ty, classes),
                        Some(DirectType::Scalar(_))
                    )
            });
        scalar.then(|| field.to_string())
    };
    let mut fields = Vec::new();
    for block in &function.blocks {
        // A branch on a field, or its return, reads it as an assignment
        // does.
        let read = match &block.terminator {
            Terminator::Branch {
                condition: operand, ..
            }
            | Terminator::Return(operand) => match operand {
                Operand::Place(place) | Operand::MovePlace(place) => Some(place.as_str()),
                _ => None,
            },
            _ => None,
        };
        for place in terminator_place_mentions(&block.terminator) {
            if root(place) == param {
                fields.push(scalar_field(place).filter(|_| read == Some(place))?);
            }
        }
        for instruction in &block.instructions {
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::Assign { target, .. } = instruction {
                if root(target) == param {
                    return None;
                }
            }
            mentions.retain(|place| root(place) == param);
            if mentions.is_empty() {
                continue;
            }
            let reads = matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Use(_)
                        | Rvalue::Binary { .. }
                        | Rvalue::Unary { .. }
                        | Rvalue::Cast { .. },
                    ..
                }
            );
            if !reads {
                return None;
            }
            for place in mentions {
                fields.push(scalar_field(place)?);
            }
        }
    }
    fields.sort();
    fields.dedup();
    Some(fields)
}

/// The followed element loans of `function` whose every use, besides its
/// beginning and end, passes the loan whole to a parameter of
/// [`block_params`] in a call by name, with the classes of those
/// parameters and the fields they read. A loan passed to parameters of
/// two classes names both.
pub(super) fn block_passed_loans(
    function: &MirFunction,
    uses: &HashMap<String, LoanUse>,
    params: &HashMap<(String, usize), BlockParam>,
) -> HashMap<String, BlockParam> {
    let mut fields = HashMap::<String, BlockParam>::new();
    let mut refused = HashSet::<&str>::new();
    let followed = |place: &str| uses.contains_key(root(place));
    for block in &function.blocks {
        for place in terminator_place_mentions(&block.terminator) {
            if followed(place) {
                refused.insert(root(place));
            }
        }
        for instruction in &block.instructions {
            if matches!(
                instruction,
                Instruction::BeginElementLoan { .. } | Instruction::EndLoan { .. }
            ) {
                continue;
            }
            if let Instruction::Assign {
                target,
                value:
                    Rvalue::Call {
                        callee: CallTarget::Name(name),
                        args,
                        type_args,
                    },
            } = instruction
            {
                if followed(target) {
                    refused.insert(root(target));
                }
                for (index, arg) in args.iter().enumerate() {
                    let loan = match &arg.value {
                        Operand::Place(place) | Operand::MovePlace(place) if followed(place) => {
                            place.as_str()
                        }
                        _ => continue,
                    };
                    let read = params.get(&(name.clone(), index)).filter(|_| {
                        type_args.is_empty()
                            && arg.writeback_place.is_none()
                            && matches!(&arg.value, Operand::Place(place) if place == loan)
                    });
                    match read {
                        Some(read) => {
                            let passed = fields.entry(loan.to_string()).or_default();
                            if passed.fields.is_empty() && passed.class.is_empty() {
                                passed.class = read.class.clone();
                            } else if passed.class != read.class {
                                refused.insert(root(loan));
                            }
                            passed.fields.extend(read.fields.iter().cloned());
                        }
                        None => {
                            refused.insert(root(loan));
                        }
                    }
                }
                continue;
            }
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::Assign { target, .. } = instruction {
                mentions.push(target);
            }
            for place in mentions {
                if followed(place) {
                    refused.insert(root(place));
                }
            }
        }
    }
    fields.retain(|loan, _| !refused.contains(loan.as_str()));
    for read in fields.values_mut() {
        read.fields.sort();
        read.fields.dedup();
    }
    fields
}

/// The arguments of `instruction`'s call of a callable value that its
/// contract borrows. `local_type` gives the type of a local. A callable
/// that changes what it captures is left out.
pub(super) fn value_borrowed_operands<'f>(
    instruction: &'f Instruction,
    local_type: impl Fn(&str) -> Option<&'f Type>,
) -> Vec<&'f Operand> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee: CallTarget::Value(Operand::Place(callee)),
                args,
                ..
            },
        ..
    } = instruction
    else {
        return Vec::new();
    };
    let params = match local_type(callee) {
        Some(Type::Function { params, .. }) => params.as_slice(),
        Some(Type::Closure {
            params,
            call_kind: crate::sema::ClosureCallKind::Repeatable,
            ..
        }) => params.as_slice(),
        _ => return Vec::new(),
    };
    if params.len() != args.len() || args.iter().any(|arg| arg.name.is_some()) {
        return Vec::new();
    }
    params
        .iter()
        .zip(args)
        .filter(|(param, arg)| {
            param.passing == ReceiverKind::Borrow && arg.writeback_place.is_none()
        })
        .map(|(_, arg)| &arg.value)
        .collect()
}

/// Whether `instruction` calls a callable value.
fn calls_value(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Assign {
            value: Rvalue::Call {
                callee: CallTarget::Value(_),
                ..
            },
            ..
        }
    )
}

/// The trait object whose class `instruction` tests, or that it takes as
/// one of its class.
fn matched_trait_object(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::TraitObjectHolds {
                    value: Operand::Place(object),
                    ..
                }
                | Rvalue::TraitObjectTake {
                    value: Operand::Place(object),
                    ..
                },
            ..
        } => Some(object),
        _ => None,
    }
}

/// The loans `instruction` passes whole to parameters a function borrows,
/// when the call names nothing else a loan's list lies in: the callee
/// reaches the list only through what it is passed, so it cannot change
/// the list while it holds the element's box. Two loans of one list, as in
/// `earlier(rows[i], rows[j])`, are both read-only.
fn passed_loans<'f>(
    instruction: &'f Instruction,
    borrowed: &impl Fn(&'f Instruction) -> Vec<&'f Operand>,
    sources: &HashMap<String, (String, bool)>,
) -> Vec<&'f str> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    callee @ (CallTarget::Name(_)
                    | CallTarget::Value(_)
                    | CallTarget::Member {
                        dispatch: Some(MethodDispatch::Static { .. }),
                        ..
                    }
                    | CallTarget::TraitMember {
                        dispatch:
                            Some(MethodDispatch::Static { .. } | MethodDispatch::Candidates { .. }),
                        ..
                    }),
                ..
            },
    } = instruction
    else {
        return Vec::new();
    };
    // A method called on the element borrows the box of a read-only loan
    // only: a mutable loan's call is `called_on_loan`'s.
    let method = matches!(
        callee,
        CallTarget::Member { .. } | CallTarget::TraitMember { .. }
    );
    let passed = borrowed(instruction)
        .into_iter()
        .filter_map(|operand| match operand {
            Operand::Place(place) => sources
                .get(place.as_str())
                .map(|(source, mutable)| (place.as_str(), source.as_str(), *mutable)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut mentions = Vec::new();
    instruction_place_mentions(instruction, &mut mentions);
    let apart = |(index, &(loan, source, mutable)): (usize, &(&str, &str, bool))| {
        root(target) != source
            && !(method && mutable)
            && mentions.iter().all(|mention| root(mention) != source)
            && passed
                .iter()
                .enumerate()
                .all(|(other, &(name, from, changes))| {
                    other == index || name != loan && (from != source || !mutable && !changes)
                })
    };
    if !passed.iter().enumerate().all(apart) {
        return Vec::new();
    }
    passed.into_iter().map(|(loan, ..)| loan).collect()
}

/// Whether `instruction` calls a method on the loan `loan`, which lends the
/// element's box to the method. Such a call names the loan as the receiver
/// and as the receiver's place.
fn dispatches_on_loan(instruction: &Instruction, loan: &str) -> bool {
    matches!(
        instruction,
        Instruction::Assign {
            value: Rvalue::Call {
                callee: CallTarget::TraitMember {
                    object: Operand::Place(object),
                    dispatch:
                        Some(MethodDispatch::Static { .. } | MethodDispatch::Candidates { .. }),
                    ..
                } | CallTarget::Member {
                    object: Operand::Place(object),
                    dispatch: Some(MethodDispatch::Static { .. }),
                    ..
                },
                ..
            },
            ..
        } if object == loan
    )
}

/// The loan `instruction` adds to as the receiver of a runtime operation,
/// as `rows[i].append(x)` adds to the loan of `rows[i]`, when the call
/// names the loan nowhere else: the operation changes the element's box
/// where its list keeps it.
fn added_receiver_loan<'f>(
    instruction: &'f Instruction,
    sources: &HashMap<String, (String, bool)>,
) -> Option<&'f str> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op,
                        receiver: Some(Operand::Place(receiver)),
                        receiver_place: Some(place),
                    },
                args,
                ..
            },
    } = instruction
    else {
        return None;
    };
    let (source, _) = sources.get(receiver.as_str())?;
    let names_loan = |place: &str| [receiver.as_str(), source.as_str()].contains(&root(place));
    (receiver == place
        && super::adds_to_receiver_in_place(*op)
        && !names_loan(target)
        && args.iter().all(|arg| {
            arg.writeback_place.is_none()
                && !matches!(
                    &arg.value,
                    Operand::Place(place) | Operand::MovePlace(place) if names_loan(place)
                )
        }))
    .then_some(receiver.as_str())
}

/// Whether the `Lend` at `index` lends `loan`'s place to one runtime
/// operation, as a field lend does (see `classes::field_lend_temps`):
/// before its `EndLend`, only that operation, with `temp` as its receiver,
/// and facts about `temp` name `temp`, the loan, or its list's root.
fn lends_to_one_operation(
    instructions: &[Instruction],
    index: usize,
    temp: &str,
    loan: &str,
    source: &str,
) -> bool {
    let end = instructions[index + 1..].iter().position(
        |later| matches!(later, Instruction::EndLend { temp: ended, .. } if ended == temp),
    );
    let Some(end) = end else {
        return false;
    };
    let body = &instructions[index + 1..index + 1 + end];
    // A call that keeps the box in its slot is one too.
    let changes = |instruction: &Instruction| {
        is_held_temp(temp)
            && matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Name(_),
                        ..
                    },
                    ..
                }
            )
    };
    let receives = |instruction: &Instruction| {
        changes(instruction)
            || (receives_lent_field(instruction, temp, loan)
                && receives_lent_field(instruction, temp, source))
    };
    let calls = body
        .iter()
        .filter(|instruction| receives(instruction))
        .count();
    let rest_stays_away = body.iter().all(|instruction| {
        receives(instruction)
            || matches!(
                instruction,
                Instruction::IndexInRange { list, index }
                    if list == temp && ![temp, loan, source].contains(&root(index))
            )
    });
    calls == 1 && rest_stays_away
}

/// The loan `instruction` calls a method on, as `items[i].grow(1)` calls a
/// trait method an impl gives the element's class, when the call names
/// the loan and its list's root nowhere else. The method reaches the list
/// only through its receiver, so the element stays where the loan found
/// it.
fn called_on_loan<'f>(
    instruction: &'f Instruction,
    sources: &HashMap<String, (String, bool)>,
) -> Option<&'f str> {
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: Operand::Place(receiver),
                        receiver_place,
                        dispatch: Some(MethodDispatch::Static { .. }),
                        ..
                    }
                    | CallTarget::TraitMember {
                        object: Operand::Place(receiver),
                        receiver_place,
                        dispatch:
                            Some(MethodDispatch::Static { .. } | MethodDispatch::Candidates { .. }),
                        ..
                    },
                args,
                ..
            },
    } = instruction
    else {
        return None;
    };
    let (source, _) = sources.get(receiver.as_str())?;
    let names = |place: &str| [receiver.as_str(), source.as_str()].contains(&root(place));
    (receiver_place
        .as_ref()
        .is_none_or(|place| place == receiver)
        && !names(target)
        && args.iter().all(|arg| {
            arg.writeback_place.is_none()
                && !matches!(
                    &arg.value,
                    Operand::Place(place) | Operand::MovePlace(place) if names(place)
                )
        }))
    .then_some(receiver.as_str())
}

/// The method the `Lend` at `index` lends `loan`'s place to, when it lends
/// it to one method call and nothing else: before its `EndLend`, only a
/// call of a method the receiver's type picks, with `temp` as its
/// receiver, names `temp`, the loan, or its list's root. The method
/// reaches the list only through its receiver, so the element stays where
/// the loan found it.
fn lends_to_one_method_call<'f>(
    instructions: &'f [Instruction],
    index: usize,
    temp: &str,
    loan: &str,
    source: &str,
) -> Option<&'f str> {
    let Some(Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: Operand::Place(receiver),
                        receiver_place,
                        dispatch: Some(MethodDispatch::Static { function }),
                        ..
                    },
                args,
                ..
            },
    }) = instructions.get(index + 1)
    else {
        return None;
    };
    let ended = matches!(
        instructions.get(index + 2),
        Some(Instruction::EndLend { temp: ended, .. }) if ended == temp
    );
    let names = |place: &str| [temp, loan, source].contains(&root(place));
    (ended
        && receiver == temp
        && receiver_place.as_deref().is_none_or(|place| place == temp)
        && !names(target)
        && args.iter().all(|arg| {
            arg.writeback_place.is_none()
                && !matches!(
                    &arg.value,
                    Operand::Place(place) | Operand::MovePlace(place) if names(place)
                )
        }))
    .then_some(function.as_str())
}

/// The `mut self` methods of `module` that hand back the receiver box they
/// were given: nothing in them names the whole receiver but calls of such
/// methods on it. A caller may give one the reference a list holds of an
/// element's box and find the box in its slot afterwards. Any other
/// method may release its receiver's box, as one that assigns `self` does.
pub(super) fn receiver_keepers(
    module: &MirModule,
    method_receivers: &HashMap<String, Option<MirReceiverKind>>,
) -> HashSet<String> {
    keepers_lending_to(module, method_receivers, true)
}

/// The [`receiver_keepers`] that also lend their whole receiver to no
/// method that only reads it: nothing in them names the receiver's box but
/// their calls of one another on it, so none reads the box's tag, and the
/// box goes back to its place as it came.
pub(super) fn receiver_shape_keepers(
    module: &MirModule,
    method_receivers: &HashMap<String, Option<MirReceiverKind>>,
) -> HashSet<String> {
    keepers_lending_to(module, method_receivers, false)
}

/// The `mut self` methods that name their whole receiver only to call one
/// another on it, or, when `readers`, methods that only read it.
fn keepers_lending_to(
    module: &MirModule,
    method_receivers: &HashMap<String, Option<MirReceiverKind>>,
    readers: bool,
) -> HashSet<String> {
    let mutable =
        |name: &str| method_receivers.get(name) == Some(&Some(MirReceiverKind::BorrowMut));
    let mut keepers = module
        .functions
        .iter()
        .filter(|function| mutable(&function.name))
        .map(|function| function.name.clone())
        .collect::<HashSet<_>>();
    loop {
        let dropped = module
            .functions
            .iter()
            .filter(|function| keepers.contains(&function.name))
            .filter(|function| {
                function.blocks.iter().any(|block| {
                    block.instructions.iter().any(|instruction| {
                        !keeps_whole_receiver(instruction, &keepers, method_receivers, readers)
                    }) || names_whole_receiver(&block.terminator)
                })
            })
            .map(|function| function.name.clone())
            .collect::<Vec<_>>();
        if dropped.is_empty() {
            return keepers;
        }
        for name in dropped {
            keepers.remove(&name);
        }
    }
}

/// Whether the MIR node `node` names the whole receiver, `self`, rather
/// than a place inside it.
fn names_whole_receiver(node: &impl std::fmt::Debug) -> bool {
    format!("{node:?}").contains("\"self\"")
}

/// Whether `instruction` leaves the box of the receiver `self` where it
/// is: it names no whole receiver, or calls a method on it that only reads
/// it or is one of `keepers`.
fn keeps_whole_receiver(
    instruction: &Instruction,
    keepers: &HashSet<String>,
    method_receivers: &HashMap<String, Option<MirReceiverKind>>,
    readers: bool,
) -> bool {
    if !names_whole_receiver(instruction) {
        return true;
    }
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: Operand::Place(receiver),
                        receiver_place,
                        dispatch: Some(MethodDispatch::Static { function }),
                        ..
                    },
                args,
                ..
            },
    } = instruction
    else {
        return false;
    };
    let keeps = keepers.contains(function)
        || (readers && method_receivers.get(function) == Some(&Some(MirReceiverKind::Borrow)));
    keeps
        && receiver == "self"
        && receiver_place
            .as_deref()
            .is_none_or(|place| place == "self")
        && target != "self"
        && !names_whole_receiver(args)
}

/// An element loan generated code followed when it began.
#[derive(Clone, Debug)]
pub(super) struct NativeLoan {
    /// The address of the loan's place, or 0 when generated code could not
    /// follow the loan.
    address: Var,
    target: LoanTarget,
}

/// A `mut self` method call in progress on a followed loan of a box slot
/// (see `begin_native_element_call`).
#[derive(Clone, Debug)]
pub(super) struct ElementCall {
    /// The receiver: the box in the slot, or the reference a missed loan
    /// loaded.
    receiver: Val,
    /// The reference a missed loan loaded, or 0.
    owned: Val,
    /// The variable that holds the slot's address, 0 when the loan missed.
    slot: Var,
    /// Whether the method being compiled took the receiver's box.
    handed_over: bool,
}

/// A lend of a plain record to a method call in progress: the variable
/// that holds the record's address, 0 when the loan missed, and the
/// record's leaves.
#[derive(Clone, Debug)]
pub(super) struct RecordLend {
    address: Var,
    leaves: Vec<PlainLeaf>,
}

#[derive(Clone, Debug)]
enum LoanTarget {
    /// A place the loan reads and writes.
    Place(LoanPlace),
    /// A box slot at the address, which the loan lends: an element of a
    /// list of boxes, or a field box of a class element.
    Slot,
    /// The `list` value of a dict entry, in the runtime value at the
    /// address, which the loan only appends scalars to (see
    /// [`push_entry_loans`]).
    EntryList,
    /// The value of a dict entry, at the address, which a local holds while
    /// the loan lives (see `native_codegen_entry_boxes.rs`).
    HeldEntry,
}

#[derive(Clone, Debug)]
enum LoanPlace {
    /// A scalar element of a list that keeps its elements unboxed, at the
    /// address.
    Scalar(ScalarElement),
    /// A scalar or plain-record place inside a class element kept in place:
    /// the leaves of the place, in the block at the address.
    Leaves(Vec<PlainLeaf>),
    /// A plain record a list keeps in place, or a scalar or plain-record
    /// place inside one: the leaves of the place, in the element at the
    /// address.
    Record {
        record: PlainRecord,
        leaves: Vec<PlainLeaf>,
    },
    /// The `int64` value of a dict entry, in the runtime value at the
    /// address (see `aura_direct_map_value_slot`).
    MapValue,
    /// The tuple of scalars a dict entry holds, in the runtime value at
    /// the address, which is read and written an element at a time (see
    /// `native_codegen_scalar_tuples.rs`).
    MapTuple,
    /// Scalar and plain-record fields of the class instance a dict entry
    /// holds, in the instance's block at the address: the leaves of one
    /// such field, or none for the loan itself, which is named only through
    /// its fields (see [`field_entry_loans`]).
    Fields(Vec<PlainLeaf>),
}

impl NativeLoan {
    /// The address of the entry's list when the loan is of a dict entry
    /// it only appends to.
    pub(super) fn entry_list(&self) -> Option<Var> {
        matches!(self.target, LoanTarget::EntryList).then_some(self.address)
    }

    /// The address of the entry's value when it is a tuple of scalars.
    fn entry_tuple(&self) -> Option<Var> {
        matches!(self.target, LoanTarget::Place(LoanPlace::MapTuple)).then_some(self.address)
    }
}

/// `xs.append(x)` of a scalar through a loan, as its four instructions
/// lower it: a mutable `Lend` of the loan, the push on the lent temporary,
/// the `EndLend`, and the `Eval` of the push's unit result. Gives the loan
/// when `instructions` start with them.
fn scalar_push(instructions: &[Instruction]) -> Option<&str> {
    let [Instruction::Lend {
        place,
        temp,
        mutable: true,
    }, Instruction::Assign {
        target: pushed,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::PushScalar(_)),
                        receiver: Some(Operand::Place(receiver)),
                        ..
                    },
                args,
                ..
            },
    }, Instruction::EndLend {
        place: ended,
        temp: ended_temp,
        mutable: true,
    }, Instruction::Eval {
        value: Operand::Place(evaluated),
    }, ..] = instructions
    else {
        return None;
    };
    let [argument] = args.as_slice() else {
        return None;
    };
    let names_loan = matches!(
        &argument.value,
        Operand::Place(named) | Operand::MovePlace(named) if root(named) == place || named == temp
    );
    (receiver == temp
        && ended == place
        && ended_temp == temp
        && evaluated == pushed
        && !place.contains('.')
        && !names_loan)
        .then_some(place.as_str())
}

/// The mutable entry loans of `function` that only append scalars to the
/// list they reach: `match mut index.lookup(key): case Lookup.Found(ids):
/// ids.append(id)` lowers to one. Besides its beginning and its end, each
/// is named only by pushes as [`scalar_push`] reads them. Generated code
/// finds such a loan's entry once, when the loan begins, and each push
/// appends to the list there (see `aura_direct_value_slot_push_scalar`).
pub(super) fn push_entry_loans(function: &MirFunction) -> HashSet<String> {
    let mut loans = HashSet::new();
    let mut rejected = HashSet::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::BeginElementLoan {
                loan,
                projection,
                mutable,
                ..
            } = instruction
            {
                // A loan begun twice is two loans under one name.
                if !(*mutable && projection.is_empty() && loans.insert(loan.as_str())) {
                    rejected.insert(loan.as_str());
                }
            }
        }
    }
    for block in &function.blocks {
        let mut index = 0;
        while index < block.instructions.len() {
            let instruction = &block.instructions[index];
            if scalar_push(&block.instructions[index..]).is_some_and(|loan| loans.contains(loan)) {
                index += 4;
                continue;
            }
            index += 1;
            // Anything else that names a loan, besides its end, may read or
            // change the list another way.
            if matches!(instruction, Instruction::EndLoan { .. }) {
                continue;
            }
            let mut mentions = Vec::new();
            instruction_place_mentions(instruction, &mut mentions);
            if let Instruction::Assign { target, .. } = instruction {
                mentions.push(target);
            }
            rejected.extend(mentions.into_iter().map(root));
        }
        for mention in terminator_place_mentions(&block.terminator) {
            rejected.insert(root(mention));
        }
    }
    loans
        .difference(&rejected)
        .map(|loan| loan.to_string())
        .collect()
}

/// Where the list a loan selects from lies.
pub(super) enum LoanList {
    Local(String),
    /// In the box slot at the address a followed parent loan keeps, 0 when
    /// the parent missed.
    Loan(Var),
    /// In the field box at `slot` of the class instance in `root`.
    Field {
        root: String,
        slot: ClassSlot,
    },
}

/// What `aura_direct_json_node_lookup_str` answers for a value that is no
/// parsed document it reads: both low bits set, which no lent word, box, or null
/// has (the runtime's `JSON_TAPE_MISS`).
const JSON_TAPE_MISS: i64 = 3;

impl FunctionCompiler<'_> {
    /// Follows the element loan `loan`, whose view was just recorded, to its
    /// place, when the function uses the loan only as the module docs say.
    /// Returns whether it did; the probe a missed loan makes checks the
    /// selection as the loan's beginning always did.
    pub(super) fn begin_native_element_loan(
        &mut self,
        loan: &str,
    ) -> std::result::Result<bool, String> {
        let held = self.held_entry_loans.contains(loan);
        let usage = if held {
            LoanUse {
                lends: true,
                projects: false,
                replaces: false,
                keeps: true,
                mutable: true,
                settles: false,
                parent: None,
            }
        } else {
            let Some(usage) = self.native_loan_uses.get(loan).cloned() else {
                return Ok(false);
            };
            usage
        };
        let parent = match &usage.parent {
            Some(parent) => match self.native_loans.get(parent) {
                Some(NativeLoan {
                    address,
                    target: LoanTarget::Slot,
                }) => Some((parent.clone(), *address)),
                _ => return Ok(false),
            },
            None => None,
        };
        let Some(view) = self.view_places.get(loan) else {
            return Ok(false);
        };
        let [alternative] = view.alternatives.as_slice() else {
            return Ok(false);
        };
        let Some(selector) = alternative.elements.last() else {
            return Ok(false);
        };
        if (parent.is_none() && alternative.elements.len() != 1)
            || !alternative.conditions.is_empty()
            || !alternative.union_payloads.is_empty()
        {
            return Ok(false);
        }
        let place = alternative.place.clone();
        let selector = selector.clone();
        if selector.kind == DirectElementKind::Dict {
            return match parent {
                None => self.begin_native_entry_loan(loan, &usage, &place, &selector),
                Some(_) => Ok(false),
            };
        }
        let (list, list_ty) = match parent {
            Some((parent, address)) => (LoanList::Loan(address), self.local_type(&parent)?),
            None => {
                let Some(list) = self.loan_list(&place, "list")? else {
                    return Ok(false);
                };
                (list, self.type_of_place(&place)?)
            }
        };
        let Type::Named(name, args) = direct_type_to_type(&list_ty) else {
            return Ok(false);
        };
        let [element] = args.as_slice() else {
            return Ok(false);
        };
        if name != "list" {
            return Ok(false);
        }
        let loan_ty = self.local_type(loan)?;
        let replaces = usage.replaces
            && !selector.projection.is_empty()
            && matches!(loan_ty, DirectType::Opaque(_));
        let Some((target, class)) = self.loan_target(
            element,
            &selector.projection,
            &loan_ty,
            usage.lends || usage.projects || replaces,
            usage.keeps,
        )?
        else {
            return Ok(false);
        };

        let layout = aura_runtime::native_runtime::direct_list_layout();
        let flags = MemFlags::trusted();
        let address = self.declare_word_var();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        // Only a list of boxes, or a list of instances or lists that may
        // become one, gains from counting the miss.
        let promotes = !matches!(
            target,
            LoanTarget::Place(LoanPlace::Scalar(_) | LoanPlace::Record { .. })
        );
        // A loan that settles its list looks once more after it did.
        let again = (promotes && usage.settles).then(|| {
            let settled = self.declare_word_var();
            let zero = self.builder.iconst(types::I64, 0);
            self.builder.def_var(settled, zero);
            let look_block = self.builder.create_block();
            self.builder.jump(look_block, &[]);
            self.builder.switch_to_block(look_block);
            (settled, look_block)
        });
        let list_box = self.load_loan_list(&list, slow_block)?;
        let index = self.builder.use_var(selector.variable);
        let place_address = match &target {
            LoanTarget::Place(LoanPlace::MapValue | LoanPlace::MapTuple | LoanPlace::Fields(_))
            | LoanTarget::EntryList
            | LoanTarget::HeldEntry => {
                return Err(format!(
                    "direct backend followed list loan `{loan}` to a dict entry"
                ));
            }
            LoanTarget::Place(LoanPlace::Scalar(kind)) => {
                let (access, stride) = scalar_list_slot(*kind);
                let fast_block = self.builder.create_block();
                self.emit_list_access_check(list_box, access, &layout, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let position =
                    self.emit_list_view_bounds_check(list_box, index, &layout, slow_block);
                if usage.mutable {
                    self.emit_unshared_storage_check(list_box, position, slow_block);
                }
                let elements =
                    self.list_view_word(list_box, super::list_snapshots::ViewWord::Elements);
                self.scalar_list_element(elements, position, stride)
            }
            LoanTarget::Place(LoanPlace::Record { record, .. }) => {
                let fast_block = self.builder.create_block();
                self.emit_plain_list_check(list_box, record, &layout, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let position =
                    self.emit_list_view_bounds_check(list_box, index, &layout, slow_block);
                if usage.mutable {
                    self.emit_unshared_storage_check(list_box, position, slow_block);
                }
                let elements =
                    self.list_view_word(list_box, super::list_snapshots::ViewWord::Elements);
                self.scalar_list_element(elements, position, record.stride())
            }
            LoanTarget::Place(LoanPlace::Leaves(_)) | LoanTarget::Slot => {
                use aura_runtime::native_runtime::DirectListAccess;
                let stand_in = if selector.projection.is_empty() {
                    self.block_loan_stand_in(loan, &usage, element)?
                } else {
                    None
                };
                if let Some(stand_in) = stand_in {
                    self.emit_element_stand_in(
                        loan,
                        list_box,
                        index,
                        stand_in,
                        address,
                        (slow_block, join_block),
                    );
                }
                let fast_block = self.builder.create_block();
                self.emit_list_access_check(
                    list_box,
                    DirectListAccess::Boxes,
                    &layout,
                    slow_block,
                    fast_block,
                );
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let position =
                    self.emit_list_view_bounds_check(list_box, index, &layout, slow_block);
                // Another list may share the boxes since the view was last
                // refreshed, and a change in place would reach it too.
                if usage.mutable {
                    self.emit_unshared_storage_check(list_box, position, slow_block);
                }
                let elements =
                    self.list_view_word(list_box, super::list_snapshots::ViewWord::Elements);
                let element_slot = self.scalar_list_element(elements, position, 8);
                match &class {
                    None => element_slot,
                    Some(slot) => {
                        let element = self.builder.load(types::I64, flags, element_slot, 0);
                        let class_block = self.builder.create_block();
                        self.emit_class_check(element, slot.access, slow_block, class_block);
                        self.builder.switch_to_block(class_block);
                        self.builder.seal_block(class_block);
                        let block = self.class_block(element);
                        match target {
                            LoanTarget::Slot => {
                                self.builder.iadd_imm(block, i64::from(slot.offset))
                            }
                            _ => block,
                        }
                    }
                }
            }
        };
        self.builder.def_var(address, place_address);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        if let Some((settled, look_block)) = again {
            let miss_block = self.builder.create_block();
            let settle_block = self.builder.create_block();
            let looked = self.builder.use_var(settled);
            self.builder
                .brif(looked, miss_block, &[], settle_block, &[]);
            self.builder.switch_to_block(settle_block);
            self.builder.seal_block(settle_block);
            self.emit_element_path_probe(loan, Some(true))?;
            let one = self.builder.iconst(types::I64, 1);
            self.builder.def_var(settled, one);
            self.builder.jump(look_block, &[]);
            self.builder.seal_block(look_block);
            self.builder.switch_to_block(miss_block);
            self.builder.seal_block(miss_block);
        } else {
            self.emit_element_path_probe(loan, promotes.then_some(false))?;
        }
        let missed = self.builder.iconst(types::I64, 0);
        self.builder.def_var(address, missed);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.native_loans
            .insert(loan.to_string(), NativeLoan { address, target });
        Ok(true)
    }

    /// Follows `loan`, the list field at `projection` of the element that
    /// the followed loan `parent` reaches, to the field's box slot in the
    /// element's block, for the nested loans that select from it (see
    /// [`selected_fields`]). A loan that misses keeps no address, so those
    /// take the runtime walk.
    pub(super) fn begin_native_field_loan(
        &mut self,
        loan: &str,
        parent: &str,
        projection: &str,
    ) -> std::result::Result<(), String> {
        if self
            .native_loan_uses
            .get(loan)
            .is_none_or(|usage| usage.parent.as_deref() != Some(parent))
        {
            return Ok(());
        }
        let place = format!("{parent}.{projection}");
        let Some((slot, _)) = self.native_loan_projection(&place)? else {
            return Ok(());
        };
        if !matches!(slot.kind, SlotKind::Handle) {
            return Ok(());
        }
        let address = self.declare_word_var();
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let element = self.native_loan_element(parent, slow_block)?;
        self.emit_class_check(element, slot.access, slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(element);
        let field = self.builder.iadd_imm(block, i64::from(slot.offset));
        self.builder.def_var(address, field);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let missed = self.builder.iconst(types::I64, 0);
        self.builder.def_var(address, missed);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.native_loans.insert(
            loan.to_string(),
            NativeLoan {
                address,
                target: LoanTarget::Slot,
            },
        );
        Ok(())
    }

    /// Follows `loan`, which reads and writes the `int64` value of a dict
    /// entry, to the runtime value the dict keeps it in: the runtime finds
    /// the entry once, when the loan begins, and each read and write goes
    /// to it directly instead of walking the path again. A dict shared with
    /// another thread, or a missing key, takes the runtime walk as before,
    /// which reports the key.
    /// A `contains_key` test in [`fused_entry_probes`]: one probe finds the
    /// entry for the test and for the loan that follows it. The probe is
    /// the entry's slot, 1 for an entry generated code cannot follow, or 0
    /// for none.
    pub(super) fn compile_fused_entry_probe(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(probe) = self.fused_entry_probes.get(target) else {
            return Ok(None);
        };
        let (loan, mutable, lent) = (probe.loan.clone(), probe.mutable, probe.lent);
        let (zero_seeded, projected) = (probe.zero_seeded, probe.projected);
        let Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::Dict(op),
                    receiver: Some(Operand::Place(map)),
                    ..
                },
            args,
            ..
        } = value
        else {
            return Ok(None);
        };
        let tuple = self.scalar_tuples.has_loan(&loan);
        if !mutable
            && !tuple
            && self.entry_copy_loans.contains_key(&loan)
            && matches!(self.local_type(&loan)?, DirectType::Opaque(_))
        {
            return self.compile_fused_entry_copy(loan, *op, map, &args[0].value);
        }
        // The entry loans below follow a local dict, and one a field of an
        // object lends.
        if lent != self.field_lends.contains_key(map) || map.contains('.') {
            return Ok(None);
        }
        // An `int64` key is looked up as a word, any other as a box of
        // the dict's key type.
        let key_ty = match self.variable_types.get(map.as_str()) {
            Some(DirectType::Opaque(Type::Named(_, types))) if *op != DictOp::ContainsKeyInt64 => {
                types.first().cloned()
            }
            _ => None,
        };
        if (!tuple
            && !projected
            && !self.held_entry_loans.contains(&loan)
            && self.local_type(&loan)? != DirectType::Scalar(ScalarKind::Int64)
            && self.entry_class_place(&loan, None, "")?.is_none())
            || !(lent || matches!(self.loan_list(map, "dict")?, Some(LoanList::Local(_))))
            || (key_ty.is_none() && *op != DictOp::ContainsKeyInt64)
        {
            return Ok(None);
        }
        let map_box = self.load_root(map)?.values[0];
        let mutable = self.builder.iconst(types::I64, i64::from(mutable));
        // A string-keyed counter can lend its int64 directly. The
        // generic slot probe lends an entire Value, never a bare word.
        let word = key_ty.as_ref() == Some(&Type::named("str"))
            && matches!(self.variable_types.get(map.as_str()),
                Some(DirectType::Opaque(Type::Named(name, args)))
                    if name == "dict" && args.get(1) == Some(&Type::named("int64")));
        let counter = word && zero_seeded;
        let probe = self.runtime[if counter {
            RuntimeFn::MapProbeTextCounter
        } else if word {
            RuntimeFn::MapProbeTextWord
        } else {
            RuntimeFn::MapProbeSlotView
        }];
        let extra = if counter {
            &[][..]
        } else {
            std::slice::from_ref(&mutable)
        };
        let held = match self.tuple_key_words(&args[0].value)? {
            Some([key, count, kinds]) => Some(
                self.builder
                    .call(
                        self.runtime[RuntimeFn::MapProbeSlotWords],
                        &[map_box, key, count, kinds, mutable],
                    )
                    .results[0],
            ),
            None => self.call_with_held_str_key(&args[0].value, map_box, probe, extra)?,
        };
        let slot = match (held, key_ty) {
            (Some(slot), _) => slot,
            (None, None) => {
                let key = self.load_operand(&args[0].value)?;
                let probe = self.runtime[RuntimeFn::MapProbeSlotInt64];
                self.builder
                    .call(probe, &[map_box, key.values[0], mutable])
                    .results[0]
            }
            (None, Some(key_ty)) => {
                let key_ty = ensure_direct_type(&key_ty, &self.classes, "dict key")?;
                let key = self.load_operand_as_opaque_direct(&args[0].value, &key_ty)?;
                if word {
                    let (ptr, len) = self.str_box_words(key.values[0]);
                    let arguments = [map_box, ptr, len, mutable];
                    self.builder
                        .call(probe, &arguments[..3 + extra.len()])
                        .results[0]
                } else {
                    let probe = self.runtime[RuntimeFn::MapProbeSlot];
                    self.builder
                        .call(probe, &[map_box, key.values[0], mutable])
                        .results[0]
                }
            }
        };
        let variable = self.declare_word_var();
        let followed = self.slot_after_lend(map, slot);
        self.builder.def_var(variable, followed);
        self.fused_entry_slots.insert(loan, (variable, word));
        let found = self.builder.icmp_imm(IntCC::NotEqual, slot, 0);
        Ok(Some(ValueRef {
            values: vec![self.builder.uextend(types::I64, found)],
            ty: DirectType::Scalar(ScalarKind::Bool),
        }))
    }

    /// A fused `contains_key` test whose loan is only read: the test copies
    /// the entry's value into a box, or null when the key is missing, as
    /// `get` does, and the loan's reads take that box (see
    /// [`entry_copy_loans`]). The copy is the one each read's walk would
    /// have made; the loan's `EndLoan` releases it.
    fn compile_fused_entry_copy(
        &mut self,
        loan: String,
        op: DictOp,
        map: &str,
        key: &Operand,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let dict_root = root(map);
        // A lookup slot may hold a value's address rather than a box.
        if self.view_places.contains_key(dict_root)
            || self.lookup_slots.contains(dict_root)
            || self.lent_places.contains(dict_root)
        {
            return Ok(None);
        }
        let field = if dict_root == map {
            None
        } else {
            match self.loan_list(map, "dict")? {
                Some(field @ LoanList::Field { .. }) => Some(field),
                _ => return Ok(None),
            }
        };
        // A loan only `json.as_int`, `json.as_float`, or `json.as_bool`
        // reads may hold the found value's address instead of a copy (see
        // [`lent_entry_copy_loans`]).
        let lend = field.is_none() && self.lent_entry_copies.contains(&loan);
        // A loan only borrowers read takes a box that reads the found
        // value in place (see [`shadow_entry_copy_loans`]).
        let shadow = !lend && self.shadow_entry_copies.contains(&loan);
        // A loop that walks the dict's entries tests the entry it is at.
        let walked_slot = match key {
            Operand::Place(place) => self
                .key_loop_keys
                .get(place.as_str())
                .map(|list| self.key_loops[list].1),
            _ => None,
        };
        // The key's word, or the type of the key whose box is loaded where
        // the lookup needs it.
        enum KeyArg {
            Word(Val),
            Typed(DirectType),
        }
        let (find, key_arg) = if let Some(slot) = walked_slot {
            if !shadow || field.is_some() || op != DictOp::ContainsKey {
                return Err(format!(
                    "direct backend cannot walk the entries of `{map}` for loan `{loan}`"
                ));
            }
            (
                RuntimeFn::MapShadowAt,
                KeyArg::Word(self.builder.use_var(slot)),
            )
        } else if op == DictOp::ContainsKeyInt64 {
            (
                if lend {
                    RuntimeFn::MapGetInt64Lent
                } else if shadow {
                    RuntimeFn::MapGetInt64Shadow
                } else {
                    RuntimeFn::MapGetInt64Payload
                },
                KeyArg::Word(self.load_operand(key)?.values[0]),
            )
        } else {
            let map_ty = direct_type_to_type(&self.type_of_place(map)?);
            let Type::Named(_, types) = map_ty else {
                return Err(format!("direct backend has no dict type for `{map}`"));
            };
            let key_ty = ensure_direct_type(&types[0], &self.classes, "dict key")?;
            (
                if lend {
                    RuntimeFn::MapGetScalarLent
                } else if shadow && field.is_none() && self.node_read_loans.contains(&loan) {
                    // A node read takes a tape node's address where the
                    // dict reads a parsed document (see `shadow_reads`).
                    RuntimeFn::MapGetNodeShadow
                } else if shadow {
                    RuntimeFn::MapGetShadow
                } else {
                    RuntimeFn::MapGetPayload
                },
                KeyArg::Typed(key_ty),
            )
        };
        if lend {
            self.lent_fused_copies.insert(loan.clone());
        }
        if shadow {
            self.shadow_fused_copies.insert(loan.clone());
        }
        let copy = match field {
            None => {
                let map_box = self.load_root(map)?.values[0];
                if find == RuntimeFn::MapGetNodeShadow {
                    // A payload read finds a node's text through the dict.
                    self.builder.def_var(self.node_read_maps[&loan], map_box);
                }
                // A `str` parameter held as words is looked up from its
                // bytes in a parsed document, so no box is made for it; any
                // other dict answers `JSON_TAPE_MISS`, and the key's box is
                // looked up as usual.
                let by_words = matches!(
                    find,
                    RuntimeFn::MapGetScalarLent | RuntimeFn::MapGetNodeShadow
                );
                let words = match key_arg {
                    KeyArg::Typed(_) if by_words => self.str_slot_words(key),
                    _ => None,
                };
                let join_block = self.builder.create_block();
                self.builder.append_block_param(join_block, types::I64);
                if let Some((ptr, len)) = words {
                    let found = self
                        .builder
                        .call(
                            self.runtime[RuntimeFn::JsonNodeLookupStr],
                            &[map_box, ptr, len],
                        )
                        .results[0];
                    let missed = self.builder.icmp_imm(IntCC::Equal, found, JSON_TAPE_MISS);
                    let slow_block = self.builder.create_block();
                    self.builder
                        .brif(missed, slow_block, &[], join_block, &[found]);
                    self.builder.switch_to_block(slow_block);
                    self.builder.seal_block(slow_block);
                }
                let key = match key_arg {
                    KeyArg::Word(key) => key,
                    KeyArg::Typed(key_ty) => {
                        self.load_operand_as_opaque_direct(key, &key_ty)?.values[0]
                    }
                };
                let found = self
                    .builder
                    .call(self.runtime[find], &[map_box, key])
                    .results[0];
                self.builder.jump(join_block, &[found]);
                self.builder.switch_to_block(join_block);
                self.builder.seal_block(join_block);
                self.builder.block_params(join_block)[0]
            }
            // A field of an instance kept in place is read where it lies;
            // any other instance gives the field's value to the lookup.
            Some(field) => {
                let key = match key_arg {
                    KeyArg::Word(key) => key,
                    KeyArg::Typed(key_ty) => {
                        self.load_operand_as_opaque_direct(key, &key_ty)?.values[0]
                    }
                };
                let slow_block = self.builder.create_block();
                let join_block = self.builder.create_block();
                self.builder.append_block_param(join_block, types::I64);
                let map_box = self.load_loan_list(&field, slow_block)?;
                let copy = self
                    .builder
                    .call(self.runtime[find], &[map_box, key])
                    .results[0];
                self.builder.jump(join_block, &[copy]);
                self.builder.switch_to_block(slow_block);
                self.builder.seal_block(slow_block);
                let baseline = self.layout_scratch.clone();
                let map_value = self.load_place(map)?;
                // The field's value may be a copy this read frees, so the
                // slow read copies the found value too.
                let slow_find = match find {
                    RuntimeFn::MapGetShadow => RuntimeFn::MapGetPayload,
                    RuntimeFn::MapGetInt64Shadow => RuntimeFn::MapGetInt64Payload,
                    find => find,
                };
                let copy = self
                    .builder
                    .call(self.runtime[slow_find], &[map_value.values[0], key])
                    .results[0];
                // A field's value this read loaded is released here, in the
                // block that loaded it.
                self.release_temporary_owned_since(&baseline);
                self.builder.jump(join_block, &[copy]);
                self.builder.switch_to_block(join_block);
                self.builder.seal_block(join_block);
                self.builder.block_params(join_block)[0]
            }
        };
        let variable = self.declare_word_var();
        self.builder.def_var(variable, copy);
        self.fused_entry_copies.insert(loan, variable);
        let found = self.builder.icmp_imm(IntCC::NotEqual, copy, 0);
        Ok(Some(ValueRef {
            values: vec![self.builder.uextend(types::I64, found)],
            ty: DirectType::Scalar(ScalarKind::Bool),
        }))
    }

    /// Begins `d[k]`, a checked entry loan with no `contains_key` test
    /// before it, whose every read borrows the value, as the fused test
    /// does: a shadow box reads the value where the dict keeps it, and a
    /// missing key takes the runtime probe, which reports it. Returns false
    /// when the loan takes the usual path.
    pub(super) fn begin_shadow_entry_loan(
        &mut self,
        loan: &str,
        source: &str,
        selector: &Operand,
    ) -> std::result::Result<bool, String> {
        if !self.shadow_entry_copies.contains(loan) || self.fused_entry_copies.contains_key(loan) {
            return Ok(false);
        }
        let map_ty = direct_type_to_type(&self.type_of_place(source)?);
        let Type::Named(_, types) = &map_ty else {
            return Ok(false);
        };
        let op = match types.first() {
            Some(Type::Named(name, args)) if name == "int64" && args.is_empty() => {
                DictOp::ContainsKeyInt64
            }
            _ => DictOp::ContainsKey,
        };
        let Some(found) = self.compile_fused_entry_copy(loan.to_string(), op, source, selector)?
        else {
            return Ok(false);
        };
        let missing_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder
            .brif(found.values[0], join_block, &[], missing_block, &[]);
        self.builder.switch_to_block(missing_block);
        self.builder.seal_block(missing_block);
        let baseline = self.layout_scratch.clone();
        self.emit_element_path_probe(loan, None)?;
        self.release_temporary_owned_since(&baseline);
        self.builder.jump(join_block, &[]);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        // Reads go through the copy, as for a fused test's loan.
        self.view_places.remove(loan);
        Ok(true)
    }

    /// A read of a loan [`compile_fused_entry_copy`] copied for: the copy
    /// itself when it is the loan's one read, which owns it from then on,
    /// or a new reference to it.
    pub(super) fn take_fused_entry_copy(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(&variable) = self.fused_entry_copies.get(place) else {
            return Ok(None);
        };
        let copy = self.builder.use_var(variable);
        let ty = direct_type_to_type(&self.local_type(place)?);
        if self.lent_fused_copies.contains(place) || self.shadow_fused_copies.contains(place) {
            // The scalar accessor that reads it reads a lent value where it
            // lies, and the loan's end releases a copy. A borrower reads a
            // shadow box, which the loan's end takes back.
            return Ok(Some(ValueRef {
                values: vec![copy],
                ty: DirectType::Opaque(ty),
            }));
        }
        let read = if self.entry_copy_loans.get(place) == Some(&true) {
            let taken = self.builder.iconst(types::I64, 0);
            self.builder.def_var(variable, taken);
            copy
        } else {
            // The loan's other reads share the copy, as reads of a local do.
            self.retain_opaque_handle(copy)
        };
        Ok(Some(self.owned_opaque_result(vec![read], ty)))
    }

    /// Releases the copy a fused loan that ends unread still holds.
    pub(super) fn end_fused_entry_copy(&mut self, loan: &str) {
        let Some(&variable) = self.fused_entry_copies.get(loan) else {
            return;
        };
        let mut copy = self.builder.use_var(variable);
        // A lent value and a tape node's address are no box to hand back.
        if self.lent_fused_copies.contains(loan) || self.node_read_loans.contains(loan) {
            copy = self.owned_lent_word(copy);
        }
        let release_block = self.builder.create_block();
        let done_block = self.builder.create_block();
        self.builder.brif(copy, release_block, &[], done_block, &[]);
        self.builder.switch_to_block(release_block);
        self.builder.seal_block(release_block);
        if self.shadow_fused_copies.contains(loan) {
            self.builder
                .call(self.runtime[RuntimeFn::EndShadow], &[copy]);
        } else {
            self.release_opaque_handle(copy);
        }
        self.builder.jump(done_block, &[]);
        self.builder.switch_to_block(done_block);
        self.builder.seal_block(done_block);
        let released = self.builder.iconst(types::I64, 0);
        self.builder.def_var(variable, released);
    }

    /// The variable with the address of the tuple of scalars `loan` was
    /// followed to, which is 0 when the loan missed.
    pub(super) fn native_tuple_loan(&self, loan: &str) -> Option<Var> {
        self.native_loans.get(loan)?.entry_tuple()
    }

    fn begin_native_entry_loan(
        &mut self,
        loan: &str,
        usage: &LoanUse,
        place: &str,
        selector: &DirectElementSelector,
    ) -> std::result::Result<bool, String> {
        let fused = self.fused_entry_slots.remove(loan);
        // A loan that only appends scalars reaches its entry's list, and
        // any other reads and writes its entry's `int64`.
        let pushes = usage.lends && usage.mutable && self.push_entry_loans.contains(loan);
        let mut class_access = None;
        let reached = match self.local_type(loan)? {
            _ if self.held_entry_loans.contains(loan) => LoanTarget::HeldEntry,
            DirectType::Scalar(ScalarKind::Int64)
                if !usage.lends && selector.projection.is_empty() =>
            {
                if fused.is_some_and(|(_, word)| word) {
                    LoanTarget::Place(LoanPlace::Scalar(ScalarElement::Int64))
                } else {
                    LoanTarget::Place(LoanPlace::MapValue)
                }
            }
            DirectType::Opaque(Type::Named(name, _)) if pushes && name == "list" => {
                LoanTarget::EntryList
            }
            DirectType::PlainClass(_) if self.scalar_tuples.has_loan(loan) => {
                LoanTarget::Place(LoanPlace::MapTuple)
            }
            _ => {
                let Some((place, access)) =
                    self.entry_class_place(loan, Some(place), &selector.projection)?
                else {
                    return Ok(false);
                };
                class_access = Some(access);
                LoanTarget::Place(place)
            }
        };
        if class_access.is_none() && !selector.projection.is_empty() {
            return Ok(false);
        }
        let find = match &selector.selector_ty {
            DirectType::Scalar(ScalarKind::Int64) => RuntimeFn::MapValueSlotInt64,
            DirectType::Opaque(_) => RuntimeFn::MapValueSlot,
            // A tuple held as words is found by them below.
            DirectType::PlainClass(_) if self.scalar_tuples.holds_selector(selector.variable) => {
                RuntimeFn::MapProbeSlotWords
            }
            _ => return Ok(false),
        };
        let Some(map) = self.loan_list(place, "dict")? else {
            return Ok(false);
        };
        let address = self.declare_word_var();
        let slow_block = self.builder.create_block();
        let found_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let slot = match fused {
            // An entry the test's probe could not follow takes the walk.
            Some((probe, _)) => {
                let slot = self.builder.use_var(probe);
                let followed = self.builder.icmp_imm(IntCC::UnsignedGreaterThan, slot, 1);
                self.builder
                    .brif(followed, found_block, &[], slow_block, &[]);
                slot
            }
            None => {
                let map_box = self.load_loan_list(&map, slow_block)?;
                let mutable = self.builder.iconst(types::I64, i64::from(usage.mutable));
                match self.tuple_selector_words(selector.variable)? {
                    Some([key, count, kinds]) => {
                        let slot = self
                            .builder
                            .call(
                                self.runtime[RuntimeFn::MapProbeSlotWords],
                                &[map_box, key, count, kinds, mutable],
                            )
                            .results[0];
                        let followed = self.builder.icmp_imm(IntCC::UnsignedGreaterThan, slot, 1);
                        self.builder
                            .brif(followed, found_block, &[], slow_block, &[]);
                        slot
                    }
                    None => {
                        let key = self.builder.use_var(selector.variable);
                        let slot = self
                            .builder
                            .call(self.runtime[find], &[map_box, key, mutable])
                            .results[0];
                        self.builder.brif(slot, found_block, &[], slow_block, &[]);
                        slot
                    }
                }
            }
        };

        self.builder.switch_to_block(found_block);
        self.builder.seal_block(found_block);
        match class_access {
            None => {
                self.builder.def_var(address, slot);
                self.builder.jump(join_block, &[]);
            }
            // An instance kept in another form takes the walk.
            Some(access) => {
                let access = self.builder.iconst(types::I64, access);
                let block = self
                    .builder
                    .call(
                        self.runtime[RuntimeFn::ValueSlotClassBlock],
                        &[slot, access],
                    )
                    .results[0];
                self.builder.def_var(address, block);
                self.builder.brif(block, join_block, &[], slow_block, &[]);
            }
        }

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        self.load_deferred_entry_key(loan)?;
        // The probe boxes a scalar key for the runtime walk, so its box is
        // released here, in the block that made it.
        let baseline = self.layout_scratch.clone();
        self.emit_element_path_probe(loan, None)?;
        self.release_temporary_owned_since(&baseline);
        let missed = self.builder.iconst(types::I64, 0);
        self.builder.def_var(address, missed);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.native_loans.insert(
            loan.to_string(),
            NativeLoan {
                address,
                target: reached,
            },
        );
        Ok(true)
    }

    /// Where the entry loan `loan` lies in the block of the class instance
    /// its dict entry holds, and the class's access code, when the loan is
    /// of a whole plain record, of an instance it only names fields of that
    /// lie in the block, or of the place `projection` names in either.
    /// `place` is the dict's, which a projection needs.
    fn entry_class_place(
        &mut self,
        loan: &str,
        place: Option<&str>,
        projection: &str,
    ) -> std::result::Result<Option<(LoanPlace, i64)>, String> {
        let loan_ty = self.local_type(loan)?;
        let value_ty = if projection.is_empty() {
            loan_ty.clone()
        } else {
            let Some(place) = place else {
                return Ok(None);
            };
            let Ok(DirectType::Opaque(Type::Named(name, types))) = self.type_of_place(place) else {
                return Ok(None);
            };
            let ("dict", [_, value]) = (name.as_str(), types.as_slice()) else {
                return Ok(None);
            };
            let Some(value_ty) = direct_type(value, &self.classes) else {
                return Ok(None);
            };
            value_ty
        };
        if let Some((class, leaves)) = self.record_class_leaves(&value_ty)? {
            let Some(record) = self
                .plain_record(&loan_ty)?
                .or(self.plain_record(&value_ty)?)
            else {
                return Ok(None);
            };
            return Ok(
                place_leaves(&leaves, &value_ty, projection, &loan_ty).map(|leaves| {
                    let place = if projection.is_empty() {
                        LoanPlace::Record { record, leaves }
                    } else {
                        LoanPlace::Leaves(leaves)
                    };
                    (place, class.access())
                }),
            );
        }
        if !projection.is_empty() {
            let segments = projection.split('.').collect::<Vec<_>>();
            return Ok(match self.class_slot(&value_ty, &segments, &loan_ty)? {
                Some((
                    class,
                    ClassSlot {
                        kind: SlotKind::Leaves(leaves),
                        ..
                    },
                )) => Some((LoanPlace::Leaves(leaves), class.access())),
                _ => None,
            });
        }
        let reads_only = self
            .native_loan_uses
            .get(loan)
            .is_some_and(|usage| !usage.mutable);
        let Some(places) = self.field_entry_loans.get(loan).cloned() else {
            return Ok(None);
        };
        let mut access = None;
        for place in &places {
            let Ok(ty) = self.type_of_place(place) else {
                return Ok(None);
            };
            let segments = place.split('.').skip(1).collect::<Vec<_>>();
            match self.class_slot(&loan_ty, &segments, &ty)? {
                // A field in a box is only read.
                Some((class, slot))
                    if matches!(slot.kind, SlotKind::Leaves(_))
                        || (reads_only && matches!(slot.kind, SlotKind::Handle)) =>
                {
                    access = Some(class.access());
                }
                _ => return Ok(None),
            }
        }
        Ok(access.map(|access| (LoanPlace::Fields(Vec::new()), access)))
    }

    /// The box of the list or dict a followed loan selects from, after the
    /// checks that branch to `slow_block` when generated code cannot reach
    /// it.
    pub(super) fn load_loan_list(
        &mut self,
        list: &LoanList,
        slow_block: Blk,
    ) -> std::result::Result<Val, String> {
        let flags = MemFlags::trusted();
        let list_box = match list {
            LoanList::Local(name) => self.load_root(name)?.values[0],
            LoanList::Loan(address) => {
                let address = self.builder.use_var(*address);
                let held_block = self.builder.create_block();
                self.builder.brif(address, held_block, &[], slow_block, &[]);
                self.builder.switch_to_block(held_block);
                self.builder.seal_block(held_block);
                let list = self.builder.load(types::I64, flags, address, 0);
                // A moved-out field takes the runtime walk, which reports it.
                let present_block = self.builder.create_block();
                self.builder.brif(list, present_block, &[], slow_block, &[]);
                self.builder.switch_to_block(present_block);
                self.builder.seal_block(present_block);
                list
            }
            LoanList::Field { root, slot } => {
                let object = self.load_root(root)?.values[0];
                let fast_block = self.builder.create_block();
                self.emit_class_check(object, slot.access, slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let block = self.class_block(object);
                let field = self.builder.load(types::I64, flags, block, slot.offset);
                // A moved-out field takes the runtime walk, which reports it.
                let present_block = self.builder.create_block();
                self.builder
                    .brif(field, present_block, &[], slow_block, &[]);
                self.builder.switch_to_block(present_block);
                self.builder.seal_block(present_block);
                field
            }
        };
        Ok(list_box)
    }

    /// Branches to `slow_block` unless the storage of `list_box` is unshared,
    /// so an element at `position` may change in place. Room covers every
    /// element of unshared storage, and a list whose storage another value
    /// shares has none: any access, or a read of a held box, takes it back
    /// until a write finds the storage unshared again.
    fn emit_unshared_storage_check(&mut self, list_box: Val, position: Val, slow_block: Blk) {
        let capacity = self.list_view_word(list_box, super::list_snapshots::ViewWord::Room);
        let unshared = self
            .builder
            .icmp(IntCC::UnsignedLessThan, position, capacity);
        let own_block = self.builder.create_block();
        self.builder.brif(unshared, own_block, &[], slow_block, &[]);
        self.builder.switch_to_block(own_block);
        self.builder.seal_block(own_block);
    }

    /// The list a followed loan selects from, at `place`: a local list, or a
    /// field box of a local class instance kept in place.
    pub(super) fn loan_list(
        &mut self,
        place: &str,
        collection: &str,
    ) -> std::result::Result<Option<LoanList>, String> {
        let root = root(place);
        // A local that may hold a box it does not own is never followed.
        // One in `viewed_elements` holds the list's box as long as it is
        // read.
        if (self.lent_elements.contains_key(root) && !self.viewed_elements.contains(root))
            || self.lent_temps.contains_key(root)
            || self.lookup_slots.contains(root)
            || self.lent_places.contains(root)
        {
            return Ok(None);
        }
        if root == place {
            let is_list = matches!(
                self.variable_types.get(place),
                Some(DirectType::Opaque(Type::Named(name, _))) if name == collection
            );
            return Ok(is_list.then(|| LoanList::Local(place.to_string())));
        }
        let Some((root, slot, _)) = self.class_place(place)? else {
            return Ok(None);
        };
        Ok(matches!(slot.kind, SlotKind::Handle).then_some(LoanList::Field { root, slot }))
    }

    /// What a followed loan of `projection` inside a list `element` reaches,
    /// with the slot of the element's class when the projection names a
    /// place in it. A loan that only reads and writes reaches a scalar or
    /// plain-record place, and one that only lends reaches a box.
    fn loan_target(
        &mut self,
        element: &Type,
        projection: &str,
        loan_ty: &DirectType,
        lends: bool,
        keeps: bool,
    ) -> std::result::Result<Option<(LoanTarget, Option<ClassSlot>)>, String> {
        if let Some(direct) = direct_type(element, &self.classes) {
            if let Some(record) = self.plain_record(&direct)? {
                let leaves = place_leaves(record.leaves(), &direct, projection, loan_ty);
                return Ok(leaves.map(|leaves| {
                    let place = LoanPlace::Record { record, leaves };
                    (LoanTarget::Place(place), None)
                }));
            }
        }
        // A method that may replace its receiver's box is lent a record's
        // words only.
        if !keeps {
            return Ok(None);
        }
        if projection.is_empty() {
            if !lends {
                return Ok(ScalarElement::of(element)
                    .filter(|_| matches!(loan_ty, DirectType::Scalar(_)))
                    .map(|kind| (LoanTarget::Place(LoanPlace::Scalar(kind)), None)));
            }
            // A list of strings keeps its copying reads (see
            // `elements::lent_element_reads`), so its elements stay unboxed.
            let boxed = matches!(loan_ty, DirectType::Opaque(ty)
                if !matches!(ty, Type::Named(name, _) if name == "str"));
            return Ok(boxed.then_some((LoanTarget::Slot, None)));
        }
        let segments = projection.split('.').collect::<Vec<_>>();
        let Some((_, slot)) =
            self.class_slot(&DirectType::Opaque(element.clone()), &segments, loan_ty)?
        else {
            return Ok(None);
        };
        Ok(match (&slot.kind, lends) {
            (SlotKind::Leaves(leaves), false) => Some((
                LoanTarget::Place(LoanPlace::Leaves(leaves.clone())),
                Some(slot),
            )),
            (SlotKind::Handle, true) => Some((LoanTarget::Slot, Some(slot))),
            _ => None,
        })
    }

    /// The list access code and element bytes of a list that keeps
    /// instances of `element` in place, and the class's own access code,
    /// when `loan`, a read-only loan of a whole element of such a list, is
    /// only passed to parameters that read scalar fields of it where the
    /// class keeps them (see `block_passed_loans`).
    fn block_loan_stand_in(
        &mut self,
        loan: &str,
        usage: &LoanUse,
        element: &Type,
    ) -> std::result::Result<Option<(i64, i64, i64)>, String> {
        let Some(BlockParam { class, fields }) = self.block_loans.get(loan).cloned() else {
            return Ok(None);
        };
        let ty = DirectType::Opaque(element.clone());
        if usage.mutable || element != &Type::named(&class) || !super::shapes::keeps_tag(element) {
            return Ok(None);
        }
        let Some((list_access, stride)) = self.instance_list_slot(&ty)? else {
            return Ok(None);
        };
        let class = self.classes[&class].clone();
        for field in &fields {
            let field_ty = class
                .fields
                .iter()
                .find(|candidate| &candidate.name == field)
                .and_then(|candidate| direct_type(&candidate.ty, &self.classes));
            let Some(field_ty) = field_ty else {
                return Ok(None);
            };
            let slot = self.class_slot(&ty, &[field.as_str()], &field_ty)?;
            if !matches!(
                slot,
                Some((
                    _,
                    ClassSlot {
                        kind: SlotKind::Leaves(_),
                        ..
                    }
                ))
            ) {
                return Ok(None);
            }
        }
        use aura_runtime::native_runtime::{FIRST_CLASS_ACCESS, FIRST_INSTANCE_LIST_ACCESS};
        let class_access =
            list_access - i64::from(FIRST_INSTANCE_LIST_ACCESS) + i64::from(FIRST_CLASS_ACCESS);
        Ok(Some((list_access, stride, class_access)))
    }

    /// Lends the element at `index` of `list_box`, when the list keeps its
    /// instances in place, as a stand-in box header on the stack: its
    /// layout check names the element's class and its block address is the
    /// element's bytes, which is all the reads of [`block_params`] look at
    /// on their way to a field. The loan's address is that of a word
    /// holding the stand-in, as for a slot of a list of boxes, and the
    /// function goes on to the check for one when the list keeps another
    /// form.
    fn emit_element_stand_in(
        &mut self,
        loan: &str,
        list_box: Val,
        index: Val,
        (list_access, stride, class_access): (i64, i64, i64),
        address: Var,
        (slow_block, join_block): (Blk, Blk),
    ) {
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let flags = MemFlags::trusted();
        let element_block = self.builder.create_block();
        let other_block = self.builder.create_block();
        let actual = self.emit_list_access(list_box, &layout);
        let kept = self.builder.icmp_imm(IntCC::Equal, actual, list_access);
        self.builder
            .brif(kept, element_block, &[], other_block, &[]);

        self.builder.switch_to_block(element_block);
        self.builder.seal_block(element_block);
        // An index out of range takes the runtime probe, which reports it.
        let position = self.emit_list_view_bounds_check(list_box, index, &layout, slow_block);
        let elements = self.list_view_word(list_box, super::list_snapshots::ViewWord::Elements);
        let offset = self.builder.imul_imm(position, stride);
        let bytes = self.builder.iadd(elements, offset);
        let header_size =
            std::mem::size_of::<aura_runtime::native_runtime::OpaqueValue>().div_ceil(8) * 8;
        let slot = self
            .builder
            .create_sized_stack_slot((8 + header_size) as u32, 3);
        let header = self.builder.stack_addr(types::I64, slot, 8);
        let zero = self.builder.iconst(types::I64, 0);
        for word in 0..header_size / 8 {
            self.builder.store(flags, zero, header, (word * 8) as i32);
        }
        let access = self.builder.iconst(types::I64, class_access);
        let access = self.builder.ireduce(types::I32, access);
        self.builder
            .store(flags, access, header, layout.access_offset);
        self.builder
            .store(flags, bytes, header, layout.elements_offset);
        let held = self.builder.stack_addr(types::I64, slot, 0);
        self.builder.store(flags, header, held, 0);
        self.stand_in_slots.insert(loan.to_string(), slot);
        self.builder.def_var(address, held);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(other_block);
        self.builder.seal_block(other_block);
    }

    /// The variable that holds the address of the entry's value, 0 when the
    /// loan missed, for a followed loan whose value a local holds.
    pub(super) fn entry_slot(&self, loan: &str) -> Option<Var> {
        self.native_loans
            .get(loan)
            .filter(|loan| matches!(loan.target, LoanTarget::HeldEntry))
            .map(|loan| loan.address)
    }

    /// Whether `loan` was followed to the slot of an element's box, as
    /// every loan of `box_lending_loans` is.
    pub(super) fn follows_box_slot(&self, loan: &str) -> bool {
        matches!(
            self.native_loans.get(loan),
            Some(NativeLoan {
                target: LoanTarget::Slot,
                ..
            })
        )
    }

    /// Checks the one selection of `loan`'s view in the runtime, as the
    /// loan's beginning does when generated code cannot follow it. A loan
    /// generated code follows and that missed `promotes`: the runtime also
    /// counts the miss, and moves a list that misses often enough, or at
    /// once for `Some(true)`, into boxes of its own (see
    /// `aura_direct_element_path_promote`).
    pub(super) fn emit_element_path_probe(
        &mut self,
        loan: &str,
        promotes: Option<bool>,
    ) -> std::result::Result<(), String> {
        let resolved = self.resolve_view_place(loan)?;
        let [alternative] = resolved.alternatives.as_slice() else {
            return Err(format!(
                "direct backend probed loan `{loan}` with more than one alternative"
            ));
        };
        let (collection, projection) = self.load_element_path_root(&alternative.place)?;
        let path = self.element_path_operands(&projection, &alternative.elements)?;
        let mut words = vec![
            collection.values[0],
            path.path_ptr,
            path.path_len,
            path.selectors_ptr,
            path.count,
            path.line,
            path.column,
        ];
        let probe = match promotes {
            Some(at_once) => {
                words.push(self.builder.iconst(types::I64, i64::from(at_once)));
                RuntimeFn::ElementPathPromote
            }
            None => RuntimeFn::ElementPathProbe,
        };
        self.builder.call(self.runtime[probe], &words);
        Ok(())
    }

    /// Compiles a runtime operation that adds to `place`, a followed loan
    /// of an element box, on the box where its list keeps it. A loan that
    /// missed, or a moved-out slot, takes the element out and puts it back
    /// as before. Returns `None` for any other receiver.
    pub(super) fn add_to_native_element(
        &mut self,
        place: &str,
        op: RuntimeOp,
        args: &[MirArg],
    ) -> std::result::Result<Option<ValueRef>, String> {
        let address = match self.native_loans.get(place) {
            Some(NativeLoan {
                address,
                target: LoanTarget::Slot,
            }) => *address,
            _ => return Ok(None),
        };
        if !super::adds_to_receiver_in_place(op) {
            return Ok(None);
        }
        let loan_ty = self.local_type(place)?;
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let boxed = self
            .builder
            .load(types::I64, MemFlags::trusted(), address, 0);
        let element_block = self.builder.create_block();
        self.builder
            .brif(boxed, element_block, &[], slow_block, &[]);
        self.builder.switch_to_block(element_block);
        self.builder.seal_block(element_block);
        let caller_owned = self.layout_scratch.clone();
        let object = ValueRef {
            values: vec![boxed],
            ty: loan_ty,
        };
        let added =
            self.compile_member_callee_on_receiver(object, MemberCallee::Runtime(op), None, args);
        added?;
        self.release_temporary_owned_since(&caller_owned);
        self.layout_scratch = caller_owned.clone();
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let object = self.take_lent_place(place)?;
        let added = self.compile_member_callee_on_receiver(
            object,
            MemberCallee::Runtime(op),
            Some(place),
            args,
        )?;
        drop(added);
        self.release_temporary_owned_since(&caller_owned);
        self.layout_scratch = caller_owned;
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(Some(unit_value(&mut *self.builder)))
    }

    /// Reads `place`, a field of the element a followed read-only loan of a
    /// class element lends, in the element's box where the list keeps it.
    /// A loan that missed, a moved-out element, or an element kept out of
    /// place takes the view walk as before. Returns `None` for any other
    /// place.
    pub(super) fn load_native_loan_projection(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        if let Some(value) = self.load_native_record_projection(place)? {
            return Ok(Some(value));
        }
        if let Some((address, slot, ty)) = self.entry_field(place)? {
            let slow_block = self.builder.create_block();
            let block = self.entry_block(address, slow_block);
            return self
                .load_field_slot(
                    place,
                    classes::FieldBlock::Block(block),
                    slow_block,
                    &slot,
                    ty,
                    classes::SlowFieldRead::View,
                )
                .map(Some);
        }
        let Some((slot, ty)) = self.native_loan_projection(place)? else {
            return Ok(None);
        };
        let slow_block = self.builder.create_block();
        let element = self.native_loan_element(place, slow_block)?;
        self.load_class_slot(
            place,
            element,
            slow_block,
            &slot,
            ty,
            classes::SlowFieldRead::View,
        )
        .map(Some)
    }

    /// The variable with the block of the instance a dict entry holds, and
    /// the slot and type of `place`, a field of it that lies in a box, for a
    /// followed read-only loan of the entry.
    pub(super) fn entry_field(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(Var, ClassSlot, DirectType)>, String> {
        let Some((loan, path)) = place.split_once('.') else {
            return Ok(None);
        };
        let Some(NativeLoan {
            address,
            target: LoanTarget::Place(LoanPlace::Fields(_)),
        }) = self.native_loans.get(loan)
        else {
            return Ok(None);
        };
        let address = *address;
        let loan_ty = self.local_type(loan)?;
        let Ok(ty) = self.type_of_place(place) else {
            return Ok(None);
        };
        let segments = path.split('.').collect::<Vec<_>>();
        Ok(self
            .class_slot(&loan_ty, &segments, &ty)?
            .filter(|(_, slot)| matches!(slot.kind, SlotKind::Handle))
            .map(|(_, slot)| (address, slot, ty)))
    }

    /// The block at `address`, branching to `slow_block` when the loan
    /// missed.
    pub(super) fn entry_block(&mut self, address: Var, slow_block: Blk) -> Val {
        let found_block = self.builder.create_block();
        let block = self.builder.use_var(address);
        self.builder.brif(block, found_block, &[], slow_block, &[]);
        self.builder.switch_to_block(found_block);
        self.builder.seal_block(found_block);
        block
    }

    /// The address and leaves of `place`, a followed loan of a scalar or
    /// plain-record place, or a place by name inside a followed loan of a
    /// plain record a list keeps in place.
    fn native_loan_place(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(Var, LoanPlace)>, String> {
        if let Some(NativeLoan {
            address,
            target: LoanTarget::Place(target),
        }) = self.native_loans.get(place)
        {
            return Ok(Some((*address, target.clone())));
        }
        let Some((loan, projection)) = place.split_once('.') else {
            return Ok(None);
        };
        let Some(NativeLoan {
            address,
            target: LoanTarget::Place(target),
        }) = self.native_loans.get(loan).cloned()
        else {
            return Ok(None);
        };
        if !matches!(target, LoanPlace::Record { .. } | LoanPlace::Fields(_)) {
            return Ok(None);
        }
        let loan_ty = self.local_type(loan)?;
        let Ok(place_ty) = self.type_of_place(place) else {
            return Ok(None);
        };
        let LoanPlace::Record { record, leaves } = target else {
            let segments = projection.split('.').collect::<Vec<_>>();
            return Ok(match self.class_slot(&loan_ty, &segments, &place_ty)? {
                Some((
                    _,
                    ClassSlot {
                        kind: SlotKind::Leaves(leaves),
                        ..
                    },
                )) => Some((address, LoanPlace::Fields(leaves))),
                _ => None,
            });
        };
        Ok(
            place_leaves(&leaves, &loan_ty, projection, &place_ty).map(|leaves| {
                let place = LoanPlace::Record { record, leaves };
                (address, place)
            }),
        )
    }

    /// Whether `place` is, or lies inside, a followed loan of a plain
    /// record a list keeps in place.
    pub(super) fn names_native_record(&self, place: &str) -> bool {
        matches!(
            self.native_loans.get(root(place)),
            Some(NativeLoan {
                target: LoanTarget::Place(LoanPlace::Record { .. } | LoanPlace::Fields(_)),
                ..
            })
        )
    }

    /// Loads `place`, a place by name inside a followed loan of a plain
    /// record, where the list keeps the record. A loan that missed reads
    /// the place through its view as before. Returns `None` for any other
    /// place.
    fn load_native_record_projection(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some((address, LoanPlace::Record { leaves, .. } | LoanPlace::Fields(leaves))) =
            self.native_loan_place(place)?
        else {
            return Ok(None);
        };
        let ty = self.type_of_place(place)?;
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for abi in ty.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let values = leaves
            .iter()
            .map(|leaf| self.load_leaf(*leaf, address))
            .collect::<Vec<_>>();
        self.builder.jump(join_block, &values);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_view_place(place)?;
        let loaded = self.coerce_value(loaded, &ty)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &loaded.values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(Some(ValueRef {
            values: self.builder.block_params(join_block).to_vec(),
            ty,
        }))
    }

    /// The slot and type of `place`, a field of the element a followed loan
    /// of a class element lends, when generated code reaches the field in
    /// the element's block.
    pub(super) fn native_loan_projection(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(ClassSlot, DirectType)>, String> {
        let Some((loan, path)) = place.split_once('.') else {
            return Ok(None);
        };
        if !matches!(
            self.native_loans.get(loan),
            Some(NativeLoan {
                target: LoanTarget::Slot,
                ..
            })
        ) {
            return Ok(None);
        }
        let loan_ty = self.local_type(loan)?;
        let Ok(ty) = self.type_of_place(place) else {
            return Ok(None);
        };
        let segments = path.split('.').collect::<Vec<_>>();
        Ok(self
            .class_slot(&loan_ty, &segments, &ty)?
            .map(|(_, slot)| (slot, ty)))
    }

    /// The element box the followed loan `place` is rooted at keeps in its
    /// slot, branching to `slow_block` when the loan missed or the slot is
    /// empty.
    pub(super) fn native_loan_element(
        &mut self,
        place: &str,
        slow_block: Blk,
    ) -> std::result::Result<Val, String> {
        let loan = root(place);
        let Some(NativeLoan { address, .. }) = self.native_loans.get(loan).cloned() else {
            return Err(format!("direct backend did not follow loan `{loan}`"));
        };
        let slot_block = self.builder.create_block();
        let element_block = self.builder.create_block();
        let address = self.builder.use_var(address);
        self.builder.brif(address, slot_block, &[], slow_block, &[]);
        self.builder.switch_to_block(slot_block);
        self.builder.seal_block(slot_block);
        let element = self
            .builder
            .load(types::I64, MemFlags::trusted(), address, 0);
        self.builder
            .brif(element, element_block, &[], slow_block, &[]);
        self.builder.switch_to_block(element_block);
        self.builder.seal_block(element_block);
        Ok(element)
    }

    /// The variable with the address of the box slot the followed `loan`
    /// lends, or 0 where it missed.
    pub(super) fn followed_slot(&self, loan: &str) -> Option<Var> {
        match self.native_loans.get(loan)? {
            NativeLoan {
                address,
                target: LoanTarget::Slot,
            } => Some(*address),
            _ => None,
        }
    }

    /// Lowers `ReadLoan` of a followed loan of a scalar or plain-record
    /// place: a load where the place lies, or the runtime read when the
    /// loan missed. Returns false for any other loan.
    pub(super) fn read_native_loan(
        &mut self,
        target: &str,
        loan: &str,
    ) -> std::result::Result<bool, String> {
        let Some((address, place)) = self.native_loan_place(loan)? else {
            return Ok(false);
        };
        let loan_ty = self.type_of_place(loan)?;
        let target_ty = self.type_of_place(target)?;
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for abi in loan_ty.abi_types() {
            self.builder.append_block_param(join_block, abi);
        }
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let values = match &place {
            LoanPlace::Scalar(kind) => {
                let bits = self.load_scalar_list_element(*kind, address);
                vec![if kind.is_float() {
                    self.builder.bitcast(types::F64, bits)
                } else {
                    bits
                }]
            }
            LoanPlace::Leaves(leaves)
            | LoanPlace::Fields(leaves)
            | LoanPlace::Record { leaves, .. } => leaves
                .iter()
                .map(|leaf| self.load_leaf(*leaf, address))
                .collect(),
            LoanPlace::MapValue => {
                self.builder
                    .call(self.runtime[RuntimeFn::ValueSlotInt64], &[address])
                    .results
            }
            LoanPlace::MapTuple => {
                return Err(format!("direct backend read tuple loan `{loan}` whole"));
            }
        };
        self.builder.jump(join_block, &values);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        // A record's place is read here where it lies, so the missed loan
        // reads its view.
        let loaded = match &place {
            LoanPlace::Record { .. } | LoanPlace::Fields(_) => self.load_view_place(loan)?,
            _ => self.load_place(loan)?,
        };
        let loaded = self.coerce_value(loaded, &loan_ty)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &loaded.values);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let value = ValueRef {
            values: self.builder.block_params(join_block).to_vec(),
            ty: loan_ty,
        };
        let value = self.coerce_value(value, &target_ty)?;
        self.store_place(target, value)?;
        Ok(true)
    }

    /// Lowers `WriteLoan` of a followed loan of a scalar or plain-record
    /// place: a store where the place lies, or the runtime write when the
    /// loan missed. Returns false for any other loan.
    pub(super) fn write_native_loan(
        &mut self,
        loan: &str,
        value: &Rvalue,
    ) -> std::result::Result<bool, String> {
        if self.native_loan_place(loan)?.is_none() && self.native_element_field(loan)?.is_none() {
            return Ok(false);
        }
        let loan_ty = self.type_of_place(loan)?;
        let compiled = self.compile_rvalue_for_target(value, &loan_ty)?;
        self.store_native_loan_place(loan, compiled)
    }

    /// Lowers `WriteLoan` of a followed mutable loan of a box slot, the
    /// write back of an element a `match mut` changed: the slot takes the
    /// new box, or the runtime writes the element when the loan missed.
    /// Returns false for any other loan.
    pub(super) fn write_native_slot(
        &mut self,
        loan: &str,
        value: &Rvalue,
    ) -> std::result::Result<bool, String> {
        let address = match self.native_loans.get(loan) {
            Some(NativeLoan {
                address,
                target: LoanTarget::Slot,
            }) => *address,
            _ => return Ok(false),
        };
        let loan_ty = self.type_of_place(loan)?;
        if !matches!(loan_ty, DirectType::Opaque(_)) {
            return Ok(false);
        }
        let compiled = self.compile_rvalue_for_target(value, &loan_ty)?;
        let value = self.coerce_value(compiled, &loan_ty)?;
        let boxed = self.transfer_owned_opaque_value(&value);
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        self.builder
            .call(self.runtime[RuntimeFn::InstancePutField], &[address, boxed]);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let owned = ValueRef {
            values: vec![boxed],
            ty: loan_ty,
        };
        self.mark_temporary_opaque_owned(&owned);
        self.store_view_place(loan, owned)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// The list and position `loan` selects a `str` from, when it is an
    /// element of a list that a followed loan reaches, such as `text` in
    /// `for row in mut rows: for text in mut row:`. The loan itself is not
    /// followed: a list of strings keeps them unboxed.
    pub(super) fn nested_text(&self, loan: &str) -> Option<(LoanList, Var, Span)> {
        let parent = self.native_loan_uses.get(loan)?.parent.as_ref()?;
        let NativeLoan {
            address,
            target: LoanTarget::Slot,
        } = self.native_loans.get(parent)?
        else {
            return None;
        };
        let [alternative] = self.view_places.get(loan)?.alternatives.as_slice() else {
            return None;
        };
        let selector = alternative.elements.last()?;
        (alternative.conditions.is_empty()
            && alternative.union_payloads.is_empty()
            && selector.kind == DirectElementKind::List
            && selector.projection.is_empty()
            && selector.element_type == Type::named("str"))
        .then_some((LoanList::Loan(*address), selector.variable, selector.span))
    }

    /// Lowers `ReadLoan` of a `str` in a list a followed loan reaches (see
    /// [`Self::nested_text`]): the copy an element of a local list gives, or
    /// the runtime walk when the outer loan missed. Returns false for any
    /// other loan.
    pub(super) fn read_native_text(
        &mut self,
        target: &str,
        loan: &str,
    ) -> std::result::Result<bool, String> {
        let Some((list, position, span)) = self.nested_text(loan) else {
            return Ok(false);
        };
        let target_ty = self.type_of_place(target)?;
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        let list_box = self.load_loan_list(&list, slow_block)?;
        let index = self.builder.use_var(position);
        self.str_view_wanted = false;
        let copy = self.emit_str_element_copy(list_box, index, span);
        self.builder.jump(join_block, &[copy]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_view_place(loan)?;
        let loaded = self.transfer_owned_opaque_value(&loaded);
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[loaded]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let copy = self.builder.block_params(join_block)[0];
        self.fresh_str_copies.insert(copy);
        let value = self.owned_opaque_result(vec![copy], Type::named("str"));
        let value = self.coerce_value(value, &target_ty)?;
        self.store_place(target, value)?;
        Ok(true)
    }

    /// Lowers `WriteLoan` of a `str` in a list a followed loan reaches (see
    /// [`Self::nested_text`]): the store `row[i] = text` makes, or the
    /// runtime write when the outer loan missed. Returns false for any
    /// other loan.
    pub(super) fn write_native_text(
        &mut self,
        loan: &str,
        value: &Rvalue,
    ) -> std::result::Result<bool, String> {
        let Some((list, position, span)) = self.nested_text(loan) else {
            return Ok(false);
        };
        let loan_ty = self.type_of_place(loan)?;
        let compiled = self.compile_rvalue_for_target(value, &loan_ty)?;
        let value = self.coerce_value(compiled, &loan_ty)?;
        let boxed = self.transfer_owned_opaque_value(&value);
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let list_box = self.load_loan_list(&list, slow_block)?;
        let index = self.builder.use_var(position);
        let (line, column) = self.span_operands(span);
        self.builder.call(
            self.runtime[RuntimeFn::VecSetIndexDiscarded],
            &[list_box, index, boxed, line, column],
        );
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let owned = ValueRef {
            values: vec![boxed],
            ty: loan_ty,
        };
        self.mark_temporary_opaque_owned(&owned);
        self.store_view_place(loan, owned)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// The address of the box slot that `place`, a followed loan or a field
    /// of the class element one reaches, has its value in, with a jump to
    /// `missed` when the loan missed. `None` for any other place.
    pub(super) fn native_append_slot(
        &mut self,
        place: &str,
        missed: Blk,
    ) -> std::result::Result<Option<Val>, String> {
        if let Some(NativeLoan {
            address,
            target: LoanTarget::Slot,
        }) = self.native_loans.get(place)
        {
            let address = *address;
            let slot_block = self.builder.create_block();
            let address = self.builder.use_var(address);
            self.builder.brif(address, slot_block, &[], missed, &[]);
            self.builder.switch_to_block(slot_block);
            self.builder.seal_block(slot_block);
            return Ok(Some(address));
        }
        let Some((slot, _)) = self.native_loan_projection(place)? else {
            return Ok(None);
        };
        if !matches!(slot.kind, SlotKind::Handle) {
            return Ok(None);
        }
        let element = self.native_loan_element(place, missed)?;
        self.class_append_slot(element, &slot, missed).map(Some)
    }

    /// Stores `value` in `loan`, a followed loan of a scalar or
    /// plain-record place or a place by name inside one of a plain record,
    /// where the place lies, or through its view when the loan missed.
    /// Returns false for any other place.
    pub(super) fn store_native_loan_place(
        &mut self,
        loan: &str,
        value: ValueRef,
    ) -> std::result::Result<bool, String> {
        let Some((address, place)) = self.native_loan_place(loan)? else {
            return self.store_native_element_field(loan, value);
        };
        let loan_ty = self.type_of_place(loan)?;
        let value = self.coerce_value(value, &loan_ty)?;
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        match &place {
            LoanPlace::Scalar(kind) => {
                let word = value.values[0];
                let bits = if kind.is_float() {
                    self.builder.bitcast(types::I64, word)
                } else {
                    word
                };
                self.store_scalar_list_element(*kind, bits, address);
            }
            LoanPlace::Leaves(leaves)
            | LoanPlace::Fields(leaves)
            | LoanPlace::Record { leaves, .. } => {
                for (leaf, word) in leaves.iter().zip(&value.values) {
                    self.store_leaf(*leaf, *word, address);
                }
            }
            LoanPlace::MapValue => {
                self.builder.call(
                    self.runtime[RuntimeFn::ValueSlotSetInt64],
                    &[address, value.values[0]],
                );
            }
            LoanPlace::MapTuple => {
                return Err(format!("direct backend wrote tuple loan `{loan}` whole"));
            }
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.store_view_place(loan, value)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// The slot and type of `place`, a scalar or plain-record field of the
    /// class element a followed mutable loan reaches, which is written in
    /// the element's block.
    fn native_element_field(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<(ClassSlot, DirectType)>, String> {
        let mutable = self
            .native_loan_uses
            .get(root(place))
            .is_some_and(|usage| usage.mutable);
        if !mutable {
            return Ok(None);
        }
        Ok(self
            .native_loan_projection(place)?
            .filter(|(slot, _)| matches!(slot.kind, SlotKind::Leaves(_))))
    }

    /// Stores `value` in `place`, a scalar or plain-record field of the
    /// class element a followed mutable loan reaches, in the element's
    /// block, or through the place's view when the loan missed or the
    /// element does not keep its fields in place. Returns false for any
    /// other place.
    fn store_native_element_field(
        &mut self,
        place: &str,
        value: ValueRef,
    ) -> std::result::Result<bool, String> {
        let Some((slot, ty)) = self.native_element_field(place)? else {
            return Ok(false);
        };
        let SlotKind::Leaves(leaves) = &slot.kind else {
            return Ok(false);
        };
        let value = self.coerce_value(value, &ty)?;
        let slow_block = self.builder.create_block();
        let fast_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let element = self.native_loan_element(place, slow_block)?;
        self.emit_class_check(element, slot.access, slow_block, fast_block);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(element);
        for (leaf, word) in leaves.iter().zip(&value.values) {
            self.store_leaf(*leaf, *word, block);
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.store_view_place(place, value)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// Whether a `Retain` of `place` is left to the call of a callable
    /// value that follows it: `place` is a followed read-only loan of a box
    /// slot, which nothing else retains (see [`native_element_loans`]), and
    /// the call takes its own reference to the box it is passed.
    pub(super) fn value_call_retains(&self, place: &str) -> bool {
        self.lends_box_slot(place, false)
    }

    /// Whether `place` is a followed loan of a box slot, `mutable` or not.
    fn lends_box_slot(&self, place: &str, mutable: bool) -> bool {
        matches!(
            self.native_loans.get(place),
            Some(NativeLoan {
                target: LoanTarget::Slot,
                ..
            })
        ) && self
            .native_loan_uses
            .get(place)
            .is_some_and(|usage| usage.mutable == mutable)
    }

    /// Whether a `Retain` of `place` waits for the call that follows it:
    /// `place` is a followed mutable loan of a box slot, which only a `mut
    /// self` call on the loan retains (see [`native_element_loans`]).
    pub(super) fn defers_native_element_retain(&self, place: &str) -> bool {
        self.lends_box_slot(place, true)
    }

    /// The receiver of a `mut self` method call on `place`, a followed
    /// mutable loan of a box slot: the box where its list keeps it. A
    /// method that takes the box takes the list's own reference and hands
    /// it back as the updated receiver, and one that takes a record's
    /// words reads them in the box; [`Self::store_native_element_call`]
    /// puts the updated receiver back. A loan that missed, or a moved-out
    /// slot, loads a reference of the call's own as before. Returns `None`
    /// for any other place, and for a `dispatch` that may run a method
    /// that replaces its receiver's box.
    pub(super) fn begin_native_element_call(
        &mut self,
        place: &str,
        dispatch: &MethodDispatch,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let address = match self.native_loans.get(place) {
            Some(NativeLoan {
                address,
                target: LoanTarget::Slot,
            }) => *address,
            _ => return Ok(None),
        };
        let mutable = self
            .native_loan_uses
            .get(place)
            .is_some_and(|usage| usage.mutable);
        let loan_ty = self.local_type(place)?;
        if !mutable || !matches!(loan_ty, DirectType::Opaque(_)) {
            return Ok(None);
        }
        let functions = match dispatch {
            MethodDispatch::Static { function } => vec![function],
            MethodDispatch::Candidates { candidates, .. } => candidates
                .iter()
                .map(|candidate| &candidate.function)
                .collect(),
            _ => return Ok(None),
        };
        for function in functions {
            let takes_box = matches!(
                self.function_param_types
                    .get(function)
                    .and_then(|params| params.first()),
                Some(DirectType::Opaque(_))
            );
            if takes_box && !self.receiver_keepers.contains(function) {
                return Ok(None);
            }
        }
        let slot_var = self.declare_word_var();
        let fast_block = self.builder.create_block();
        let lent_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder.append_block_param(join_block, types::I64);
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let boxed = self
            .builder
            .load(types::I64, MemFlags::trusted(), address, 0);
        // A moved-out element takes the runtime walk, which reports it.
        self.builder.brif(boxed, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        self.builder.def_var(slot_var, address);
        let none = self.builder.iconst(types::I64, 0);
        self.builder.jump(join_block, &[boxed, none]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_place(place)?;
        let loaded = self.coerce_value(loaded, &loan_ty)?;
        let [word] = loaded.values.as_slice() else {
            return Err(format!(
                "direct backend loaded element loan `{place}` as more than one word"
            ));
        };
        let word = *word;
        let word = if self.layout_scratch.opaque.contains(&word) {
            self.layout_scratch.remove(&word);
            word
        } else {
            self.retain_opaque_handle(word)
        };
        self.release_temporary_owned_since(&caller_owned);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(slot_var, zero);
        self.builder.jump(join_block, &[word, word]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let [receiver, owned] = self.builder.block_params(join_block)[..] else {
            unreachable!("the join block takes two words");
        };
        // The reference a missed loan loaded, or 0: a method that takes
        // the box takes it, and it is released after any other.
        self.layout_scratch.opaque.insert(owned);
        self.element_calls.insert(
            place.to_string(),
            ElementCall {
                receiver,
                owned,
                slot: slot_var,
                handed_over: false,
            },
        );
        Ok(Some(ValueRef {
            values: vec![receiver],
            ty: loan_ty,
        }))
    }

    /// Ends the call [`Self::begin_native_element_call`] began on `place`.
    pub(super) fn end_native_element_call(&mut self, place: &str) {
        self.element_calls.remove(place);
    }

    /// Whether `receiver`, coerced from `object` for a `mut self` method
    /// that takes a box, is the box of a call
    /// [`Self::begin_native_element_call`] began: the method takes the
    /// reference the call holds, the list's own or the one a missed loan
    /// loaded, with no other.
    pub(super) fn hands_over_native_element(
        &mut self,
        object: &ValueRef,
        receiver: &ValueRef,
    ) -> bool {
        if !matches!(receiver.ty, DirectType::Opaque(_)) || receiver.values != object.values {
            return false;
        }
        let Some(call) = self
            .element_calls
            .values_mut()
            .find(|call| receiver.values == [call.receiver])
        else {
            return false;
        };
        call.handed_over = true;
        let owned = call.owned;
        self.layout_scratch.remove(&owned);
        true
    }

    /// Stores `value`, the updated receiver a `mut self` method handed
    /// back, in `place`, the followed loan the call began on (see
    /// [`Self::begin_native_element_call`]). A box the method took and the
    /// slot still holds, which nothing else shares, stays where it is;
    /// otherwise the runtime gives the slot the box, as it ends a field
    /// lend. A record's words are stored in the slot's box when it keeps
    /// them in place. Any other value, and a call that loaded its own
    /// reference, is stored through the place's view as before. Returns
    /// false for any other place.
    pub(super) fn store_native_element_call(
        &mut self,
        place: &str,
        value: &ValueRef,
    ) -> std::result::Result<bool, String> {
        let Some(call) = self.element_calls.get_mut(place) else {
            return Ok(false);
        };
        let handed_over = std::mem::take(&mut call.handed_over);
        let slot_var = call.slot;
        let flags = MemFlags::trusted();
        let lent_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let slot = self.builder.use_var(slot_var);
        self.builder.brif(slot, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        let record = self.record_class_leaves(&value.ty)?;
        match (&value.ty, record) {
            (DirectType::Opaque(_), _) if handed_over => {
                let boxed = value.values[0];
                let ownership = ownership_layout();
                let restore_block = self.builder.create_block();
                let held = self.builder.load(types::I64, flags, slot, 0);
                let kept = self.builder.icmp(IntCC::Equal, held, boxed);
                let count = self
                    .builder
                    .uload32(flags, boxed, ownership.ref_count_offset);
                let alone = self.builder.icmp_imm(IntCC::Equal, count, 1);
                let unchanged = self.builder.band(kept, alone);
                self.builder
                    .brif(unchanged, join_block, &[], restore_block, &[]);

                self.builder.switch_to_block(restore_block);
                self.builder.seal_block(restore_block);
                self.builder.call(
                    self.runtime[RuntimeFn::InstanceRestoreField],
                    &[slot, boxed],
                );
                self.builder.jump(join_block, &[]);
            }
            (_, Some((class, leaves))) if !handed_over => {
                let held = self.builder.load(types::I64, flags, slot, 0);
                let fast_block = self.builder.create_block();
                self.emit_class_check(held, class.access(), slow_block, fast_block);
                self.builder.switch_to_block(fast_block);
                self.builder.seal_block(fast_block);
                let block = self.class_block(held);
                for (leaf, word) in leaves.iter().zip(&value.values) {
                    self.store_leaf(*leaf, *word, block);
                }
                self.builder.jump(join_block, &[]);
            }
            _ if handed_over => {
                return Err(format!(
                    "direct backend handed the box of `{place}` to a method that kept it"
                ));
            }
            _ => {
                self.builder.jump(slow_block, &[]);
            }
        }

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.store_view_place(place, value.clone())?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        // The slot holds the reference on every path. A box made for the
        // store, such as a float a trait object holds, was given to it too.
        self.clear_temporary_opaque_owned(value);
        Ok(true)
    }

    /// Lowers MIR `Lend` of a followed loan of a box slot to one runtime
    /// operation: the box in the slot is lent as it is, and `EndLend` ends
    /// the lend as it ends a field lend (see
    /// `classes::end_class_field_lend`). A loan that missed takes the
    /// element out as before. Returns false for any other lend.
    pub(super) fn lend_native_element(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<bool, String> {
        let address = match self.native_loans.get(place) {
            Some(NativeLoan {
                address,
                target: LoanTarget::Slot,
            }) if self.element_lend_temps.contains(temp) => *address,
            Some(NativeLoan {
                address,
                target: LoanTarget::Place(LoanPlace::Record { leaves, .. }),
            }) if self.element_lend_temps.contains(temp) => {
                let (address, leaves) = (*address, leaves.clone());
                self.lend_native_record(place, temp, mutable, address, leaves)?;
                return Ok(true);
            }
            _ => return Ok(false),
        };
        let lent = self.declare_word_var();
        let slot_var = self.declare_word_var();
        let temp_var = self.local_vars(temp)?[0];
        self.lent_temps.insert(temp.to_string(), mutable);
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let lent_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let boxed = self
            .builder
            .load(types::I64, MemFlags::trusted(), address, 0);
        // A moved-out field takes the runtime take, which reports it.
        self.builder.brif(boxed, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        self.builder.def_var(temp_var, boxed);
        let one = self.builder.iconst(types::I64, 1);
        self.builder.def_var(lent, one);
        self.builder.def_var(slot_var, address);
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.lend_on_runtime_path(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(lent, zero);
        self.builder.def_var(slot_var, zero);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.field_lends.insert(
            temp.to_string(),
            FieldLend {
                lent,
                slot: slot_var,
            },
        );
        Ok(true)
    }

    /// Lends the plain record a followed loan reaches to a method call: the
    /// record's words are read into `temp` where the list keeps them, and
    /// [`Self::end_native_record_lend`] stores them back. A loan that
    /// missed takes the element out as before.
    fn lend_native_record(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
        address: Var,
        leaves: Vec<PlainLeaf>,
    ) -> std::result::Result<(), String> {
        self.lent_temps.insert(temp.to_string(), mutable);
        let temp_vars = self.local_vars(temp)?;
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let found = self.builder.use_var(address);
        self.builder.brif(found, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        for (leaf, var) in leaves.iter().zip(&temp_vars) {
            let word = self.load_leaf(*leaf, found);
            self.builder.def_var(*var, word);
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.lend_on_runtime_path(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.record_lends
            .insert(temp.to_string(), RecordLend { address, leaves });
        Ok(())
    }

    /// Lowers MIR `EndLend` of a lend [`Self::lend_native_record`] lowered:
    /// a mutable lend stores the temporary's words where the list keeps
    /// the record. Returns false for any other lend.
    pub(super) fn end_native_record_lend(
        &mut self,
        place: &str,
        temp: &str,
        mutable: bool,
    ) -> std::result::Result<bool, String> {
        let Some(lend) = self.record_lends.remove(temp) else {
            return Ok(false);
        };
        let temp_vars = self.local_vars(temp)?;
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let found = self.builder.use_var(lend.address);
        self.builder.brif(found, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        if mutable {
            for (leaf, var) in lend.leaves.iter().zip(&temp_vars) {
                let word = self.builder.use_var(*var);
                self.store_leaf(*leaf, word, found);
            }
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        self.end_lend_on_runtime_path(place, temp, mutable)?;
        self.release_temporary_owned_since(&caller_owned);
        self.builder.jump(join_block, &[]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        Ok(true)
    }

    /// A field-only getter borrows its receiver without publishing or replacing
    /// it. Pass the element directly to that call. A missed slot still loads
    /// through the ordinary checked path in `pass_native_element`.
    pub(super) fn compile_lent_element_getter(
        &mut self,
        block: &BasicBlock,
        index: usize,
    ) -> std::result::Result<bool, String> {
        let [Instruction::Lend {
            place,
            temp,
            mutable: false,
        }, Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Member {
                            object: Operand::Place(receiver),
                            receiver_place: Some(writeback),
                            field,
                            dispatch: Some(dispatch @ MethodDispatch::Static { function }),
                        },
                    args,
                    type_args,
                },
        }, Instruction::EndLend {
            place: ended,
            temp: ended_temp,
            mutable: false,
        }, ..] = &block.instructions[index..]
        else {
            return Ok(false);
        };
        if receiver != temp
            || writeback != temp
            || ended != place
            || ended_temp != temp
            || !args.is_empty()
            || !self.element_lend_temps.contains(temp)
            || !matches!(
                self.native_loans.get(place),
                Some(NativeLoan {
                    target: LoanTarget::Slot,
                    ..
                })
            )
            || !self.program_shapes.keeps_receiver_shape(function)
            || self
                .borrowing
                .get(function)
                .and_then(|callee| callee.receiver)
                != Some(MirReceiverKind::Borrow)
            || !matches!(self.local_type(target), Ok(DirectType::Scalar(_)))
        {
            return Ok(false);
        }
        // An unrelated outer loan may need to take ownership at one of
        // the instructions this pair would skip.
        if !self.element_promotions.is_empty()
            && [index, index + 2].iter().any(|i| {
                self.element_promotions
                    .contains_key(&(block.label.clone(), *i))
            })
        {
            return Ok(false);
        }
        let call = Instruction::Assign {
            target: target.clone(),
            value: Rvalue::Call {
                callee: CallTarget::Member {
                    object: Operand::Place(place.clone()),
                    field: field.clone(),
                    receiver_place: Some(place.clone()),
                    dispatch: Some(dispatch.clone()),
                },
                args: Vec::new(),
                type_args: type_args.clone(),
            },
        };
        self.current_snapshot_instruction = index + 1;
        self.compile_instruction(&block.label, index + 1, &call)?;
        Ok(true)
    }

    /// Loads `place`, an argument to a parameter the callee borrows, as the
    /// box in the slot a followed loan reaches when `place` is such a loan:
    /// the callee reads the element where the list keeps it. A loan that
    /// missed, or a moved-out slot, loads the place as before, and the copy
    /// is released after the call as any temporary is. Returns `None` for
    /// any other place.
    pub(super) fn pass_native_element(
        &mut self,
        place: &str,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let address = match self.native_loans.get(place) {
            Some(NativeLoan {
                address,
                target: LoanTarget::Slot,
            }) => *address,
            _ => return Ok(None),
        };
        let loan_ty = self.local_type(place)?;
        if !matches!(loan_ty, DirectType::Opaque(_)) {
            return Ok(None);
        }
        let fast_block = self.builder.create_block();
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        self.builder.append_block_param(join_block, types::I64);
        let address = self.builder.use_var(address);
        self.builder.brif(address, fast_block, &[], slow_block, &[]);

        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let boxed = self
            .builder
            .load(types::I64, MemFlags::trusted(), address, 0);
        let lent_block = self.builder.create_block();
        // A moved-out field takes the runtime walk, which reports it.
        self.builder.brif(boxed, lent_block, &[], slow_block, &[]);

        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        let none = self.builder.iconst(types::I64, 0);
        // A stand-in for an element kept in place takes no tag: the callee
        // reads only scalar fields of it. A list's own box takes the tag
        // the call would give it.
        let stand_in = self.stand_in_slots.get(place).copied();
        if let Some(slot) = stand_in {
            let held = self.builder.stack_addr(types::I64, slot, 0);
            let lent = self.builder.icmp(IntCC::Equal, address, held);
            let tag_block = self.builder.create_block();
            self.builder
                .brif(lent, join_block, &[boxed, none], tag_block, &[]);
            self.builder.switch_to_block(tag_block);
            self.builder.seal_block(tag_block);
            if let DirectType::Opaque(ty) = &loan_ty {
                self.emit_runtime_type_tag(boxed, ty)?;
            }
        }
        self.builder.jump(join_block, &[boxed, none]);

        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        let caller_owned = self.layout_scratch.clone();
        let loaded = self.load_place(place)?;
        let loaded = self.coerce_value(loaded, &loan_ty)?;
        let [word] = loaded.values.as_slice() else {
            return Err(format!(
                "direct backend loaded element loan `{place}` as more than one word"
            ));
        };
        let word = *word;
        let owned = self.layout_scratch.opaque.contains(&word);
        self.layout_scratch.remove(&word);
        self.release_temporary_owned_since(&caller_owned);
        let owned = if owned {
            word
        } else {
            self.builder.iconst(types::I64, 0)
        };
        self.builder.jump(join_block, &[word, owned]);
        self.layout_scratch = caller_owned;

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let [value, owned] = self.builder.block_params(join_block)[..] else {
            unreachable!("the join block takes two words");
        };
        // The copy a missed loan made, or 0, released once the call is done.
        self.layout_scratch.opaque.insert(owned);
        if stand_in.is_some() {
            // Each way that lent a box tagged it (a copy as it was loaded).
            self.shaped_boxes.insert(value);
        }
        Ok(Some(ValueRef {
            values: vec![value],
            ty: loan_ty,
        }))
    }
}

/// A `contains_key` test whose only use is the branch after it, where the
/// branch's `true` side begins with a loan of the same entry: `match mut
/// counts.lookup(key)` lowers to this. Generated code finds the entry once
/// for both, see [`fused_entry_probes`].
pub(super) struct FusedEntryProbe {
    pub(super) loan: String,
    pub(super) mutable: bool,
    zero_seeded: bool,
    /// Whether the loan is of a place inside the entry's value.
    projected: bool,
    /// Whether the test reads a field lent to its receiver temporary. Its
    /// slot is kept only when the lend read the field in place.
    pub(super) lent: bool,
}

/// The found arm adds a literal to the entry and the missing arm
/// inserts that same literal. A confined table can then supply a zero
/// slot on a miss and take the ordinary checked addition. The two arms
/// must do nothing else, dispose of the same key and rejoin immediately.
fn zero_seeded_counter(
    found: &BasicBlock,
    missing: &BasicBlock,
    map: &str,
    key: &str,
    mentions: &HashMap<&str, usize>,
) -> bool {
    let (Terminator::Goto(a), Terminator::Goto(b)) = (&found.terminator, &missing.terminator)
    else {
        return false;
    };
    if a != b || key.contains(['.', '[']) || map.contains(['.', '[']) {
        return false;
    }
    let [Instruction::BeginElementLoan {
        loan,
        source,
        selector: Operand::Place(selected),
        projection,
        mutable: true,
        ..
    }, Instruction::ReadLoan {
        target: current,
        loan: read,
    }, Instruction::Assign {
        target: left,
        value: Rvalue::Use(Operand::Place(from)),
    }, Instruction::Assign {
        target: right,
        value: Rvalue::Use(Operand::Int(delta)),
    }, Instruction::Assign {
        target: sum,
        value:
            Rvalue::Binary {
                op: BinaryOp::Add,
                left: Operand::Place(x),
                right: Operand::Place(y),
                ..
            },
    }, Instruction::WriteLoan {
        loan: written,
        value: Rvalue::Use(Operand::Place(value)),
    }, Instruction::EndLoan { loan: end }, Instruction::Release { place: released }] =
        found.instructions.as_slice()
    else {
        return false;
    };
    if source != map
        || selected != key
        || !projection.is_empty()
        || loan != read
        || read != written
        || written != end
        || current != from
        || x != left
        || y != right
        || sum != value
        || released != key
        || *delta > i64::MAX as u128
    {
        return false;
    }
    let [Instruction::Assign {
        target: initial,
        value: Rvalue::Use(Operand::Int(start)),
    }, Instruction::Assign {
        target: unit,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Dict(DictOp::SetIndex),
                        receiver: Some(Operand::Place(dict)),
                        receiver_place: Some(place),
                    },
                args,
                ..
            },
    }] = missing.instructions.as_slice()
    else {
        return false;
    };
    // ReadLoan mentions its target once in addition to its single read.
    // The bookkeeping temporaries cannot be live beyond either arm.
    let local = |name: &str, count| {
        name.starts_with("%t") && mentions.get(name).copied().unwrap_or(0) == count
    };
    delta == start
        && dict == map
        && place == map
        && local(loan, 3)
        && local(current, 2)
        && local(unit, 0)
        && [left, right, sum, initial].iter().all(|n| local(n, 1))
        && matches!(args.as_slice(), [
            MirArg { value: Operand::MovePlace(k), writeback_place: None, .. },
            MirArg { value: Operand::Place(n), writeback_place: None, .. },
            MirArg { value: Operand::Int(_), writeback_place: None, .. },
            MirArg { value: Operand::Int(_), writeback_place: None, .. },
        ] if k == key && n == initial)
}

/// A complete helper that updates one int64 counter. The normal probe
/// plan already checks the found and missing arms, including how each
/// arm disposes of the key. Require a bare lookup and an empty return
/// as well, so no other use can retain the caller's storage.
pub(super) fn consumes_counter_key(function: &MirFunction) -> bool {
    let [map, key] = function.params.as_slice() else {
        return false;
    };
    if function.receiver.is_some()
        || function.return_type != Type::Unit
        || function.blocks.len() != 4
        || map.passing != MirReceiverKind::BorrowMut
        || !matches!(&map.ty, Type::Named(n, args) if n == "dict" &&
            matches!(args.as_slice(), [k, v] if *k == Type::named("str") && *v == Type::named("int64")))
        || key.passing != MirReceiverKind::Value
        || key.ty != Type::named("str")
        || key.keyword_only
    {
        return false;
    }
    let Some(entry) = function.blocks.iter().find(|b| b.label == function.entry) else {
        return false;
    };
    let [Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        receiver: Some(Operand::Place(dict)),
                        ..
                    },
                args,
                ..
            },
    }] = entry.instructions.as_slice()
    else {
        return false;
    };
    *dict == map.name
        && matches!(args.as_slice(), [MirArg { value: Operand::Place(k), .. }] if *k == key.name)
        && function.blocks.iter().any(|b| {
            b.instructions.is_empty() && matches!(b.terminator, Terminator::Return(Operand::Unit))
        })
        && fused_entry_probes(function)
            .get(target)
            .is_some_and(|probe| probe.zero_seeded)
}

/// The loans of whole elements `function` names only through their fields,
/// each with the places it names: `total.orders += 1` in
/// `match mut totals.lookup(key): case Lookup.Found(total)`. A place is read
/// by an assignment, or read or written as a loan.
pub(super) fn field_entry_loans(function: &MirFunction) -> HashMap<String, HashSet<String>> {
    let mut loans = HashMap::<String, HashSet<String>>::new();
    let mut begun = HashSet::new();
    let mut refused = HashSet::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let (reads, whole) = match instruction {
            Instruction::BeginElementLoan {
                loan, projection, ..
            } => {
                if projection.is_empty() && begun.insert(loan.as_str()) {
                    loans.entry(loan.clone()).or_default();
                } else {
                    refused.insert(loan.clone());
                }
                (false, None)
            }
            Instruction::EndLoan { loan } => (false, Some(loan)),
            Instruction::Assign { .. }
            | Instruction::ReadLoan { .. }
            | Instruction::WriteLoan { .. }
            | Instruction::Lend { mutable: false, .. }
            | Instruction::EndLend { mutable: false, .. } => (true, None),
            _ => (false, None),
        };
        let mut mentions = Vec::new();
        instruction_place_mentions(instruction, &mut mentions);
        if let Instruction::Reborrow {
            parent,
            projection,
            mutable: false,
            ..
        } = instruction
        {
            if !projection.is_empty() && !parent.contains('.') {
                loans
                    .entry(parent.clone())
                    .or_default()
                    .insert(format!("{parent}.{projection}"));
                continue;
            }
        }
        if let Instruction::Assign { target, .. } = instruction {
            // An assignment to a place inside a loan is a write this pass
            // does not follow.
            refused.insert(root(target).to_string());
        }
        for mention in mentions {
            if reads && mention.contains('.') {
                loans
                    .entry(root(mention).to_string())
                    .or_default()
                    .insert(mention.to_string());
            } else if whole.is_none_or(|loan| loan != mention) {
                refused.insert(root(mention).to_string());
            }
        }
    }
    for block in &function.blocks {
        for mention in terminator_place_mentions(&block.terminator) {
            refused.insert(root(mention).to_string());
        }
    }
    loans.retain(|loan, places| {
        begun.contains(loan.as_str()) && !refused.contains(loan) && !places.is_empty()
    });
    loans
}

/// The `contains_key` temporaries of `function` whose test and following
/// entry loan share one probe, by temporary. The loan's block has the test's
/// block as its only predecessor, so the probe is still current when the
/// loan begins.
pub(super) fn fused_entry_probes(function: &MirFunction) -> HashMap<String, FusedEntryProbe> {
    let mut predecessors = HashMap::<&str, usize>::new();
    predecessors.insert(function.entry.as_str(), 1);
    let mut mentions = HashMap::<&str, usize>::new();
    for block in &function.blocks {
        for successor in super::elements::successors(&block.terminator) {
            *predecessors.entry(successor).or_default() += 1;
        }
        let mut places = Vec::new();
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut places);
        }
        places.extend(terminator_place_mentions(&block.terminator));
        for place in places {
            *mentions.entry(root(place)).or_default() += 1;
        }
    }
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), block))
        .collect::<HashMap<_, _>>();
    let mut probes = HashMap::new();
    for block in &function.blocks {
        let Terminator::Branch {
            condition: Operand::Place(test),
            then_label,
            else_label,
        } = &block.terminator
        else {
            continue;
        };
        // A test on a field lends the field to a temporary around the test.
        let mut tail = block.instructions.iter().rev();
        let mut last = tail.next();
        let mut lent_field = None;
        if let Some(Instruction::EndLend {
            place,
            temp,
            mutable: false,
        }) = last
        {
            lent_field = Some((temp.as_str(), place.as_str()));
            last = tail.next();
        }
        let Some(Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::Dict(DictOp::ContainsKey | DictOp::ContainsKeyInt64),
                            receiver: Some(Operand::Place(map)),
                            ..
                        },
                    args,
                    ..
                },
        }) = last
        else {
            continue;
        };
        let tested = match lent_field {
            Some((temp, place)) if temp == map => place,
            Some(_) => continue,
            None => map.as_str(),
        };
        let [MirArg {
            value: Operand::Place(key),
            ..
        }] = args.as_slice()
        else {
            continue;
        };
        if target != test
            || then_label == &block.label
            || predecessors.get(then_label.as_str()) != Some(&1)
            // The branch is the test's only read.
            || mentions.get(test.as_str()) != Some(&1)
        {
            continue;
        }
        let Some(Instruction::BeginElementLoan {
            loan,
            source,
            selector: Operand::Place(selected),
            projection,
            mutable,
            ..
        }) = blocks
            .get(then_label.as_str())
            .and_then(|then| then.instructions.first())
        else {
            continue;
        };
        // `lookup(i)` with an `int64` key tests a copy of the key, made
        // just before the test, and loans the entry with the key itself.
        let copied_from = block
            .instructions
            .iter()
            .find_map(|instruction| match instruction {
                Instruction::Assign {
                    target,
                    value: Rvalue::Use(Operand::Place(from)),
                } if target == key => Some(from.as_str()),
                _ => None,
            });
        let same_key = selected == key || copied_from == Some(selected.as_str());
        if source == tested && same_key {
            probes.insert(
                test.clone(),
                FusedEntryProbe {
                    loan: loan.clone(),
                    mutable: *mutable,
                    lent: lent_field.is_some(),
                    projected: !projection.is_empty(),
                    zero_seeded: *mutable
                        && projection.is_empty()
                        && lent_field.is_none()
                        && blocks.get(else_label.as_str()).is_some_and(|missing| {
                            zero_seeded_counter(
                                blocks[then_label.as_str()],
                                missing,
                                map,
                                key,
                                &mentions,
                            )
                        }),
                },
            );
        }
    }
    probes
}

/// The read-only entry loans of `function` that are named only as call
/// arguments and `ReadLoan` sources, besides their `EndLoan`s, by loan,
/// with whether the loan is read once, later in the block that begins it.
/// `match fields.lookup(name)` whose `Found` arm passes the value to calls
/// lowers to this. When its `contains_key` test is fused (see
/// [`fused_entry_probes`]), the test copies the entry's value into a box
/// once and the reads take that box, instead of a test, a probe, and a
/// walk that copies for each read.
///
/// A clone of the loan is a read too when `dict` says the loan's source is
/// a dict: `d[k].clone()` then copies from the found value where it lies.
/// So is a call of a method of the value, as `tools[name].call(x)` makes,
/// when `lends_receiver` says the call may read it where it lies.
pub(super) fn entry_copy_loans(
    function: &MirFunction,
    dict: impl Fn(&str) -> bool,
    lends_receiver: impl Fn(&Instruction) -> bool,
) -> HashMap<String, bool> {
    let mut mentions = HashMap::<&str, usize>::new();
    let mut reads = HashMap::<&str, usize>::new();
    // A clone or a method call names its receiver twice, as the operand and
    // its place.
    let mut cloned = HashMap::<&str, usize>::new();
    let dict_loans = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan { loan, source, .. } if dict(source) => {
                Some(loan.as_str())
            }
            _ => None,
        })
        .collect::<HashSet<_>>();
    let clone_receiver =
        |instruction| clone_receiver(instruction).filter(|loan| dict_loans.contains(loan));
    let called_receiver = |instruction| {
        called_receiver(instruction)
            .filter(|loan| dict_loans.contains(loan) && lends_receiver(instruction))
    };
    for block in &function.blocks {
        let mut places = Vec::new();
        for instruction in &block.instructions {
            match instruction {
                Instruction::BeginElementLoan { .. } | Instruction::EndLoan { .. } => continue,
                Instruction::ReadLoan { loan, .. } => {
                    *reads.entry(loan.as_str()).or_default() += 1;
                }
                _ if clone_receiver(instruction).is_some() => {
                    let loan = clone_receiver(instruction).expect("checked above");
                    *reads.entry(loan).or_default() += 1;
                    *cloned.entry(loan).or_default() += 1;
                }
                Instruction::Assign {
                    value: Rvalue::Call { args, .. },
                    ..
                } => {
                    if let Some(loan) = called_receiver(instruction) {
                        *reads.entry(loan).or_default() += 1;
                        *cloned.entry(loan).or_default() += 1;
                    }
                    for arg in args {
                        if let Operand::Place(place) = &arg.value {
                            *reads.entry(place.as_str()).or_default() += 1;
                        }
                    }
                }
                _ => {}
            }
            instruction_place_mentions(instruction, &mut places);
        }
        places.extend(terminator_place_mentions(&block.terminator));
        for place in places {
            *mentions.entry(root(place)).or_default() += 1;
        }
    }
    let mut loans = HashMap::new();
    for block in &function.blocks {
        for (position, instruction) in block.instructions.iter().enumerate() {
            let Instruction::BeginElementLoan {
                loan,
                mutable: false,
                projection,
                ..
            } = instruction
            else {
                continue;
            };
            let read = reads.get(loan.as_str()).copied().unwrap_or(0);
            let named = read + cloned.get(loan.as_str()).copied().unwrap_or(0);
            // Every mention is a read of the whole value.
            if !projection.is_empty() || read == 0 || mentions.get(loan.as_str()) != Some(&named) {
                continue;
            }
            let in_block = block.instructions[position + 1..]
                .iter()
                .any(|later| match later {
                    _ if clone_receiver(later) == Some(loan.as_str()) => true,
                    _ if called_receiver(later) == Some(loan.as_str()) => true,
                    Instruction::ReadLoan { loan: read, .. } => read == loan,
                    Instruction::Assign {
                        value: Rvalue::Call { args, .. },
                        ..
                    } => args
                        .iter()
                        .any(|arg| matches!(&arg.value, Operand::Place(place) if place == loan)),
                    _ => false,
                });
            loans.insert(loan.clone(), read == 1 && in_block);
        }
    }
    loans
}

/// The entry loans of `entry_copies` (see [`entry_copy_loans`]) whose
/// every read is an argument or receiver the callee borrows, as `borrowed`
/// lists them
/// for an instruction, besides those [`lent_entry_copy_loans`] lends. The
/// borrowers only read the value while the call lasts, so the fused test
/// may hand them a box that reads the found value where the dict keeps it
/// (see `aura_direct_map_get_shadow`), and the loan's end takes it back.
pub(super) fn shadow_entry_copy_loans<'f>(
    function: &'f MirFunction,
    entry_copies: &HashMap<String, bool>,
    lent: &HashSet<String>,
    borrowed: impl Fn(&'f Instruction) -> Vec<&'f Operand>,
) -> HashSet<String> {
    let mut borrowed_reads = HashSet::<&str>::new();
    let mut other_reads = HashSet::<&str>::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        match instruction {
            Instruction::ReadLoan { loan, .. } => {
                other_reads.insert(loan.as_str());
            }
            // A clone reads its receiver while it copies it.
            _ if clone_receiver(instruction).is_some() => {
                borrowed_reads.insert(clone_receiver(instruction).expect("checked above"));
            }
            Instruction::Assign {
                value: Rvalue::Call { args, .. },
                ..
            } => {
                let borrows = borrowed(instruction);
                if let Some(place) = called_receiver(instruction) {
                    let lent = borrows
                        .iter()
                        .any(|operand| matches!(operand, Operand::Place(lent) if lent == place));
                    if lent {
                        borrowed_reads.insert(place);
                    } else {
                        other_reads.insert(place);
                    }
                }
                for arg in args {
                    if let Operand::Place(place) = &arg.value {
                        if borrows
                            .iter()
                            .any(|operand| std::ptr::eq(*operand, &arg.value))
                        {
                            borrowed_reads.insert(place.as_str());
                        } else {
                            other_reads.insert(place.as_str());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    entry_copies
        .keys()
        .filter(|loan| {
            !lent.contains(loan.as_str())
                && borrowed_reads.contains(loan.as_str())
                && !other_reads.contains(loan.as_str())
        })
        .cloned()
        .collect()
}

/// The place `instruction` clones or copies into a new value, when it is
/// such a call: `d[k].clone()` lowers to one on the entry loan.
pub(super) fn clone_receiver(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::Value(ValueOp::Clone | ValueOp::Copy),
                            receiver: Some(Operand::Place(receiver)),
                            receiver_place,
                        },
                    args,
                    ..
                },
            ..
        } if args.is_empty() && receiver_place.as_deref() == Some(receiver.as_str()) => {
            Some(receiver)
        }
        _ => None,
    }
}

/// The place whose method `instruction` calls, when the call names nothing
/// but the place as its receiver.
fn called_receiver(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Member {
                            object: Operand::Place(object),
                            receiver_place: Some(place),
                            ..
                        }
                        | CallTarget::TraitMember {
                            object: Operand::Place(object),
                            receiver_place: Some(place),
                            ..
                        },
                    ..
                },
            ..
        } if object == place => Some(place),
        _ => None,
    }
}

/// The argument of `instruction` that a host builtin reads where it lies
/// and keeps no reference to: the value `json.dumps` writes out or
/// `json.is_null` tests. Their wrappers inline to the builtin's call, so
/// no callee's signature says the argument is borrowed; the runtime entry
/// of each reads it through its box for as long as the call lasts.
pub(super) fn host_borrowed_operand(instruction: &Instruction) -> Option<&Operand> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::Host(builtin),
                        ..
                    },
                args,
                ..
            },
        ..
    } = instruction
    else {
        return None;
    };
    if !matches!(builtin.name(), "json::dumps" | "json::is_null") {
        return None;
    }
    args.first().map(|arg| &arg.value)
}

/// The entry loans of `entry_copies` (see [`entry_copy_loans`]) whose
/// every read is the one argument of `json.as_int`, `json.as_float`, or
/// `json.as_bool`. The accessor reads the value where it lies and keeps no
/// reference to it, so the fused test may lend the found value instead of
/// copying it: its address, or a copy when the dict is shared with
/// another thread or the value is not a leaf (see
/// `aura_direct_map_get_lent`). Nothing else names the dict while the loan
/// lives, so the address stays valid until the loan ends.
pub(super) fn lent_entry_copy_loans(
    function: &MirFunction,
    entry_copies: &HashMap<String, bool>,
) -> HashSet<String> {
    let mut accessor_reads = HashMap::<&str, usize>::new();
    let mut other_reads = HashSet::<&str>::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        match instruction {
            Instruction::ReadLoan { loan, .. } => {
                other_reads.insert(loan.as_str());
            }
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee: CallTarget::Runtime { op, .. },
                        args,
                        ..
                    },
                ..
            } => {
                let accessor = matches!(
                    op,
                    RuntimeOp::Host(builtin)
                        if matches!(builtin.name(), "json::as_int" | "json::as_float" | "json::as_bool")
                ) && args.len() == 1;
                for arg in args {
                    if let Operand::Place(place) = &arg.value {
                        if accessor {
                            *accessor_reads.entry(place.as_str()).or_default() += 1;
                        } else {
                            other_reads.insert(place.as_str());
                        }
                    }
                }
            }
            Instruction::Assign {
                value: Rvalue::Call { args, .. },
                ..
            } => {
                for arg in args {
                    if let Operand::Place(place) = &arg.value {
                        other_reads.insert(place.as_str());
                    }
                }
            }
            _ => {}
        }
    }
    entry_copies
        .keys()
        .filter(|loan| {
            accessor_reads.contains_key(loan.as_str()) && !other_reads.contains(loan.as_str())
        })
        .cloned()
        .collect()
}

#[cfg(test)]
#[path = "native_codegen_element_loans_tests.rs"]
mod tests;
