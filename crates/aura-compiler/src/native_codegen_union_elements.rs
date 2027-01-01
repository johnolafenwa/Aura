//! Reads an element of a list of unions, such as `list[int64 | str]`, where
//! the list keeps it.
//!
//! `for cell in cells` reads each element into a local. A union local is a
//! tag and the words of its active member, and a member that lies in a box
//! used to be copied into a new one for every read. A local that only reads
//! its element (see `native_codegen_elements.rs`) now takes the tag and the
//! box the list's own union keeps its payload in, with the flag of a lent
//! element, so its release releases nothing. A match on the local then
//! costs one call for the element, whatever its text or its object holds.
//!
//! The rules of a lent element hold here too: before an instruction that
//! may change the list, a lent local that is still to be read takes a copy.
//! A lent box never gets another owner, since a change through one owner
//! would reach the list. So a function that hands a part of the local, or
//! of a view of one, to an owner keeps the copying read (see
//! [`handed_over`]).

use std::collections::HashSet;

use super::*;
use crate::mir::ownership::{instruction_accesses, Access};

/// Whether a local of type `ty` may read its element where the list keeps
/// it: a union with a member in a box, whose other members are scalars or
/// records of them, which are copied.
pub(super) fn may_lend(ty: &DirectType) -> bool {
    let DirectType::Union(union) = ty else {
        return false;
    };
    union.owns_handles()
        && union.members.iter().all(|member| match &member.ty {
            DirectType::Scalar(_) | DirectType::Opaque(_) => true,
            DirectType::PlainClass(_) => !layout_owns_handles(&member.ty),
            _ => false,
        })
}

/// Whether `place` is the payload, or a part of it, of a member of a union
/// local that lies in no box.
pub(super) fn is_word_payload<'t>(
    place: &str,
    type_of: impl Fn(&str) -> Option<&'t DirectType>,
) -> bool {
    let Some((local, payload)) = place.split_once('.') else {
        return false;
    };
    let Some(DirectType::Union(union)) = type_of(local) else {
        return false;
    };
    let payload = payload.split('.').next().unwrap_or(payload);
    crate::mir::union_payload_projection_index(payload)
        .and_then(|index| union.members.get(index))
        .is_some_and(|member| !matches!(member.ty, DirectType::Opaque(_)))
}

/// The locals of `function` with a part, or a view of a part, that some
/// instruction takes, copies by reference, or lends to a change. A part
/// that `is_word` holds in no box, so it is copied wherever it goes.
pub(super) fn handed_over(function: &MirFunction, is_word: impl Fn(&str) -> bool) -> HashSet<&str> {
    fn root(place: &str) -> &str {
        place.split('.').next().unwrap_or(place)
    }
    let instructions = || function.blocks.iter().flat_map(|block| &block.instructions);
    let mut sources = HashMap::<&str, HashSet<&str>>::new();
    for instruction in instructions() {
        if let Instruction::BeginLoan { loan, source, .. }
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
        } = instruction
        {
            sources.entry(loan).or_default().insert(root(source));
        }
    }
    let mut taken = Vec::new();
    for instruction in instructions() {
        match instruction {
            Instruction::Retain { place } | Instruction::Lend { place, .. } => {
                if place.contains('.') || sources.contains_key(place.as_str()) {
                    taken.push(root(place));
                }
            }
            Instruction::BeginLoan { .. }
            | Instruction::BeginElementLoan { .. }
            | Instruction::Reborrow { .. }
            | Instruction::ReborrowElement { .. }
            | Instruction::ReadLoan { .. }
            | Instruction::EndLoan { .. }
            | Instruction::EndLend { .. } => {}
            _ => {
                // The MIR names a receiver that is only read as written.
                let receiver = elements::read_receiver(instruction);
                for (place, access) in instruction_accesses(instruction) {
                    if access != Access::Read
                        && !(access == Access::Writeback && Some(place) == receiver)
                        && (place.contains('.') || sources.contains_key(place))
                        && !is_word(place)
                    {
                        taken.push(root(place));
                    }
                }
            }
        }
    }
    for block in &function.blocks {
        for place in crate::mir::terminator_place_mentions(&block.terminator) {
            if !matches!(block.terminator, Terminator::Branch { .. })
                && (place.contains('.') || sources.contains_key(root(place)))
                && !is_word(place)
            {
                taken.push(root(place));
            }
        }
    }
    let mut found = HashSet::new();
    while let Some(name) = taken.pop() {
        if found.insert(name) {
            taken.extend(sources.get(name).into_iter().flatten());
        }
    }
    found
}

