//! One probe for a dict test and the read that follows it.
//!
//! `match ages.lookup(name): case Lookup.Found(age)` with a value that is
//! copied lowers to a `contains_key` test whose found side begins with
//! `ages[name]`, and `if name in ages: age = ages[name]` lowers the same
//! way. Each hashed the key and walked the table on its own. When the read
//! is the first thing the found side does, the test finds the value and the
//! read takes what the test found.
//!
//! The value is an `int64`, which the test copies into a word, or a tuple of
//! scalars held as words (see `native_codegen_scalar_tuples.rs`), whose
//! entry the test finds and the read copies the elements from.

use super::*;

/// What a compiled test found for the read that follows it.
#[derive(Clone, Copy, Debug)]
enum Found {
    /// The `int64` itself, or zero.
    Word(Var),
    /// The entry, as [`FunctionCompiler::probe_entry`] gives it.
    Slot(Var),
}

/// The tests of one function that find the value for the read after them.
#[derive(Debug, Default)]
pub(super) struct EntryReads {
    /// The local each read assigns, by the local its test assigns.
    tests: HashMap<String, String>,
    /// What each compiled test found, by the local the read assigns.
    found: HashMap<String, Found>,
}

/// The dict, the key, and the operation of `value` when it is a read or a
/// test of a dict held in a local.
fn dict_call(value: &Rvalue) -> Option<(DictOp, &str, &Operand)> {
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
        return None;
    };
    (!map.contains('.')).then_some((*op, map, &args.first()?.value))
}

/// The dict and the key of `value` when it is `dict[key]`.
pub(super) fn entry_read(value: &Rvalue) -> Option<(&str, &Operand)> {
    match dict_call(value)? {
        (DictOp::Index, map, key) => Some((map, key)),
        _ => None,
    }
}

/// The place the last of `instructions` to assign `local` copied, or
/// `local` itself.
fn copied_from<'a>(instructions: &'a [Instruction], local: &'a str) -> &'a str {
    let copy = instructions
        .iter()
        .rev()
        .find_map(|instruction| match instruction {
            Instruction::Assign { target, value } if target == local => Some(value),
            _ => None,
        });
    match copy {
        Some(Rvalue::Use(Operand::Place(source))) => source,
        _ => local,
    }
}

/// `instructions` without an `EndLend` at their end, and the place and the
/// temporary it names.
fn without_lend(instructions: &[Instruction]) -> (&[Instruction], Option<(&str, &str)>) {
    match instructions {
        [before @ .., Instruction::EndLend { place, temp, .. }] => {
            (before, Some((place.as_str(), temp.as_str())))
        }
        _ => (instructions, None),
    }
}

