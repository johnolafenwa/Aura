//! Project a loop over `Regex.matches` onto the offsets already computed
//! by the host. The host checks each pair against the text length and
//! the wrapper checks parity before the body runs. A loop that needs the text or
//! the match itself keeps the public method and all its allocations.
//!
//! Run only on compiler-produced MIR after method resolution and proved
//! check removal, before recording the ownership of the new scalar reads.

use super::*;
use crate::runtime_ops::{ListOp, ScalarElement};

const MATCHES: &str = "regex::Regex.matches";
const OFFSETS: &str = "regex::__aura_matches";

pub(super) fn specialize(module: &mut MirModule) {
    if SOURCE_LOCATIONS.with(|enabled| enabled.get())
        || !module
            .functions
            .iter()
            .any(|f| f.name == MATCHES && f.module_name == "regex" && f.source_path.is_none())
        || !module.functions.iter().any(|f| {
            f.name == OFFSETS && f.source_path.as_deref() == Some("<std>/contracts/regex.au")
        })
    {
        return;
    }
    for function in module
        .functions
        .iter_mut()
        .chain(module.top_level.iter_mut())
    {
        for entry in 0..function.blocks.len() {
            if let Some(plan) = plan(function, entry) {
                apply(function, plan);
            }
        }
    }
}

struct Plan {
    entry: usize,
    fetch: usize,
    list: String,
    binding: String,
    pattern: String,
}

fn plan(function: &MirFunction, entry: usize) -> Option<Plan> {
    let before = &function.blocks[entry];
    let [.., producer, length, zero] = &before.instructions[..] else {
        return None;
    };
    let Instruction::Assign {
        target: list,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        object: Operand::Place(pattern),
                        dispatch: Some(MethodDispatch::Static { function: method }),
                        ..
                    },
                args,
                ..
            },
    } = producer
    else {
        return None;
    };
    if method != MATCHES || !list.starts_with("%t") || args.len() != 1 {
        return None;
    }
    let Instruction::Assign {
        target: stop,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::Len),
                        receiver: Some(Operand::Place(len_list)),
                        ..
                    },
                ..
            },
    } = length
    else {
        return None;
    };
    let Instruction::Assign {
        target: cursor,
        value: Rvalue::Use(Operand::Int(0)),
    } = zero
    else {
        return None;
    };
    let Terminator::Goto(header) = &before.terminator else {
        return None;
    };
    let header = function.blocks.iter().find(|b| b.label == *header)?;
    let [Instruction::Assign {
        target: flag,
        value:
            Rvalue::Binary {
                op: BinaryOp::Less,
                left: Operand::Place(left),
                right: Operand::Place(right),
                ..
            },
    }] = &header.instructions[..]
    else {
        return None;
    };
    let Terminator::Branch {
        condition: Operand::Place(test),
        then_label,
        ..
    } = &header.terminator
    else {
        return None;
    };
    if len_list != list || left != cursor || right != stop || test != flag {
        return None;
    }
    let fetch = function
        .blocks
        .iter()
        .position(|b| b.label == *then_label)?;
    let [Instruction::IndexInRange { list: base, index }, read, advance] =
        &function.blocks[fetch].instructions[..]
    else {
        return None;
    };
    let Instruction::Assign {
        target: binding,
        value:
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::IndexUnchecked),
                        receiver: Some(Operand::Place(source)),
                        ..
                    },
                args,
                ..
            },
    } = read
    else {
        return None;
    };
    if base != list
        || source != list
        || index != cursor
        || !binding.starts_with("%t")
        || !matches!(&args.first()?.value, Operand::Place(i) if i == cursor)
        || !matches!(advance, Instruction::Assign { target, value: Rvalue::Binary {
            op: BinaryOp::Add, left: Operand::Place(old), right: Operand::Int(1), ..}
        } if target == cursor && old == cursor)
    {
        return None;
    }

    // Every use has to be a read of one of the two scalar fields. Count
    // operand occurrences too so a receiver, capture origin, loan or
    // writeback that also mentions the binding cannot get left behind.
    let start = format!("{binding}.start");
    let end = format!("{binding}.end");
    let refers = |name: &str| {
        name == binding
            || name
                .strip_prefix(binding)
                .is_some_and(|suffix| suffix.starts_with('.'))
    };
    let mut mentions = Vec::new();
    for block in &function.blocks {
        if terminator_place_mentions(&block.terminator)
            .iter()
            .any(|name| refers(name) || *name == list)
        {
            return None;
        }
        for instruction in &block.instructions {
            if let Instruction::Assign { target, .. } = instruction {
                if (refers(target) && !std::ptr::eq(instruction, read))
                    || (target == list && !std::ptr::eq(instruction, producer))
                {
                    return None;
                }
            }
            mentions.clear();
            instruction_place_mentions(instruction, &mut mentions);
            if mentions.contains(&list.as_str())
                && !std::ptr::eq(instruction, length)
                && !std::ptr::eq(instruction, read)
                && !matches!(instruction, Instruction::IndexInRange { .. })
            {
                return None;
            }
            let uses = mentions.iter().filter(|name| refers(name)).count();
            if uses == 0 {
                continue;
            }
            let Instruction::Assign { value, .. } = instruction else {
                return None;
            };
            let mut copy = value.clone();
            let mut operands = Vec::new();
            ownership::rvalue_operands_mut(&mut copy, &mut operands);
            let reads = operands
                .into_iter()
                .filter(|op| matches!(op, Operand::Place(name) if name == &start || name == &end))
                .count();
            if reads != uses {
                return None;
            }
        }
    }
    Some(Plan {
        entry,
        fetch,
        list: list.clone(),
        binding: binding.clone(),
        pattern: pattern.clone(),
    })
}

