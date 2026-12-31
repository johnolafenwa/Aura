//! A loop over the parts of a string can pass a part directly to a
//! method that accepts an owned string but only measures it and appends
//! it. The split walk keeps the source text until the call has returned.
//! Ordinary calls, including callers with an actual owner, retain the
//! original method and its ownership convention.
//!
//! A counter update can also consume a key directly. A clone borrows
//! its local, and a chain uses a caller buffer or transfers its box.

use super::*;

/// Each use of the argument reads its length, moves it into a string
/// list, or releases it. In particular no user code can keep its view.
fn appends_argument(function: &MirFunction) -> bool {
    let [param] = function.params.as_slice() else {
        return false;
    };
    if param.passing != MirReceiverKind::Value
        || !is_str(&param.ty)
        || function.receiver != Some(MirReceiverKind::BorrowMut)
        || function.return_type != Type::Unit
        || param.keyword_only
    {
        return false;
    }
    let name = param.name.as_str();
    let names = |p: &str| list_snapshots::root(p) == name;
    let mut append = false;
    let mut mentions = Vec::new();
    for block in &function.blocks {
        if terminator_place_mentions(&block.terminator)
            .into_iter()
            .any(names)
        {
            return false;
        }
        for inst in &block.instructions {
            if matches!(inst,Instruction::Assign {target,..} if names(target)) {
                return false;
            }
            mentions.clear();
            instruction_place_mentions(inst, &mut mentions);
            let count = mentions.iter().filter(|p| names(p)).count();
            if count == 0 || matches!(inst,Instruction::Release {place} if place == name) {
                continue;
            }
            if let Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                op: RuntimeOp::Str(StrOp::ByteLen),
                                receiver: Some(Operand::Place(text)),
                                receiver_place: Some(place),
                                ..
                            },
                        args,
                        ..
                    },
                ..
            } = inst
            {
                if text == name && place == name && args.is_empty() {
                    continue;
                }
            }
            if count == 1 && appended_local(inst) == Some(name) {
                let Instruction::Assign {
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    receiver: Some(Operand::Place(list)),
                                    ..
                                },
                            ..
                        },
                    ..
                } = inst
                else {
                    return false;
                };
                if function.local_types.iter().any(|l| {
                    &l.name == list
                        && matches!(&l.ty,Type::Named(kind,args)
                    if kind=="list" && matches!(args.as_slice(),[ty] if is_str(ty)))
                }) {
                    append = true;
                    continue;
                }
            }
            return false;
        }
    }
    append
}

/// A fresh temporary is consumed by a static method in this block,
/// immediately after the split part's own reference is released.
fn call(triple: &[Instruction]) -> Option<(&str, &str, &str)> {
    let [copy, Instruction::Release { place }, Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        dispatch: Some(MethodDispatch::Static { function }),
                        object: Operand::Place(receiver),
                        receiver_place: Some(base),
                        ..
                    },
                args,
                type_args,
                ..
            },
        ..
    }] = triple
    else {
        return None;
    };
    let [MirArg {
        value: Operand::MovePlace(arg),
        writeback_place: None,
        name: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    let (temp, word) = copied_str(copy)?;
    (type_args.is_empty()
        && temp.starts_with("%t")
        && temp == arg
        && place == word
        && receiver == base
        && !receiver.contains('.')
        && receiver != temp
        && receiver != word)
        .then_some((function, temp, word))
}

/// A direct call that moves a key and writes back its dictionary.
fn counter_call(inst: &Instruction) -> Option<(&str, &str)> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee: CallTarget::Name(name),
                args,
                type_args,
                ..
            },
        ..
    } = inst
    else {
        return None;
    };
    let [MirArg {
        value: Operand::Place(map),
        writeback_place: Some(place),
        name: None,
        ..
    }, MirArg {
        value: Operand::MovePlace(key),
        writeback_place: None,
        name: None,
        ..
    }] = args.as_slice()
    else {
        return None;
    };
    (type_args.is_empty() && place == map && !map.contains(['.', '[']) && key.starts_with("%t"))
        .then_some((name, key))
}

