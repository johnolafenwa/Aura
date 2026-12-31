//! Reads a collection through a view as through a parameter that borrows it.
//!
//! `view names = data.names[k]` begins a loan, and each `names[i]` after it
//! read the loan into a temporary, used that once, and released it. A
//! collection lies in a box, so each read took and gave back a reference to
//! the box. Where the collection has no box of its own, as a value of a
//! dictionary has none, each read made a copy. And generated code knows the
//! list behind a local or a parameter far better than one behind a loan: it
//! reads the list's view once before a loop, and an element where it lies.
//!
//! This pass, which runs on native code's copy of the module, gives such a
//! loan a *view local*. It is filled when the loan begins, and the reads
//! name it in place of the loan, as they would name a parameter:
//!
//! - It holds the box the viewed place keeps, with no reference of its own,
//!   when generated code finds that box: the place is a local, a field of an
//!   object kept in place, or an element a followed loan reaches.
//! - Otherwise it holds a copy, made once, which the end of the loan
//!   releases.
//!
//! The loan reads only, so nothing changes or moves the collection before it
//! ends. Mutable loans, and loans read once where they begin, stay as they
//! were.

use std::collections::{HashMap, HashSet};

use super::nested_reads::{is_collection, names_of, only_reads, operation, root};
use super::*;
use crate::mir::{terminator_place_mentions, MirLocalType};

/// What the name of each view local starts with.
pub(super) const VIEW: &str = "%view_of";

/// Whether `local` is a view local.
pub(super) fn is_view_local(local: &str) -> bool {
    local.starts_with(VIEW)
}

pub(super) fn hold_views(module: &mut MirModule) {
    if module.ownership != crate::mir::MirOwnership::Explicit {
        return;
    }
    for function in module.functions.iter_mut().chain(module.top_level.as_mut()) {
        hold_views_in(function);
    }
}

/// A loan that may get a view local.
struct View {
    block: usize,
    ty: Type,
}

/// The place of an instruction: its block and its index there.
type At = (usize, usize);

/// What becomes of an instruction that reads through a view.
enum Change {
    /// Leaves out the read of a loan, or its release.
    Remove(String),
    /// Names the view local of the loan in place of a name.
    Rename(String, String),
}

fn hold_views_in(function: &mut MirFunction) {
    let views = shared_views(function);
    if views.is_empty() {
        return;
    }
    let mut mentions: HashMap<&str, usize> = HashMap::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            for name in names_of(instruction)
                .into_iter()
                .map(root)
                .collect::<HashSet<_>>()
            {
                *mentions.entry(name).or_insert(0) += 1;
            }
        }
        for name in terminator_place_mentions(&block.terminator) {
            *mentions.entry(root(name)).or_insert(0) += 1;
        }
    }
    let mut changes: HashMap<At, Change> = HashMap::new();
    let mut used: HashMap<String, Vec<usize>> = HashMap::new();
    // An element is found faster in a local's list than in a loan's.
    let mut selected = HashSet::new();
    for (at, block) in function.blocks.iter().enumerate() {
        for (index, instruction) in block.instructions.iter().enumerate() {
            let read = match instruction {
                Instruction::ReadLoan { target, loan } if views.contains_key(loan) => {
                    let Some(found) = read_once(&block.instructions, index, target, &mentions)
                    else {
                        continue;
                    };
                    for (position, removed) in found {
                        let change = if removed {
                            Change::Remove(loan.clone())
                        } else {
                            Change::Rename(target.clone(), loan.clone())
                        };
                        changes.insert((at, position), change);
                    }
                    loan
                }
                Instruction::ReborrowElement {
                    parent,
                    mutable: false,
                    ..
                } if views.contains_key(parent) => {
                    changes.insert((at, index), Change::Rename(parent.clone(), parent.clone()));
                    selected.insert(parent.clone());
                    parent
                }
                Instruction::Assign { .. } => {
                    let Some(read) = operation(instruction).filter(|read| {
                        views.contains_key(read.receiver)
                            && only_reads(read.op)
                            && read.stays_away_from(read.receiver)
                    }) else {
                        continue;
                    };
                    let loan = read.receiver.to_string();
                    changes.insert((at, index), Change::Rename(loan.clone(), loan.clone()));
                    used.entry(loan).or_default().push(at);
                    continue;
                }
                _ => continue,
            };
            used.entry(read.clone()).or_default().push(at);
        }
    }
    let mut held = used
        .into_iter()
        .filter(|(loan, blocks)| {
            blocks.len() > 1
                || selected.contains(loan)
                || repeats(function, blocks[0], views[loan].block)
        })
        .map(|(loan, _)| loan)
        .collect::<Vec<_>>();
    held.sort();
    if held.is_empty() {
        return;
    }
    let locals = held
        .into_iter()
        .enumerate()
        .map(|(index, loan)| (loan, format!("{VIEW}{index}")))
        .collect::<HashMap<_, _>>();
    for (loan, local) in &locals {
        function.local_types.push(MirLocalType {
            name: local.clone(),
            ty: views[loan].ty.clone(),
        });
    }
    function
        .local_types
        .sort_by(|left, right| left.name.cmp(&right.name));
    for (at, block) in function.blocks.iter_mut().enumerate() {
        let instructions = std::mem::take(&mut block.instructions);
        for (index, mut instruction) in instructions.into_iter().enumerate() {
            match changes.get(&(at, index)) {
                Some(Change::Remove(loan)) if locals.contains_key(loan) => continue,
                Some(Change::Rename(from, loan)) => {
                    if let Some(local) = locals.get(loan) {
                        rename(&mut instruction, from, local);
                    }
                }
                _ => {}
            }
            let begun = match &instruction {
                Instruction::BeginLoan { loan, .. }
                | Instruction::BeginElementLoan { loan, .. }
                | Instruction::Reborrow { loan, .. }
                | Instruction::ReborrowElement { loan, .. } => {
                    locals.get(loan).map(|local| Instruction::ReadLoan {
                        target: local.clone(),
                        loan: loan.clone(),
                    })
                }
                Instruction::EndLoan { loan } => {
                    if let Some(local) = locals.get(loan) {
                        block.instructions.push(Instruction::Release {
                            place: local.clone(),
                        });
                    }
                    None
                }
                _ => None,
            };
            block.instructions.push(instruction);
            block.instructions.extend(begun);
        }
    }
}

