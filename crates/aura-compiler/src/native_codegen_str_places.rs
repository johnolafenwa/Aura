//! `text += ...` on a `str` that lies in a field, an element or an entry:
//! `log.text += piece`, `logs[i].text += piece`, and `item += piece` through
//! a `view mut`.
//!
//! MIR states such a statement as a read of the place, a new `str`, and a
//! store. Building the new `str` copies the whole text, so a loop of
//! appends takes time that grows with the square of the length. When the
//! read and the store name the same place, and nothing between them can
//! reach it, the runtime appends to the text where it lies instead. A text
//! that another value shares is copied by the append, as the store of a
//! new `str` left it alone.
//!
//! `str_append_root` does the same for a `str` a local owns.

use super::*;

/// An append to a place, as the instruction that builds the new `str`
/// opens it.
struct PlaceAppend<'i> {
    /// The place, as the read names it.
    place: &'i str,
    /// What is appended.
    added: Added<'i>,
    /// The releases between the new `str` and its store, relative to the
    /// first instruction. The release of the temporary that held the read
    /// is not among them, since the read is not made.
    releases: Vec<usize>,
    /// How many instructions the append covers.
    covered: usize,
}

enum Added<'i> {
    /// The right side of a `+`, whose span a result over the limit names.
    Operand(&'i Operand, Span),
    /// The parts of an f-string after the one that reads the place.
    Parts(&'i [MirFormatPart]),
}

/// The left side of `value`, a `+` or an f-string, and what it adds to it.
fn split_append(value: &Rvalue) -> Option<(&str, Added<'_>)> {
    match value {
        Rvalue::Binary {
            op: BinaryOp::Add,
            left: Operand::Place(left),
            right,
            span,
            ..
        } => Some((left, Added::Operand(right, *span))),
        Rvalue::FormatString { parts } => match parts.as_slice() {
            [MirFormatPart::Value(Operand::Place(left)), rest @ ..] if !rest.is_empty() => {
                Some((left, Added::Parts(rest)))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The append that `instructions` open with. `reads` gives the loan that a
/// temporary was to read, where [`appending_read`] found one.
fn place_append<'i>(
    instructions: &'i [Instruction],
    reads: impl Fn(&'i str) -> Option<&'i str>,
) -> Option<PlaceAppend<'i>> {
    if let Some(Instruction::WriteLoan { loan, value }) = instructions.first() {
        let (place, added) = split_append(value)?;
        return (place == loan).then_some(PlaceAppend {
            place,
            added,
            releases: Vec::new(),
            covered: 1,
        });
    }
    let Some(Instruction::Assign { target, value }) = instructions.first() else {
        return None;
    };
    let (left, added) = split_append(value)?;
    let place = reads(left).unwrap_or(left);
    let is_read = place != left;
    if target.contains('.') {
        return None;
    }
    let mut releases = Vec::new();
    for (index, instruction) in instructions.iter().enumerate().skip(1) {
        match instruction {
            Instruction::Release { place: released } if is_read && released == left => {}
            // A release drops a value, which may run a hook that reads the
            // place. It then sees the text it would see after the store.
            Instruction::Release { place: released }
                if !released.contains('.') && released != target =>
            {
                releases.push(index);
            }
            Instruction::Assign {
                target: stored,
                value: Rvalue::Use(Operand::MovePlace(moved)),
            }
            | Instruction::WriteLoan {
                loan: stored,
                value: Rvalue::Use(Operand::MovePlace(moved)),
            } if stored == place && moved == target => {
                return Some(PlaceAppend {
                    place,
                    added,
                    releases,
                    covered: index + 1,
                });
            }
            _ => return None,
        }
    }
    None
}

/// The temporary and the loan of `instructions` that open with a read of a
/// loan whose only use is an append to the loan: `logs[i].text += piece`
/// reads the text, then computes `piece`. The loan is exclusive, so the
/// text cannot change in between unless an instruction names the loan.
fn appending_read(instructions: &[Instruction]) -> Option<(&str, &str)> {
    let Some(Instruction::ReadLoan { target, loan }) = instructions.first() else {
        return None;
    };
    for (index, instruction) in instructions.iter().enumerate().skip(1) {
        let mut mentions = Vec::new();
        crate::mir::instruction_place_mentions(instruction, &mut mentions);
        let named = mentions.iter().any(|place| {
            let root = list_snapshots::root(place);
            root == target || root == list_snapshots::root(loan)
        });
        if !named {
            continue;
        }
        let append = place_append(&instructions[index..], |left| {
            (left == target).then_some(loan.as_str())
        })?;
        let added: Vec<&Operand> = match &append.added {
            Added::Operand(operand, _) => vec![operand],
            Added::Parts(parts) => parts.iter().flat_map(MirFormatPart::operands).collect(),
        };
        let reads_again = added.iter().any(|operand| {
            matches!(operand, Operand::Place(place) | Operand::MovePlace(place)
                if list_snapshots::root(place) == target)
        });
        let released = instructions[index..index + append.covered]
            .iter()
            .any(|step| matches!(step, Instruction::Release { place } if place == target));
        return (append.place == loan && released && !reads_again)
            .then_some((target.as_str(), loan.as_str()));
    }
    None
}

/// The static place of an append, and the selections of a view down from
/// it, which are empty for a field.
type AppendPlace = (String, Vec<DirectElementSelector>);

/// The temporaries whose read [`appending_read`] left out, with the loan
/// each was to read and the index of the read in its block.
pub(super) type AppendReads = HashMap<String, (String, usize)>;

impl FunctionCompiler<'_> {
    /// Compiles the append to a place that the instructions at `start` in
    /// `block` open with, or skips the read of one that comes later.
    /// Returns how many instructions that covers, or `None` for others.
    pub(super) fn compile_str_place_append(
        &mut self,
        block: &BasicBlock,
        start: usize,
    ) -> std::result::Result<Option<usize>, String> {
        if self.freestanding.is_some() {
            return Ok(None);
        }
        let instructions = &block.instructions[start..];
        if let Some((target, loan)) = appending_read(instructions) {
            if !self.is_str_place(target) || self.append_place(loan)?.is_none() {
                return Ok(None);
            }
            self.append_reads
                .insert(target.to_string(), (loan.to_string(), start));
            return Ok(Some(1));
        }
        let reads = std::mem::take(&mut self.append_reads);
        let append = place_append(instructions, |left| {
            reads.get(left).map(|(loan, _)| loan.as_str())
        });
        let compiled = match &append {
            Some(append) => self.compile_found_append(append),
            None => Ok(false),
        };
        let covered = append
            .filter(|_| matches!(compiled, Ok(true)))
            .map(|append| (append.covered, append.releases));
        self.append_reads = reads;
        compiled?;
        let Some((covered, releases)) = covered else {
            // What is added has a form only the ordinary path takes, which
            // reads the text first. Nothing changed it since.
            if let Some(Instruction::Assign { value, .. }) = instructions.first() {
                let read = split_append(value).and_then(|(left, _)| self.append_reads.remove(left));
                if let Some((_, read)) = read {
                    self.compile_instruction(&block.label, read, &block.instructions[read])?;
                }
            }
            return Ok(None);
        };
        for index in releases {
            let index = start + index;
            let release = &block.instructions[index];
            self.current_snapshot_instruction = index;
            self.compile_instruction(&block.label, index, release)?;
            self.after_owner_instruction(release)?;
        }
        Ok(Some(covered))
    }

    fn is_str_place(&self, place: &str) -> bool {
        self.type_of_place(place).ok() == Some(DirectType::Opaque(Type::named("str")))
    }

    /// Where the append to `place` goes, or `None` when `place` may name one
    /// of several places, or lies in words that this function holds.
    fn append_place(&self, place: &str) -> std::result::Result<Option<AppendPlace>, String> {
        if !self.is_str_place(place) {
            return Ok(None);
        }
        let resolved = self.resolve_view_place(place)?;
        let [alternative] = resolved.alternatives.as_slice() else {
            return Ok(None);
        };
        if !alternative.conditions.is_empty() || !alternative.union_payloads.is_empty() {
            return Ok(None);
        }
        let root = list_snapshots::root(&alternative.place);
        if !matches!(self.variable_types.get(root), Some(DirectType::Opaque(_))) {
            return Ok(None);
        }
        if alternative.elements.is_empty() {
            let segments: Vec<&str> = alternative.place.split('.').skip(1).collect();
            if segments.is_empty() || self.handle_class_store(root, &segments).is_some() {
                return Ok(None);
            }
        }
        Ok(Some((
            alternative.place.clone(),
            alternative.elements.clone(),
        )))
    }

    fn compile_found_append(
        &mut self,
        append: &PlaceAppend<'_>,
    ) -> std::result::Result<bool, String> {
        let Some((root, elements)) = self.append_place(append.place)? else {
            return Ok(false);
        };
        let Some((ptr, len, span)) = self.added_words(&append.added)? else {
            return Ok(false);
        };
        // The span of a `+` is packed in one word, and an f-string has none.
        let at = span.map_or(0, |span| (span.line as i64) << 32 | span.column as i64);
        let at = self.builder.iconst(types::I64, at);
        // A box the program reaches by an address takes the text directly.
        // Any other place is found by a walk down its path.
        let join_block = self.builder.create_block();
        let walk_block = self.builder.create_block();
        if let Some(slot) = self.append_slot(append.place, &root, &elements, walk_block)? {
            self.builder.call(
                self.runtime[RuntimeFn::StrSlotAppend],
                &[slot, ptr, len, at],
            );
            self.builder.jump(join_block, &[]);
        } else if let Some((list, position, span)) =
            self.appended_element(append.place, &root, &elements)?
        {
            let list = self.load_loan_list(&list, walk_block)?;
            let index = self.builder.use_var(position);
            let (line, column) = self.span_operands(span);
            self.builder.call(
                self.runtime[RuntimeFn::VecAppendText],
                &[list, index, ptr, len, at, line, column],
            );
            self.builder.jump(join_block, &[]);
        } else {
            self.builder.jump(walk_block, &[]);
        }
        self.builder.switch_to_block(walk_block);
        self.builder.seal_block(walk_block);
        let caller_owned = self.layout_scratch.clone();
        let (object, projection) = self.load_element_path_root(&root)?;
        let path = self.element_path_operands(&projection, &elements)?;
        self.builder.call(
            self.runtime[RuntimeFn::ElementPathAppendStr],
            &[
                object.values[0],
                path.path_ptr,
                path.path_len,
                path.selectors_ptr,
                path.count,
                ptr,
                len,
                at,
                path.line,
                path.column,
            ],
        );
        // The walk's temporaries end in the block that made them.
        self.release_temporary_owned_since(&caller_owned);
        self.layout_scratch = caller_owned;
        self.builder.jump(join_block, &[]);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        if elements.is_empty() {
            // As after a store to the field.
            self.publish_mutable_root_write_through(list_snapshots::root(&root))?;
            self.refresh_cleanup_registrations_for_mutation(&root)?;
        }
        self.release_all_temporary_owned();
        self.cancel_unconsumed_retains();
        Ok(true)
    }

    /// The words of what an append adds, and the span of its `+`.
    fn added_words(
        &mut self,
        added: &Added<'_>,
    ) -> std::result::Result<Option<(Val, Val, Option<Span>)>, String> {
        let (operand, span) = match added {
            Added::Operand(operand, span) => (*operand, Some(*span)),
            Added::Parts([MirFormatPart::Literal(text)]) => {
                let (ptr, len) = self.string_constant(text.as_bytes())?;
                return Ok(Some((ptr, len, None)));
            }
            Added::Parts([MirFormatPart::Value(operand @ Operand::Place(place))])
                if self.is_str_place(place)
                    && !self.deferred_str_copies.contains_key(place)
                    && !self.spliced_formats.contains_key(place) =>
            {
                (operand, None)
            }
            Added::Parts(parts) => {
                let text = self.compile_format_string(parts)?;
                let text = self.ensure_opaque(text)?;
                let (ptr, len) = self.str_box_words(text.values[0]);
                return Ok(Some((ptr, len, None)));
            }
        };
        let (ptr, len) = match operand {
            Operand::String(text) => self.string_constant(text.as_bytes())?,
            Operand::Place(place)
                if self.is_str_place(place)
                    && !self.deferred_str_copies.contains_key(place)
                    && !self.spliced_formats.contains_key(place) =>
            {
                match self.str_slot_words(operand) {
                    Some(words) => words,
                    None => {
                        let value = self.load_operand(operand)?;
                        let value = self.ensure_opaque(value)?;
                        self.str_box_words(value.values[0])
                    }
                }
            }
            _ => return Ok(None),
        };
        Ok(Some((ptr, len, span)))
    }

    /// The list whose own element `place` is, with the position and the span
    /// of the selection, when generated code can reach the list: a local, a
    /// field of one, or the element a followed loan reaches. A list of
    /// strings keeps them unboxed, so its elements have no slot.
    fn appended_element(
        &mut self,
        place: &str,
        root: &str,
        elements: &[DirectElementSelector],
    ) -> std::result::Result<Option<(element_loans::LoanList, Var, Span)>, String> {
        let [element] = elements else {
            return Ok(self.nested_text(place));
        };
        if element.kind != DirectElementKind::List || !element.projection.is_empty() {
            return Ok(None);
        }
        let list = self.loan_list(root, "list")?;
        Ok(list.map(|list| (list, element.variable, element.span)))
    }

    /// The address of the box slot that holds the text, where generated code
    /// can reach it, with a jump to `walk_block` when it cannot.
    fn append_slot(
        &mut self,
        place: &str,
        root: &str,
        elements: &[DirectElementSelector],
        walk_block: Blk,
    ) -> std::result::Result<Option<Val>, String> {
        let (object, slot) = if elements.is_empty() {
            match self.class_place(root)? {
                Some((object, slot, _)) if matches!(slot.kind, classes::SlotKind::Handle) => {
                    (self.load_root(&object)?.values[0], slot)
                }
                _ => return Ok(None),
            }
        } else {
            return self.native_append_slot(place, walk_block);
        };
        self.class_append_slot(object, &slot, walk_block).map(Some)
    }

    /// The box slot at `slot` of `object`, an instance kept in place.
    pub(super) fn class_append_slot(
        &mut self,
        object: Val,
        slot: &classes::ClassSlot,
        walk_block: Blk,
    ) -> std::result::Result<Val, String> {
        let fast_block = self.builder.create_block();
        let held_block = self.builder.create_block();
        self.emit_class_check(object, slot.access, walk_block, fast_block);
        self.builder.switch_to_block(fast_block);
        self.builder.seal_block(fast_block);
        let block = self.class_block(object);
        let address = self.builder.iadd_imm(block, i64::from(slot.offset));
        let held = self.builder.load(
            types::I64,
            MemFlags::trusted_in(AliasClass::ClassFields),
            address,
            0,
        );
        self.builder.brif(held, held_block, &[], walk_block, &[]);
        self.builder.switch_to_block(held_block);
        self.builder.seal_block(held_block);
        Ok(address)
    }
}

#[cfg(test)]
#[path = "native_codegen_str_places_tests.rs"]
mod tests;