pub(super) fn add_views(module: &MirModule, views: &mut HashMap<String, Vec<ViewParam>>) {
    let mut used = HashSet::new();
    let mut counters = HashSet::new();
    for caller in &module.functions {
        counters.extend(
            caller
                .blocks
                .iter()
                .flat_map(|b| &b.instructions)
                .filter_map(counter_call)
                .map(|(name, _)| name),
        );
        let mut loops = None;
        for (name, _, word) in calls(caller) {
            // Only a caller that walks the split can use this convention.
            let walks = loops.get_or_insert_with(|| split_loops::split_loops(caller));
            if walks.iter().any(|walk| walk.element == word) {
                used.insert(name);
            }
        }
    }
    for f in &module.functions {
        let position = if used.contains(f.name.as_str()) && appends_argument(f) {
            0
        } else if counters.contains(f.name.as_str()) && element_loans::consumes_counter_key(f) {
            1
        } else {
            continue;
        };
        views.insert(
            f.name.clone(),
            vec![ViewParam {
                position,
                pure: true,
                consumed: true,
            }],
        );
    }
}

fn calls(function: &MirFunction) -> impl Iterator<Item = (&str, &str, &str)> {
    function
        .blocks
        .iter()
        .flat_map(|b| b.instructions.windows(3))
        .filter_map(call)
}

impl FunctionCompiler<'_> {
    pub(in super::super) fn plan_consuming_calls(&mut self, function: &MirFunction) {
        let words = self
            .split_part_steps
            .values()
            .filter_map(|step| match step {
                split_parts::Step::LoopFetch { element, .. } => Some(element.as_str()),
                _ => None,
            })
            .collect::<HashSet<_>>();
        if words.is_empty()
            && !self
                .view_twin_refs
                .values()
                .any(|v| matches!(v.params.as_slice(), [p] if p.consumed && p.position == 1))
        {
            return;
        }
        // A temporary must have exactly this definition and one use.
        let mut counts = HashMap::new();
        let mut mentions = Vec::new();
        for block in &function.blocks {
            for inst in &block.instructions {
                instruction_place_mentions(inst, &mut mentions);
                if let Instruction::Assign { target, .. } = inst {
                    mentions.push(target)
                }
            }
            mentions.extend(terminator_place_mentions(&block.terminator));
        }
        for place in mentions {
            *counts.entry(list_snapshots::root(place)).or_insert(0usize) += 1;
        }
        for block in &function.blocks {
            for (i, inst) in block.instructions.iter().enumerate() {
                let Some((callee, key)) = counter_call(inst) else {
                    continue;
                };
                if counts.get(key) != Some(&2)
                    || !self.owns_counted_handle(key)
                    || !self.view_twin_refs.get(callee).is_some_and(|v|
                        matches!(v.params.as_slice(), [param] if param.consumed && param.position == 1))
                {
                    continue;
                }
                let Some(previous) = block.instructions[..i].last() else {
                    continue;
                };
                if let Some((temp, copied)) = copied_str(previous) {
                    // A separate owning local stays live throughout this
                    // call. The helper only has access to the dictionary.
                    if key == temp && self.owns_counted_handle(copied) {
                        self.stored_copies.insert(key.into(), copied.into());
                    }
                } else if matches!(
                    block.instructions[..i].iter().rev().find(|inst| !matches!(inst, Instruction::Release { .. })),
                    Some(Instruction::Assign { target, value: Rvalue::Binary { op: BinaryOp::Add, .. } }) if target == key
                ) {
                    // A chain may release intermediate sums. Its compiler
                    // checks the exact call position before using this plan.
                    self.counter_key_chains
                        .insert(key.into(), (block.label.clone(), i));
                }
            }
        }
        for (callee, temp, word) in calls(function) {
            if words.contains(word)
                && counts.get(temp) == Some(&2)
                && self
                    .view_twin_refs
                    .get(callee)
                    .is_some_and(|v| matches!(v.params.as_slice(), [param] if param.consumed))
            {
                self.stored_copies.insert(temp.into(), word.into());
            }
        }
    }
}