/// The views of `function` that begin on a payload of one of `lent`.
pub(super) fn payload_views(
    function: &MirFunction,
    lent: impl Fn(&str) -> bool,
) -> HashSet<String> {
    function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginLoan { loan, source, .. }
                if source.split_once('.').is_some_and(|(root, _)| lent(root)) =>
            {
                Some(loan.clone())
            }
            _ => None,
        })
        .collect()
}

impl FunctionCompiler<'_> {
    /// Assigns the element read `value` to lent local `target`, whose type is
    /// `union`.
    pub(super) fn compile_lent_union_assign(
        &mut self,
        target: &str,
        value: &Rvalue,
        union: &DirectUnionType,
    ) -> std::result::Result<(), String> {
        let boxed_ty = DirectType::Opaque(union.union_type.clone());
        self.lend_element = true;
        let compiled = self.compile_rvalue_for_target(value, &boxed_ty);
        self.lend_element = false;
        let flag = self.lent_element_flag.take();
        let compiled = compiled?;
        let flag_var = self.lent_elements[target];
        let zero = self.builder.iconst(types::I64, 0);
        let flag = flag.ok_or_else(|| format!("the element `{target}` reads was not lent"))?;
        let boxed = compiled.values[0];

        let lent_block = self.builder.create_block();
        let copy_block = self.builder.create_block();
        let own_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        for _ in 0..union.payload_words + 2 {
            self.builder.append_block_param(join_block, types::I64);
        }
        self.builder.brif(flag, lent_block, &[], own_block, &[]);

        // The view of the list's box for the union gives the member and its
        // word. A union with no view, such as one a thread shares, takes a
        // call, which answers -1 when the payload has to be copied.
        self.builder.switch_to_block(lent_block);
        self.builder.seal_block(lent_block);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let flags = MemFlags::trusted();
        let call_block = self.builder.create_block();
        self.builder.set_cold_block(call_block);
        let view_block = self.builder.create_block();
        let found_block = self.builder.create_block();
        self.builder.append_block_param(found_block, types::I64);
        self.builder.append_block_param(found_block, types::I64);
        let access = self.builder.uload32(flags, boxed, layout.access_offset);
        let viewed = self.builder.icmp_imm(
            IntCC::Equal,
            access,
            i64::from(aura_runtime::native_runtime::UNION_VIEW_ACCESS),
        );
        self.builder.brif(viewed, view_block, &[], call_block, &[]);
        self.builder.switch_to_block(view_block);
        self.builder.seal_block(view_block);
        let tag = self
            .builder
            .load(types::I64, flags, boxed, layout.len_offset);
        let word = self
            .builder
            .load(types::I64, flags, boxed, layout.elements_offset);
        self.builder.jump(found_block, &[tag, word]);

        self.builder.switch_to_block(call_block);
        self.builder.seal_block(call_block);
        let slot = self.builder.create_sized_stack_slot(8, 3);
        let slot = self.builder.stack_addr(types::I64, slot, 0);
        let tag = self
            .builder
            .call(self.runtime[RuntimeFn::UnionLendWord], &[boxed, slot])
            .results[0];
        let word = self.builder.load(types::I64, flags, slot, 0);
        let missed = self.builder.icmp_imm(IntCC::SignedLessThan, tag, 0);
        self.builder
            .brif(missed, copy_block, &[], found_block, &[tag, word]);
        self.builder.switch_to_block(found_block);
        self.builder.seal_block(found_block);
        let (tag, word) = {
            let found = self.builder.block_params(found_block);
            (found[0], found[1])
        };
        let one = self.builder.iconst(types::I64, 1);
        for (index, member) in union.members.iter().enumerate() {
            // A record is copied out of the box, and its words need no owner.
            if !matches!(member.ty, DirectType::PlainClass(_)) {
                continue;
            }
            let record_block = self.builder.create_block();
            let next_block = self.builder.create_block();
            let active = self.builder.icmp_imm(IntCC::Equal, tag, index as i64);
            self.builder
                .brif(active, record_block, &[], next_block, &[]);
            self.builder.switch_to_block(record_block);
            self.builder.seal_block(record_block);
            let payload = ValueRef {
                values: vec![word],
                ty: DirectType::Opaque(direct_type_to_type(&member.ty)),
            };
            let record = self.coerce_value(payload, &member.ty)?;
            let mut words = self.union_words_from_member(union, index, record)?;
            words.push(one);
            self.builder.jump(join_block, &words);
            self.builder.switch_to_block(next_block);
            self.builder.seal_block(next_block);
        }
        let mut words = vec![tag, word];
        words.resize(union.payload_words + 1, zero);
        words.push(one);
        self.builder.jump(join_block, &words);

        // A union that cannot lend its payload is copied out of the box the
        // list keeps, and a copy of the element gives its payload up.
        for (block, owned) in [(copy_block, false), (own_block, true)] {
            self.builder.switch_to_block(block);
            self.builder.seal_block(block);
            let element = ValueRef {
                values: vec![boxed],
                ty: boxed_ty.clone(),
            };
            if owned {
                self.mark_temporary_opaque_owned(&element);
            }
            let unboxed = self.unbox_inline_union(union, boxed)?;
            self.clear_temporary_union_owned(&unboxed);
            let mut words = unboxed.values;
            words.push(zero);
            self.builder.jump(join_block, &words);
        }

        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let mut words = self.builder.block_params(join_block);
        let flag = words
            .pop()
            .ok_or_else(|| "a lent union read passes its flag".to_string())?;
        // The MIR released what the local held before this read.
        self.emptied_store_root = None;
        let vars = self.local_vars(target)?;
        for (var, word) in vars.into_iter().zip(words) {
            self.builder.def_var(var, word);
        }
        self.builder.def_var(flag_var, flag);
        Ok(())
    }

    /// Gives the lent union local `name` a payload of its own, in a block
    /// its lent flag selected.
    pub(super) fn own_lent_union(
        &mut self,
        name: &str,
        union: &DirectUnionType,
    ) -> std::result::Result<(), String> {
        let vars = self.local_vars(name)?;
        let words = vars
            .iter()
            .map(|var| self.builder.use_var(*var))
            .collect::<Vec<_>>();
        let copy = self.compile_union_clone(union, &words)?;
        self.clear_temporary_union_owned(&copy);
        for (var, word) in vars.into_iter().zip(copy.values) {
            self.builder.def_var(var, word);
        }
        Ok(())
    }

    /// `loaded`, read through `loan` for a local that keeps it: a copy when
    /// the loan views the payload of a lent union.
    pub(super) fn copied_out_of_lent_union(&mut self, loan: &str, loaded: ValueRef) -> ValueRef {
        if !self.lent_union_views.contains(loan)
            || !matches!(loaded.ty, DirectType::Opaque(_))
            || self.temporary_owns_opaque(&loaded)
        {
            return loaded;
        }
        let copy = self
            .builder
            .call(self.runtime[RuntimeFn::CloneValue], &[loaded.values[0]]);
        let copy = ValueRef {
            values: copy.results,
            ty: loaded.ty,
        };
        self.mark_temporary_opaque_owned(&copy);
        copy
    }
}

#[cfg(test)]
#[path = "native_codegen_union_elements_tests.rs"]
mod tests;
