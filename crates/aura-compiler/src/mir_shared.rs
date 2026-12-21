//! Each publication checks the value before it moves. Runtime operations
//! have their arguments bound here, so named arguments, queue timeouts,
//! and the different ways of leaving a lock all share this rule.

use super::{
    CallTarget, Instruction, MirLoanValidationContext, MirLocalType, MirModule, Operand, Rvalue,
};
use crate::ast::CLASS_INVARIANT_METHOD;
use crate::runtime_ops::{QueueOp, RuntimeOp};
use crate::sema::Type;

fn published(instruction: &Instruction) -> Option<&str> {
    let (Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. }) = instruction
    else {
        return None;
    };
    let Rvalue::Call {
        callee: CallTarget::Runtime { op, .. },
        args,
        ..
    } = value
    else {
        return None;
    };
    let index = match op {
        RuntimeOp::Queue(
            QueueOp::Put
            | QueueOp::PutTimeout
            | QueueOp::TryPut
            | QueueOp::GetOr
            | QueueOp::GetOrTimeout,
        ) => 0,
        RuntimeOp::Host(host) => match host.name() {
            "sync::__aura_cell_new" => 0,
            "sync::__aura_cell_put" => 1,
            _ => return None,
        },
        _ => return None,
    };
    match &args.get(index)?.value {
        Operand::Place(place) | Operand::MovePlace(place) => Some(place),
        _ => None,
    }
}

pub(super) fn guard_publications(module: &mut MirModule) {
    let guarded = module
        .classes
        .iter()
        .filter(|class| {
            class
                .methods
                .iter()
                .any(|method| method.name == CLASS_INVARIANT_METHOD)
        })
        .map(|class| class.name.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    if guarded.is_empty() {
        return;
    }
    // If MIR validation cannot identify the place, leave the guard
    // in the module. A failed lookup must never authorize a publication.
    let context = MirLoanValidationContext::new(module).ok();
    let mut guards = Vec::new();
    for (f, function) in module
        .functions
        .iter()
        .chain(module.top_level.iter())
        .enumerate()
    {
        for (b, block) in function.blocks.iter().enumerate() {
            for (i, instruction) in block.instructions.iter().enumerate() {
                let Some(place) = published(instruction) else {
                    continue;
                };
                match context
                    .as_ref()
                    .and_then(|cx| cx.place_type(function, place).ok().flatten())
                {
                    Some(Type::Named(name, _))
                        if guarded.contains(name.as_str()) || name == "Unknown" => {}
                    // The interpreter runs unspecialized methods. Native
                    // code also keeps a generic fallback. Both dispatch
                    // this check only for classes with an invariant.
                    Some(Type::TypeParam(_)) | None => {}
                    _ => continue,
                }
                guards.push((f, b, i, place.to_string()));
            }
        }
    }
    for (f, b, i, place) in guards.into_iter().rev() {
        let function = module
            .functions
            .get_mut(f)
            .or(module.top_level.as_mut())
            .expect("a guarded function");
        let next = function
            .local_types
            .iter()
            .filter_map(|local| local.name.strip_prefix("%t")?.parse::<usize>().ok())
            .filter(|index| *index < super::GHOST_NUMBERING)
            .max()
            .map_or(0, |last| last + 1);
        let target = format!("%t{next}");
        function.local_types.push(MirLocalType {
            name: target.clone(),
            ty: Type::Unit,
        });
        function.blocks[b].instructions.insert(
            i,
            Instruction::Assign {
                target,
                value: Rvalue::Call {
                    callee: CallTarget::Member {
                        object: Operand::Place(place),
                        field: CLASS_INVARIANT_METHOD.to_string(),
                        receiver_place: None,
                        dispatch: None,
                    },
                    args: Vec::new(),
                    type_args: Default::default(),
                },
            },
        );
    }
}

pub(super) fn erased_guard(receiver: &Type, field: &str) -> bool {
    field == CLASS_INVARIANT_METHOD
        && (matches!(receiver, Type::TypeParam(_))
            || matches!(receiver, Type::Named(name, _) if name == "Unknown"))
}

/// The compiler's reserved class check is not a trait call. An erased
/// receiver admits just the class checks, each reading its receiver and
/// returning no value. Validate the complete candidate set before use.
pub(super) fn guard_candidates<'a>(
    context: &MirLoanValidationContext<'a>,
) -> Result<Vec<&'a super::MirFunction>, String> {
    context
        .classes
        .values()
        .flat_map(|class| &class.methods)
        .filter(|method| method.name == CLASS_INVARIANT_METHOD)
        .map(|method| {
            context
                .functions
                .get(method.function_name.as_str())
                .copied()
                .filter(|function| {
                    method.receiver == Some(super::MirReceiverKind::Borrow)
                        && function.receiver == method.receiver
                        && function.params.is_empty()
                        && function.return_type == Type::Unit
                })
                .ok_or_else(|| {
                    format!(
                        "invalid MIR class invariant method `{}`",
                        method.function_name
                    )
                })
        })
        .collect()
}