/// The loans that lead to one `function` returns. The caller gets the path
/// from the parameter to the returned place, so each step of it stays a loan.
pub(super) fn returned_paths(function: &MirFunction) -> HashSet<String> {
    let mut returned = HashSet::new();
    let mut parents: HashMap<&str, Vec<&str>> = HashMap::new();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        match instruction {
            Instruction::ReturnLoan { loan, .. } => {
                returned.insert(loan.clone());
            }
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
            } => parents.entry(loan).or_default().push(root(source)),
            _ => {}
        }
    }
    let mut work = returned.iter().cloned().collect::<Vec<_>>();
    while let Some(loan) = work.pop() {
        for parent in parents.get(loan.as_str()).into_iter().flatten() {
            if returned.insert((*parent).to_string()) {
                work.push((*parent).to_string());
            }
        }
    }
    returned
}

/// The loans of `function` that read one collection, begin at one place, and
/// end on every way out.
fn shared_views(function: &MirFunction) -> HashMap<String, View> {
    let mut views = HashMap::new();
    let mut rejected = returned_paths(function);
    for (at, block) in function.blocks.iter().enumerate() {
        for instruction in &block.instructions {
            let (loan, mutable) = match instruction {
                Instruction::BeginLoan { loan, mutable, .. }
                | Instruction::BeginElementLoan { loan, mutable, .. }
                | Instruction::Reborrow { loan, mutable, .. }
                | Instruction::ReborrowElement { loan, mutable, .. } => (loan, *mutable),
                Instruction::BeginReturnedLoan { loan, .. }
                | Instruction::WriteLoan { loan, .. } => {
                    rejected.insert(loan.clone());
                    continue;
                }
                _ => continue,
            };
            let ty = function
                .local_types
                .iter()
                .find(|local| local.name == *loan)
                .map(|local| local.ty.clone())
                .filter(is_collection);
            let Some(ty) = ty.filter(|_| !mutable) else {
                rejected.insert(loan.clone());
                continue;
            };
            if views.insert(loan.clone(), View { block: at, ty }).is_some() {
                rejected.insert(loan.clone());
            }
        }
    }
    views.retain(|loan, _| !rejected.contains(loan));
    views
}

