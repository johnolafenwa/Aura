//! A private copy of a record list, sorted by a key and then only
//! walked, can keep the original storage. The sort returns positions
//! instead. Each loop fetch goes through that order. This avoids copying
//! every string field and moving the records to their sorted positions.

use super::*;
use crate::mir::terminator_place_mentions;
use list_snapshots::root;
use private_lists::list_call;
use split_parts::named_places;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Empty,
    Copied,
    Sorted,
}

/// All paths must agree whether an order is live. Only the key loop
/// may borrow from the copy before the sort, and it must end the loan
/// in the same block. No alias of the list may escape either phase.
fn only_walked(f: &MirFunction, name: &str) -> bool {
    let blocks = f
        .blocks
        .iter()
        .map(|b| (b.label.as_str(), b))
        .collect::<HashMap<_, _>>();
    let mut pending = vec![(f.entry.as_str(), State::Empty)];
    let mut seen = HashMap::new();
    let mut walked = false;
    let mut released = false;
    let mut sorted = false;
    while let Some((label, mut state)) = pending.pop() {
        if let Some(old) = seen.insert(label, state) {
            if old != state {
                return false;
            }
            continue;
        }
        let Some(block) = blocks.get(label) else {
            return false;
        };
        let mut held = None;
        for (i, inst) in block.instructions.iter().enumerate() {
            if matches!(inst, Instruction::EndLoan {loan} if held == Some(loan)) {
                held = None;
            }
            if !named_places(inst).into_iter().any(|p| root(p) == name) {
                continue;
            }
            match inst {
                Instruction::Assign {
                    target,
                    value: Rvalue::Use(Operand::MovePlace(temp)),
                } if target == name && state == State::Empty && temp.starts_with("%t") => {
                    let previous = block.instructions[..i].iter().rev().find(|inst| {
                        !matches!(
                            inst,
                            Instruction::SourceLocation { .. } | Instruction::SourceName { .. }
                        )
                    });
                    if !matches!(previous, Some(Instruction::Assign {
                        target, value: Rvalue::Call { callee: CallTarget::Runtime {
                            op: RuntimeOp::Value(ValueOp::Copy), ..
                        }, .. }
                    }) if target == temp)
                    {
                        return false;
                    }
                    state = State::Copied;
                }
                Instruction::BeginElementLoan {
                    loan,
                    source,
                    mutable: false,
                    ..
                } if state == State::Copied && source == name && held.is_none() => {
                    held = Some(loan);
                }
                Instruction::IndexInRange { list, .. }
                    if list == name && state == State::Sorted => {}
                Instruction::Release { place } if place == name && state == State::Sorted => {
                    state = State::Empty;
                    released = true;
                }
                _ => {
                    let Some((_, op, list, args)) = list_call(inst) else {
                        return false;
                    };
                    if list != name
                        || args.iter().any(|a| {
                            matches!(
                                &a.value,
                                Operand::Place(p) | Operand::MovePlace(p) if root(p) == name
                            )
                        })
                    {
                        return false;
                    }
                    match op {
                        ListOp::Len if state != State::Empty => {}
                        ListOp::SortByKeys
                            if state == State::Copied && held.is_none() && !sorted =>
                        {
                            state = State::Sorted;
                            sorted = true;
                        }
                        ListOp::IndexUnchecked if state == State::Sorted => walked = true,
                        _ => return false,
                    }
                }
            }
        }
        if held.is_some()
            || terminator_place_mentions(&block.terminator)
                .into_iter()
                .any(|p| root(p) == name)
            || matches!(block.terminator, Terminator::Return(_)) && state != State::Empty
        {
            return false;
        }
        pending.extend(
            direct_terminator_successors(&block.terminator)
                .into_iter()
                .map(|next| (next, state)),
        );
    }
    walked && released
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_sorted_walks(&mut self, f: &MirFunction) {
        for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
            let Some((_, ListOp::SortByKeys, name, _)) = list_call(inst) else {
                continue;
            };
            if !self.owns_counted_handle(name) || f.params.iter().any(|p| p.name == name) {
                continue;
            }
            let Ok(DirectType::Opaque(Type::Named(list, elements))) = self.local_type(name) else {
                continue;
            };
            let [Type::Named(record, params)] = elements.as_slice() else {
                continue;
            };
            let Some(class) = self.classes.get(record) else {
                continue;
            };
            let plain = class.fields.iter().all(|field| {
                matches!(
                    &field.ty,
                    Type::Named(n, args)
                        if args.is_empty() && (n == "str" || ScalarKind::of_name(n).is_some())
                )
            });
            if list != "list"
                || !params.is_empty()
                || !class.type_params.is_empty()
                || !plain
                || !only_walked(f, name)
            {
                continue;
            }
            let var = self.declare_word_var();
            self.sorted_walks.insert(name.to_string(), var);
        }
    }
}
