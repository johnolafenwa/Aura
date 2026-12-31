//! Carry the results of a private split_once as two owned string handles.
//! A missing separator gives two nulls. Every successful split has two
//! boxes, including when one or both halves have no bytes.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

pub(super) type Pair = [Var; 2];

fn split(value: &Rvalue) -> Option<(&Operand, &str)> {
    let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op: RuntimeOp::Str(StrOp::SplitOnce),
                receiver: Some(receiver),
                ..
            },
        args,
        ..
    } = value
    else {
        return None;
    };
    let [MirArg {
        value: Operand::String(separator),
        writeback_place: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    if separator.is_empty() || !matches!(receiver, Operand::Place(_) | Operand::String(_)) {
        return None;
    }
    Some((receiver, separator))
}

/// Follow only moves and the projection of the tuple member. No other
/// definition or observation of any of these locals can use the two-word
/// representation. The extracted strings have the ordinary string ABI.
fn private_chain<'a>(function: &'a MirFunction, first: &'a Instruction) -> Option<Vec<&'a str>> {
    use super::list_snapshots::root;
    let mut work = vec![first];
    let mut names = Vec::new();
    let mut parts = false;
    let mut mentions = Vec::new();
    while let Some(def) = work.pop() {
        let (name, _) = range_loops::assigned(def)?;
        if root(name) != name
            || function.params.iter().any(|p| p.name == name)
            || names.contains(&name)
        {
            return None;
        }
        names.push(name);
        for block in &function.blocks {
            if terminator_place_mentions(&block.terminator)
                .iter()
                .any(|p| root(p) == name)
            {
                return None;
            }
            for inst in &block.instructions {
                if std::ptr::eq(def, inst)
                    || matches!(inst, Instruction::Release {place} if place == name)
                {
                    continue;
                }
                if matches!(inst, Instruction::Assign {target,..} if root(target) == name) {
                    return None;
                }
                mentions.clear();
                instruction_place_mentions(inst, &mut mentions);
                if !mentions.iter().any(|p| root(p) == name) {
                    continue;
                }
                let (target, value) = range_loops::assigned(inst)?;
                if root(target) != target {
                    return None;
                }
                match value {
                    Rvalue::Use(Operand::MovePlace(p)) if p == name => work.push(inst),
                    Rvalue::UnionTakePayload {
                        place,
                        member_type: Type::Tuple(_),
                        ..
                    } if place == name => work.push(inst),
                    Rvalue::UnionTagTest {
                        place,
                        union_type: Type::Union(union),
                        member_index,
                    } if place == name && *member_index < union.members.len() => {}
                    Rvalue::TupleTakeElement {
                        place,
                        index: 0 | 1,
                        ..
                    } if place == name => parts = true,
                    _ => return None,
                }
            }
        }
    }
    parts.then_some(names)
}

/// The private split passes its receiver to the runtime as bytes.
pub(super) fn reads_words(function: &MirFunction, inst: &Instruction) -> bool {
    range_loops::assigned(inst).is_some_and(|(_, value)| split(value).is_some())
        && private_chain(function, inst).is_some()
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_split_pairs(&mut self, function: &MirFunction) {
        for inst in function.blocks.iter().flat_map(|b| &b.instructions) {
            let Some((_, value)) = range_loops::assigned(inst) else {
                continue;
            };
            if split(value).is_none() {
                continue;
            }
            let Some(names) = private_chain(function, inst) else {
                continue;
            };
            for name in names {
                let slots = [self.declare_word_var(), self.declare_word_var()];
                self.split_pairs.insert(name.to_owned(), slots);
            }
        }
    }

    fn take_split_word(&mut self, slot: Var) -> Val {
        let word = self.builder.use_var(slot);
        let zero = self.builder.iconst(types::I64, 0);
        self.builder.def_var(slot, zero);
        word
    }

    fn split_words(&mut self, receiver: &Operand, separator: &str) -> Result<[Val; 2], String> {
        let mut release = None;
        let (ptr, len) = if let Operand::String(text) = receiver {
            self.string_constant(text.as_bytes())?
        } else if let Some(words) = self.load_place_words(receiver)? {
            release = words.released;
            (words.ptr, words.len)
        } else {
            let value = self
                .load_operand_as_opaque_direct(receiver, &DirectType::Opaque(Type::named("str")))?;
            self.str_box_words(value.values[0])
        };
        let (sep, size) = self.string_constant(separator.as_bytes())?;
        let slot = self.builder.create_sized_stack_slot(8, 3);
        let address = self.builder.stack_addr(types::I64, slot, 0);
        let call = self.builder.call(
            self.runtime[RuntimeFn::SplitPair],
            &[ptr, len, sep, size, address],
        );
        let right = self
            .builder
            .load(types::I64, MemFlags::trusted(), address, 0);
        if let Some(owner) = release {
            self.release_view_arguments(vec![owner]);
        }
        Ok([call.results[0], right])
    }

    pub(super) fn compile_split_pair(&mut self, inst: &Instruction) -> Result<bool, String> {
        if let Instruction::Release { place } = inst {
            if let Some(&pair) = self.split_pairs.get(place) {
                for slot in pair {
                    let word = self.take_split_word(slot);
                    self.release_opaque_handle(word);
                }
                return Ok(true);
            }
        }
        let Some((target, value)) = range_loops::assigned(inst) else {
            return Ok(false);
        };
        if let Some(&slots) = self.split_pairs.get(target) {
            let words = if let Some((receiver, separator)) = split(value) {
                self.split_words(receiver, separator)?
            } else {
                let (Rvalue::Use(Operand::MovePlace(source))
                | Rvalue::UnionTakePayload { place: source, .. }) = value
                else {
                    return Err("unexpected definition of a private split pair".into());
                };
                let pair = self.split_pairs[source];
                pair.map(|var| self.take_split_word(var))
            };
            for (slot, word) in slots.into_iter().zip(words) {
                self.builder.def_var(slot, word);
            }
            return Ok(true);
        }
        let result = match value {
            Rvalue::UnionTagTest {
                place,
                union_type: Type::Union(union),
                member_index,
            } if self.split_pairs.contains_key(place) => {
                let first = self.builder.use_var(self.split_pairs[place][0]);
                let cc = if union.members[*member_index] == Type::Unit {
                    IntCC::Equal
                } else {
                    IntCC::NotEqual
                };
                let matched = self.builder.icmp_imm(cc, first, 0);
                ValueRef {
                    values: vec![self.builder.uextend(types::I64, matched)],
                    ty: DirectType::Scalar(ScalarKind::Bool),
                }
            }
            Rvalue::TupleTakeElement { place, index, .. }
                if self.split_pairs.contains_key(place) =>
            {
                let word = self.take_split_word(self.split_pairs[place][*index]);
                self.owned_opaque_result(vec![word], Type::named("str"))
            }
            _ => return Ok(false),
        };
        self.store_root(target, result)?;
        Ok(true)
    }
}