/// The instructions that name `temp`, which the instruction at `index` reads
/// a loan into, when they are one operation that only reads it, facts about
/// its indexes, and its release. The read and the release come marked.
fn read_once(
    instructions: &[Instruction],
    index: usize,
    temp: &str,
    mentions: &HashMap<&str, usize>,
) -> Option<Vec<(usize, bool)>> {
    let mut found = vec![(index, true)];
    let mut operations = 0;
    for (position, instruction) in instructions.iter().enumerate().skip(index + 1) {
        if !names_of(instruction)
            .into_iter()
            .any(|name| root(name) == temp)
        {
            continue;
        }
        match instruction {
            Instruction::Release { place } if place == temp => {
                found.push((position, true));
                return (operations == 1 && mentions.get(temp) == Some(&found.len()))
                    .then_some(found);
            }
            Instruction::IndexInRange { list, index } if list == temp && root(index) != temp => {}
            instruction => {
                let read = operation(instruction)?;
                if read.receiver != temp || !only_reads(read.op) || !read.stays_away_from(temp) {
                    return None;
                }
                operations += 1;
            }
        }
        found.push((position, false));
    }
    None
}

/// Whether the block `at` can run again without `begun` running before it.
fn repeats(function: &MirFunction, at: usize, begun: usize) -> bool {
    let index = function
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.label.as_str(), index))
        .collect::<HashMap<_, _>>();
    let next = |block: usize| {
        direct_terminator_successors(&function.blocks[block].terminator)
            .into_iter()
            .filter_map(|label| index.get(label).copied())
            .collect::<Vec<_>>()
    };
    let mut seen = HashSet::new();
    let mut work = next(at);
    while let Some(block) = work.pop() {
        if block == begun || !seen.insert(block) {
            continue;
        }
        if block == at {
            return true;
        }
        work.extend(next(block));
    }
    false
}

/// Makes `instruction` read the collection in `local`, not in `from`.
fn rename(instruction: &mut Instruction, from: &str, local: &str) {
    if let Instruction::ReborrowElement {
        loan,
        selector,
        projection,
        span,
        proved,
        ..
    } = instruction
    {
        *instruction = Instruction::BeginElementLoan {
            loan: std::mem::take(loan),
            source: local.to_string(),
            selector: selector.clone(),
            projection: std::mem::take(projection),
            mutable: false,
            span: *span,
            checked: true,
            proved: *proved,
        };
        return;
    }
    let renamed = HashMap::from([(from.to_string(), local.to_string())]);
    peeled_loops::rename_instruction(instruction, &renamed);
}