/// The dict an operation on `map` reads: `map`, or the place `lent` lends
/// to it.
fn lent_place<'a>(map: &'a str, lent: Option<(&'a str, &str)>) -> Option<&'a str> {
    match lent {
        Some((place, temp)) => (temp == map).then_some(place),
        None => Some(map),
    }
}

/// The `contains_key` tests of `function` whose found side begins with a
/// read of the same entry, each with the local that read assigns. The found
/// side is reached from the test alone, so nothing runs between the two.
pub(super) fn entry_read_tests(function: &MirFunction) -> HashMap<String, String> {
    let mut predecessors = HashMap::<&str, usize>::new();
    predecessors.insert(function.entry.as_str(), 1);
    for block in &function.blocks {
        for successor in super::elements::successors(&block.terminator) {
            *predecessors.entry(successor).or_default() += 1;
        }
    }
    let blocks = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), block))
        .collect::<HashMap<_, _>>();
    let mut tests = HashMap::new();
    for block in &function.blocks {
        let Terminator::Branch {
            condition: Operand::Place(test),
            then_label,
            ..
        } = &block.terminator
        else {
            continue;
        };
        let (tail, lent) = without_lend(&block.instructions);
        let Some((Instruction::Assign { target, value }, before)) = tail.split_last() else {
            continue;
        };
        let Some((DictOp::ContainsKey | DictOp::ContainsKeyInt64, map, Operand::Place(tested))) =
            dict_call(value)
        else {
            continue;
        };
        let Some(map) = lent_place(map, lent) else {
            continue;
        };
        if target != test || predecessors.get(then_label.as_str()) != Some(&1) {
            continue;
        }
        let Some(found) = blocks.get(then_label.as_str()) else {
            continue;
        };
        // An `int64` key is copied to a temporary for each of the two.
        let (copy, rest) = match found.instructions.as_slice() {
            [copy @ Instruction::Assign {
                target,
                value: Rvalue::Use(Operand::Place(_)),
            }, rest @ ..]
                if target.starts_with("%t") =>
            {
                (std::slice::from_ref(copy), rest)
            }
            rest => (&[][..], rest),
        };
        let (read, lent) = match rest {
            [Instruction::Lend { place, temp, .. }, read, ..] => {
                (read, Some((place.as_str(), temp.as_str())))
            }
            [read, ..] => (read, None),
            [] => continue,
        };
        let Instruction::Assign {
            target: assigned,
            value: read,
        } = read
        else {
            continue;
        };
        let Some((read_map, Operand::Place(key))) = entry_read(read) else {
            continue;
        };
        if lent_place(read_map, lent) == Some(map)
            && copied_from(copy, key) == copied_from(before, tested)
        {
            tests.insert(test.clone(), assigned.clone());
        }
    }
    tests
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_entry_reads(&mut self, function: &MirFunction) {
        self.entry_reads.tests = entry_read_tests(function);
    }

    /// The type of the keys of the dict local `map`, when generated code may
    /// follow its entries.
    fn followed_dict_key(&self, map: &str) -> Option<Type> {
        // A field's dict is lent where it lies, or moved to a box of its own
        // for the lend.
        let borrowed = self.lent_elements.contains_key(map)
            || (self.lent_temps.contains_key(map) && !self.field_lends.contains_key(map))
            || self.lookup_slots.contains(map)
            || self.lent_places.contains(map);
        match self.variable_types.get(map) {
            Some(DirectType::Opaque(Type::Named(name, types))) if name == "dict" && !borrowed => {
                types.first().cloned()
            }
            _ => None,
        }
    }

    /// Calls the lookup that fits the type of `key`: `int64` with the key's
    /// word, `text` with the bytes of a `str`, or `boxed` with a box of any
    /// other. Each takes the dict first and `extra` last.
    fn call_entry_lookup(
        &mut self,
        map: &str,
        key: &Operand,
        [int64, text, boxed]: [RuntimeFn; 3],
        extra: &[Val],
    ) -> std::result::Result<Option<Val>, String> {
        let Some(key_ty) = self.followed_dict_key(map) else {
            return Ok(None);
        };
        let direct = ensure_direct_type(&key_ty, &self.classes, "dict key")?;
        let map = self.load_root(map)?.values[0];
        let baseline = self.layout_scratch.clone();
        let (function, mut words) = if direct == DirectType::Scalar(ScalarKind::Int64) {
            let key = self.load_operand_for_target(key, &direct)?;
            let key = self.coerce_value(key, &direct)?;
            (int64, vec![map, key.values[0]])
        } else if key_ty == Type::named("str") {
            let text = self.runtime[text];
            if let Some(found) = self.call_with_held_str_key(key, map, text, extra)? {
                return Ok(Some(found));
            }
            let key = self.load_operand_as_opaque_direct(key, &direct)?;
            let (ptr, len) = self.str_box_words(key.values[0]);
            let arguments = [&[map, ptr, len], extra].concat();
            let found = self.builder.call(text, &arguments).results[0];
            self.release_temporary_owned_since(&baseline);
            self.layout_scratch = baseline;
            return Ok(Some(found));
        } else {
            let key = self.load_operand_as_opaque_direct(key, &direct)?;
            (boxed, vec![map, key.values[0]])
        };
        words.extend_from_slice(extra);
        let found = self.builder.call(self.runtime[function], &words).results[0];
        self.release_temporary_owned_since(&baseline);
        self.layout_scratch = baseline;
        Ok(Some(found))
    }

    /// Finds the entry of `key` in the dict local `map`: the address of its
    /// value, 1 for an entry generated code must not follow, or 0 for none.
    /// The address is good until the next use of the dict. Returns `None`,
    /// with nothing emitted, for a dict whose entries are never followed.
    pub(super) fn probe_entry(
        &mut self,
        map: &str,
        key: &Operand,
        mutable: bool,
    ) -> std::result::Result<Option<Val>, String> {
        let mutable = self.builder.iconst(types::I64, i64::from(mutable));
        if self.followed_dict_key(map).is_some() {
            if let Some([key, count, kinds]) = self.tuple_key_words(key)? {
                let map = self.load_root(map)?.values[0];
                let probe = self.runtime[RuntimeFn::MapProbeSlotWords];
                let found = self.builder.call(probe, &[map, key, count, kinds, mutable]);
                return Ok(Some(found.results[0]));
            }
        }
        let probes = [
            RuntimeFn::MapProbeSlotInt64,
            RuntimeFn::MapProbeSlotView,
            RuntimeFn::MapProbeSlot,
        ];
        self.call_entry_lookup(map, key, probes, &[mutable])
    }

    /// What a probe of the dict local `map` found, as code after the lend of
    /// `map` may use it. A lend of the field's own box leaves the entry where
    /// it is. Any other lends a copy, or takes the dict out, so an address
    /// becomes 1.
    pub(super) fn slot_after_lend(&mut self, map: &str, slot: Val) -> Val {
        let Some(lend) = self.field_lends.get(map) else {
            return slot;
        };
        let lent = self.builder.use_var(lend.lent);
        let found = self.builder.icmp_imm(IntCC::NotEqual, slot, 0);
        let found = self.builder.uextend(types::I64, found);
        let in_place = self.builder.icmp_imm(IntCC::NotEqual, lent, 0);
        self.builder.select(in_place, slot, found)
    }

    /// Lowers the test `target = value` to a lookup that also finds what the
    /// read after it takes. Returns `None` for any other test.
    pub(super) fn compile_entry_read_test(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> std::result::Result<Option<ValueRef>, String> {
        let Some(read) = self.entry_reads.tests.get(target).cloned() else {
            return Ok(None);
        };
        let Some((_, map, key)) = dict_call(value) else {
            return Ok(None);
        };
        let found = if self.scalar_tuples.has_local(&read) {
            let Some(slot) = self.probe_entry(map, key, false)? else {
                return Ok(None);
            };
            let followed = self.slot_after_lend(map, slot);
            let variable = self.declare_word_var();
            self.builder.def_var(variable, followed);
            self.entry_reads.found.insert(read, Found::Slot(variable));
            slot
        } else if self.type_of_place(&read)? == DirectType::Scalar(ScalarKind::Int64) {
            if self.followed_dict_key(map).is_none() {
                return Ok(None);
            }
            let slot = self.builder.create_sized_stack_slot(8, 3);
            let out = self.builder.stack_addr(types::I64, slot, 0);
            let lookups = [
                RuntimeFn::MapGetInt64Word,
                RuntimeFn::MapGetStrWord,
                RuntimeFn::MapGetWord,
            ];
            let Some(found) = self.call_entry_lookup(map, key, lookups, &[out])? else {
                return Ok(None);
            };
            let word = self.builder.load(types::I64, MemFlags::new(), out, 0);
            let variable = self.declare_word_var();
            self.builder.def_var(variable, word);
            self.entry_reads.found.insert(read, Found::Word(variable));
            found
        } else {
            return Ok(None);
        };
        let found = self.builder.icmp_imm(IntCC::NotEqual, found, 0);
        Ok(Some(ValueRef {
            values: vec![self.builder.uextend(types::I64, found)],
            ty: DirectType::Scalar(ScalarKind::Bool),
        }))
    }

    /// The `int64` the test before the read of `target` found.
    pub(super) fn found_entry_word(&mut self, target: &str) -> Option<ValueRef> {
        let Some(&Found::Word(variable)) = self.entry_reads.found.get(target) else {
            return None;
        };
        Some(ValueRef {
            values: vec![self.builder.use_var(variable)],
            ty: DirectType::Scalar(ScalarKind::Int64),
        })
    }

    /// The entry the test before the read of `target` found.
    pub(super) fn found_entry_slot(&mut self, target: &str) -> Option<Val> {
        let Some(&Found::Slot(variable)) = self.entry_reads.found.get(target) else {
            return None;
        };
        Some(self.builder.use_var(variable))
    }
}

#[cfg(test)]
#[path = "native_codegen_entry_reads_tests.rs"]
mod tests;