fn apply(function: &mut MirFunction, plan: Plan) {
    let Plan {
        entry,
        fetch,
        list,
        binding,
        pattern,
    } = plan;
    let int = Type::named("int64");
    let next = function
        .local_types
        .iter()
        .filter_map(|local| local.name.strip_prefix("%t")?.parse::<usize>().ok())
        .max()
        .map_or(0, |last| last + 1);
    let end = format!("%t{next}");
    for local in &mut function.local_types {
        if local.name == list {
            local.ty = Type::Named("list".to_string(), vec![int.clone()]);
        } else if local.name == binding {
            local.ty = int.clone();
        }
    }
    function.local_types.push(MirLocalType {
        name: end.clone(),
        ty: int,
    });
    let start_field = format!("{binding}.start");
    let end_field = format!("{binding}.end");
    for block in &mut function.blocks {
        for instruction in &mut block.instructions {
            if let Instruction::Assign { value, .. } = instruction {
                let mut operands = Vec::new();
                ownership::rvalue_operands_mut(value, &mut operands);
                for op in operands {
                    if let Operand::Place(name) = op {
                        if *name == start_field {
                            name.clone_from(&binding);
                        } else if *name == end_field {
                            name.clone_from(&end);
                        }
                    }
                }
            }
        }
    }
    let [.., Instruction::Assign {
        value: Rvalue::Call { callee, args, .. },
        ..
    }, _, _] = &mut function.blocks[entry].instructions[..]
    else {
        unreachable!()
    };
    *callee = CallTarget::Name(OFFSETS.to_string());
    args.insert(
        0,
        MirArg {
            name: None,
            value: Operand::Place(format!("{pattern}.number")),
            writeback_place: None,
        },
    );

    // The original guard and IndexInRange cover the first read and
    // advance. The second read and advance each carry their own check.
    let instructions = &mut function.blocks[fetch].instructions;
    let [_, Instruction::Assign {
        value:
            Rvalue::Call {
                callee: CallTarget::Runtime { op, .. },
                ..
            },
        ..
    }, _] = &mut instructions[..]
    else {
        unreachable!()
    };
    *op = RuntimeOp::List(ListOp::IndexScalarUnchecked(ScalarElement::Int64));
    let mut second = instructions[1].clone();
    let Instruction::Assign {
        target,
        value:
            Rvalue::Call {
                callee: CallTarget::Runtime { op, .. },
                ..
            },
    } = &mut second
    else {
        unreachable!()
    };
    *op = RuntimeOp::List(ListOp::IndexScalar(ScalarElement::Int64));
    *target = end;
    let mut finish = instructions[2].clone();
    let Instruction::Assign {
        value: Rvalue::Binary { trap, .. },
        ..
    } = &mut finish
    else {
        unreachable!()
    };
    *trap = ArithmeticTrap::Overflow;
    instructions.extend([second, finish]);
}