impl FunctionCompiler<'_> {
    /// Fills the view local `target` when `loan` begins (see the module
    /// documentation). Returns false for any other local.
    pub(super) fn fill_view_local(
        &mut self,
        target: &str,
        loan: &str,
    ) -> std::result::Result<bool, String> {
        if !is_view_local(target) {
            return Ok(false);
        }
        let target_var = self.local_vars(target)?[0];
        let owned = self.declare_word_var();
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(owned, zero);
        self.builder.def_var(target_var, zero);
        let slow_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        if let Some(boxed) = self.viewed_box(loan, slow_block)? {
            let found_block = self.builder.create_block();
            self.builder.brif(boxed, found_block, &[], slow_block, &[]);
            self.builder.switch_to_block(found_block);
            self.builder.seal_block(found_block);
            self.builder.def_var(target_var, boxed);
        } else {
            self.builder.jump(slow_block, &[]);
            self.builder.switch_to_block(slow_block);
            self.builder.seal_block(slow_block);
            self.copy_viewed(target, loan, target_var, owned)?;
            self.builder.jump(join_block, &[]);
            self.builder.switch_to_block(join_block);
            self.builder.seal_block(join_block);
            self.keep_view_copy(target, loan, owned);
            return Ok(true);
        }
        self.builder.jump(join_block, &[]);
        self.builder.set_cold_block(slow_block);
        self.builder.switch_to_block(slow_block);
        self.builder.seal_block(slow_block);
        self.copy_viewed(target, loan, target_var, owned)?;
        self.builder.jump(join_block, &[]);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        self.keep_view_copy(target, loan, owned);
        Ok(true)
    }

    fn keep_view_copy(&mut self, target: &str, loan: &str, owned: Var) {
        self.view_local_copies.insert(target.to_string(), owned);
        self.viewed_loan_copies.insert(loan.to_string(), owned);
    }

    /// Frees the copy the view local of `loan` holds, when a `try` leaves
    /// with an error while the loan lives. Its `Release` stands on the
    /// other paths.
    pub(super) fn release_view_copy(&mut self, loan: &str) {
        if let Some(&owned) = self.viewed_loan_copies.get(loan) {
            let copy = self.builder.use_var(owned);
            self.release_opaque_handle(copy);
        }
    }

    /// Reads the loan as any read of it does, into a value of its own.
    fn copy_viewed(
        &mut self,
        target: &str,
        loan: &str,
        target_var: Var,
        owned: Var,
    ) -> std::result::Result<(), String> {
        let caller_owned = self.layout_scratch.clone();
        let ty = self.local_type(target)?;
        let value = self.load_place(loan)?;
        let value = self.coerce_value(value, &ty)?;
        let word = if self.temporary_owns_opaque(&value) {
            self.clear_temporary_opaque_owned(&value);
            value.values[0]
        } else {
            self.retain_opaque_handle(value.values[0])
        };
        self.builder.def_var(target_var, word);
        self.builder.def_var(owned, word);
        self.release_temporary_owned_since(&caller_owned);
        self.layout_scratch = caller_owned;
        Ok(())
    }

    /// The box the place `loan` views keeps its collection in, or 0, when
    /// generated code can find it; it branches to `slow_block` where it
    /// finds none. It takes no reference.
    fn viewed_box(
        &mut self,
        loan: &str,
        slow_block: Blk,
    ) -> std::result::Result<Option<Val>, String> {
        if let Some(address) = self.followed_slot(loan) {
            let address = self.builder.use_var(address);
            let found_block = self.builder.create_block();
            self.builder
                .brif(address, found_block, &[], slow_block, &[]);
            self.builder.switch_to_block(found_block);
            self.builder.seal_block(found_block);
            return Ok(Some(self.builder.load(
                types::I64,
                MemFlags::trusted(),
                address,
                0,
            )));
        }
        let fields = MemFlags::trusted_in(AliasClass::ClassFields);
        if let Some(place) = self.entry_field_loans.get(loan).cloned() {
            if let Some((address, slot, _)) = self.entry_field(&place)? {
                let block = self.entry_block(address, slow_block);
                return Ok(Some(self.builder.load(
                    types::I64,
                    fields,
                    block,
                    slot.offset,
                )));
            }
        }
        let Some(view) = self.view_places.get(loan) else {
            return Ok(None);
        };
        let [viewed] = view.alternatives.as_slice() else {
            return Ok(None);
        };
        if !viewed.elements.is_empty()
            || !viewed.conditions.is_empty()
            || !viewed.union_payloads.is_empty()
        {
            return Ok(None);
        }
        let place = viewed.place.clone();
        if !place.contains(['.', '[']) {
            if self.view_places.contains_key(&place)
                || !matches!(self.variable_types.get(&place), Some(DirectType::Opaque(_)))
            {
                return Ok(None);
            }
            let boxed = self.local_vars(&place)?[0];
            return Ok(Some(self.builder.use_var(boxed)));
        }
        let Some((root, slot, _)) = self.class_place(&place)? else {
            return Ok(None);
        };
        if !matches!(slot.kind, classes::SlotKind::Handle) {
            return Ok(None);
        }
        let object = self.load_root(&root)?.values[0];
        let fast_block = self.builder.create_block();
        self.emit_class_check(object, slot.access, slow_block, fast_block);
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(object);
        Ok(Some(self.builder.load(
            types::I64,
            fields,
            block,
            slot.offset,
        )))
    }

    /// Ends the view local `place`: releases the copy it holds, if any.
    /// Returns false for any other local.
    pub(super) fn end_view_local(&mut self, place: &str) -> std::result::Result<bool, String> {
        if !is_view_local(place) {
            return Ok(false);
        }
        let owned = *self
            .view_local_copies
            .get(place)
            .ok_or_else(|| format!("direct backend ended view `{place}` before it began"))?;
        let target_var = self.local_vars(place)?[0];
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(target_var, zero);
        let copy = self.builder.use_var(owned);
        self.builder.def_var(owned, zero);
        self.release_opaque_handle(copy);
        Ok(true)
    }
}

#[cfg(test)]
#[path = "native_codegen_view_locals_tests.rs"]
mod tests;
