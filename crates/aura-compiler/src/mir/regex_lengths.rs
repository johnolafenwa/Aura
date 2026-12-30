//! When only lengths escape a Regex.split, store Unicode scalar counts.
//! Run after method and proof resolution, before inserting ownership. The
//! original list length, element loans and index checks stay in place.
use super::*;
use crate::runtime_ops::{ListOp, StrOp};

const SPLIT: &str = "regex::Regex.split";
const LENGTHS: &str = "regex::__aura_split_lengths";

pub(super) fn specialize(module: &mut MirModule) {
    if SOURCE_LOCATIONS.with(|enabled| enabled.get())
        || !module
            .functions
            .iter()
            .any(|f| f.name == SPLIT && f.module_name == "regex" && f.source_path.is_none())
        || !module.functions.iter().any(|f| {
            f.name == LENGTHS && f.source_path.as_deref() == Some("<std>/contracts/regex.au")
        })
    {
        return;
    }
    for function in module
        .functions
        .iter_mut()
        .chain(module.top_level.iter_mut())
    {
        for block in 0..function.blocks.len() {
            for pos in 0..function.blocks[block].instructions.len().saturating_sub(1) {
                if let Some(plan) = plan(function, block, pos) {
                    apply(function, block, pos, plan);
                }
            }
        }
    }
}

struct Plan {
    pattern: String,
    temporary: String,
    list: String,
    loans: BTreeSet<String>,
    reads: Vec<(usize, String)>,
}

fn plan(f: &MirFunction, block: usize, pos: usize) -> Option<Plan> {
    let body = &f.blocks[block].instructions;
    let Instruction::Assign {
        target: temporary,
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
    } = &body[pos]
    else {
        return None;
    };
    if method != SPLIT || !temporary.starts_with("%t") || args.len() != 1 {
        return None;
    }
    let Instruction::Assign {
        target: list,
        value: Rvalue::Use(Operand::MovePlace(from)),
    } = &body[pos + 1]
    else {
        return None;
    };
    if from != temporary || list.contains(['.', '[']) || f.params.iter().any(|p| p.name == *list) {
        return None;
    }

    // Collect the loans first, so reuse of a name elsewhere in the
    // function (even before this split) rules out changing its type.
    let mut loans = BTreeSet::new();
    for instruction in &body[pos + 2..] {
        if let Instruction::BeginElementLoan {
            source,
            loan,
            projection,
            mutable,
            ..
        } = instruction
        {
            if source == list && (*mutable || !projection.is_empty() || !loans.insert(loan.clone()))
            {
                return None;
            }
        }
    }
    if loans.is_empty() || f.params.iter().any(|p| loans.contains(&p.name)) {
        return None;
    }
    let refers = |place: &str| {
        let root = place.split(['.', '[']).next().unwrap_or(place);
        root == list || root == temporary || loans.contains(root)
    };
    let mut reads = Vec::new();
    let mut mentions = Vec::new();
    for (id, b) in f.blocks.iter().enumerate() {
        if terminator_place_mentions(&b.terminator)
            .into_iter()
            .any(refers)
        {
            return None;
        }
        for (i, inst) in b.instructions.iter().enumerate() {
            if id == block && (i == pos || i == pos + 1) {
                continue;
            }
            mentions.clear();
            instruction_place_mentions(inst, &mut mentions);
            match inst {
                Instruction::Assign { target, .. } => mentions.push(target),
                Instruction::BeginLoan { loan, .. }
                | Instruction::BeginElementLoan { loan, .. }
                | Instruction::BeginReturnedLoan { loan, .. }
                | Instruction::Reborrow { loan, .. }
                | Instruction::ReborrowElement { loan, .. } => mentions.push(loan),
                _ => (),
            }
            if !mentions.iter().any(|place| refers(place)) {
                continue;
            }
            if id != block || i < pos + 2 {
                return None;
            }
            match inst {
                Instruction::BeginElementLoan {
                    source, selector, ..
                } if source == list
                    && !matches!(selector, Operand::Place(p) | Operand::MovePlace(p) if refers(p)) =>
                {
                    ()
                }
                Instruction::EndLoan { loan } if loans.contains(loan) => (),
                Instruction::IndexInRange { list: base, index }
                    if base == list && !refers(index) =>
                {
                    ()
                }
                Instruction::Assign {
                    target,
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    op,
                                    receiver: Some(Operand::Place(value)),
                                    receiver_place: Some(place),
                                },
                            args,
                            ..
                        },
                } if args.is_empty() && !refers(target) && value == place => match op {
                    RuntimeOp::List(ListOp::Len) if value == list => (),
                    RuntimeOp::Str(StrOp::Len) if loans.contains(value) => {
                        reads.push((i, value.clone()))
                    }
                    _ => return None,
                },
                _ => return None,
            }
        }
    }
    if reads.is_empty() {
        return None;
    }
    Some(Plan {
        pattern: pattern.clone(),
        temporary: temporary.clone(),
        list: list.clone(),
        loans,
        reads,
    })
}

fn apply(function: &mut MirFunction, block: usize, pos: usize, plan: Plan) {
    let int = Type::named("int64");
    for local in &mut function.local_types {
        if local.name == plan.temporary || local.name == plan.list {
            local.ty = Type::Named("list".to_string(), vec![int.clone()]);
        } else if plan.loans.contains(&local.name) {
            local.ty = int.clone();
        }
    }
    let body = &mut function.blocks[block].instructions;
    let Instruction::Assign {
        value: Rvalue::Call { callee, args, .. },
        ..
    } = &mut body[pos]
    else {
        unreachable!()
    };
    *callee = CallTarget::Name(LENGTHS.to_string());
    args.insert(
        0,
        MirArg {
            name: None,
            value: Operand::Place(format!("{}.number", plan.pattern)),
            writeback_place: None,
        },
    );
    for (i, loan) in plan.reads {
        let Instruction::Assign { target, .. } = &mut body[i] else {
            unreachable!()
        };
        body[i] = Instruction::ReadLoan {
            target: std::mem::take(target),
            loan,
        };
    }
}
