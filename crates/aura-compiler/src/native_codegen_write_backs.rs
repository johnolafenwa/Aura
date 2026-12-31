//! Skips the write back of a variant whose payloads changed where they lie.
//!
//! The end of a `match mut` arm builds the variant again from the arm's
//! locals and stores it over the old one. An arm that shares the payload's
//! box (see `native_codegen_payload_shares.rs`), as `values.append(1)` in
//! `case Column.Whole(values):` does, has changed the payload where the
//! variant keeps it. Building the variant again made a new box around the
//! same payload, which first had to be copied, since the old variant still
//! held it. Generated code now compares the arm's boxes with the ones the
//! variant holds. When each is the same box, it stores the scalar payloads
//! in the variant and lets go of the arm's references. Otherwise it builds
//! the variant as before.
//!
//! Only the variant's own box is changed, and only while nothing else holds
//! it, so nothing can tell a change in place from a new variant there.

use super::classes::SlotKind;
use super::*;

/// The write back a block consists of.
struct WriteBack<'f> {
    enum_name: &'f str,
    variant: &'f str,
    payloads: &'f [Operand],
    scrutinee: &'f str,
}

/// The write back `block` consists of: the retains of the payloads, the
/// variant, the releases of the payloads and of the old value, and the store
/// of the new one.
fn write_back(block: &BasicBlock) -> Option<WriteBack<'_>> {
    let mut steps = block.instructions.iter().peekable();
    let mut retained = HashSet::new();
    while let Some(Instruction::Retain { place }) = steps.peek() {
        retained.insert(place.as_str());
        steps.next();
    }
    let Instruction::Assign {
        target: built,
        value:
            Rvalue::EnumVariant {
                enum_name,
                variant_name,
                payloads,
            },
    } = steps.next()?
    else {
        return None;
    };
    let named = payloads
        .iter()
        .filter_map(|payload| match payload {
            Operand::Place(place) => Some(place.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    if retained.is_empty() || !retained.is_subset(&named) {
        return None;
    }
    let mut released = HashSet::new();
    while let Some(Instruction::Release { place }) = steps.peek() {
        released.insert(place.as_str());
        steps.next();
    }
    match steps.next()? {
        Instruction::Retain { place } if place == built => {}
        _ => return None,
    }
    let Instruction::Assign {
        target: scrutinee,
        value: Rvalue::Use(Operand::Place(stored)),
    } = steps.next()?
    else {
        return None;
    };
    // Every reference of the arm ends here, and nothing else does.
    released.remove(scrutinee.as_str());
    let ends = matches!(steps.next()?, Instruction::Release { place } if place == built);
    (stored == built
        && ends
        && steps.next().is_none()
        && released == retained
        && !named.contains(scrutinee.as_str()))
    .then_some(WriteBack {
        enum_name,
        variant: variant_name,
        payloads,
        scrutinee,
    })
}

impl FunctionCompiler<'_> {
    /// Starts `block`, the write back of a variant, with the test that finds
    /// its payloads in place. The block's instructions then follow for a
    /// variant that has to be built again, and the result is where both ways
    /// meet. `None`, with nothing compiled, for any other block.
    pub(super) fn begin_variant_write_back(
        &mut self,
        block: &BasicBlock,
    ) -> std::result::Result<Option<Blk>, String> {
        if self.freestanding.is_some() {
            return Ok(None);
        }
        let Some(found) = write_back(block) else {
            return Ok(None);
        };
        let Ok(ty) = self.type_of_place(found.scrutinee) else {
            return Ok(None);
        };
        if !matches!(&ty, DirectType::Opaque(Type::Named(name, _)) if name == found.enum_name) {
            return Ok(None);
        }
        let Some(record) = self.enum_record_of(&ty)? else {
            return Ok(None);
        };
        let Some(variant) = record.variant_index(found.variant) else {
            return Ok(None);
        };
        if record.json || found.payloads.len() != record.payload_count(variant) {
            return Ok(None);
        }
        // Each payload is a box the arm shares, or scalars it holds.
        let mut boxes = Vec::new();
        let mut scalars = Vec::new();
        for (index, payload) in found.payloads.iter().enumerate() {
            let Operand::Place(place) = payload else {
                return Ok(None);
            };
            if place.contains('.')
                || self.loan_locals.contains(place)
                || self.view_places.contains_key(place)
            {
                return Ok(None);
            }
            let payload_ty = self.local_type(place)?;
            let Some(slot) = record.payload_slot(variant, index, &payload_ty) else {
                return Ok(None);
            };
            match slot.kind {
                SlotKind::Handle
                    if matches!(payload_ty, DirectType::Opaque(_))
                        && self.tracked_roots.contains(place)
                        && !self.lent_elements.contains_key(place)
                        && !self.lent_places.contains(place)
                        && !self.lookup_slots.contains(place)
                        && !self.result_slots.contains_key(place)
                        && !self.tuple_slots.contains_key(place) =>
                {
                    boxes.push((place, slot.offset));
                }
                SlotKind::Leaves(leaves) => scalars.push((place, leaves)),
                _ => return Ok(None),
            }
        }
        if boxes.is_empty() {
            return Ok(None);
        }

        let (object, copy) = if found.scrutinee.contains('.') {
            let place = Operand::Place(found.scrutinee.to_string());
            let (loaded, copy) = self.load_borrowed_field(&place, &ty)?;
            let word = loaded.values[0];
            if self.temporary_owns_opaque(&loaded) {
                self.clear_temporary_opaque_owned(&loaded);
                (word, Some(word))
            } else {
                (word, Some(copy))
            }
        } else if self.tracked_roots.contains(found.scrutinee)
            && !self.loan_locals.contains(found.scrutinee)
        {
            (self.load_root(found.scrutinee)?.values[0], None)
        } else {
            return Ok(None);
        };

        let build_block = self.builder.create_block();
        let typed_block = self.builder.create_block();
        let same_block = self.builder.create_block();
        let join_block = self.builder.create_block();
        let present_block = self.builder.create_block();
        self.builder
            .brif(object, present_block, &[], build_block, &[]);
        self.builder.switch_to_block(present_block);
        self.builder.seal_block(present_block);
        self.emit_variant_check(
            object,
            &record,
            variant,
            build_block,
            build_block,
            typed_block,
        );
        self.builder.switch_to_block(typed_block);
        self.builder.seal_block(typed_block);
        let ownership = aura_runtime::native_runtime::direct_ownership_layout();
        let flags = MemFlags::trusted();
        let holders = self
            .builder
            .uload32(flags, object, ownership.ref_count_offset);
        let mut same = self.builder.icmp_imm(IntCC::Equal, holders, 1);
        let fields = self.class_block(object);
        for (place, offset) in &boxes {
            let held = self.builder.load(types::I64, flags, fields, *offset);
            let local = self.load_root(place)?.values[0];
            let kept = self.builder.icmp(IntCC::Equal, held, local);
            same = self.builder.band(same, kept);
        }
        self.builder.brif(same, same_block, &[], build_block, &[]);

        self.builder.switch_to_block(same_block);
        self.builder.seal_block(same_block);
        for (place, leaves) in scalars {
            let value = self.load_root(place)?;
            for (leaf, word) in leaves.into_iter().zip(value.values) {
                self.store_leaf(leaf, word, fields);
            }
        }
        for (place, _) in &boxes {
            self.release_root(place)?;
        }
        if let Some(copy) = copy {
            self.release_opaque_handle(copy);
        }
        self.builder.jump(join_block, &[]);

        self.builder.switch_to_block(build_block);
        self.builder.seal_block(build_block);
        if let Some(copy) = copy {
            self.release_opaque_handle(copy);
        }
        Ok(Some(join_block))
    }
}

#[cfg(test)]
#[path = "native_codegen_write_backs_tests.rs"]
mod tests;
