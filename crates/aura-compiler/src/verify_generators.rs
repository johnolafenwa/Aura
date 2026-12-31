//! `ensures` clauses of generator functions (ADR-0236).
//!
//! A generator's `ensures` clause states a fact about each item it
//! yields, with `result` naming the item. The checker rewrites each
//! `yield` of the body to check the clause first, over the argument
//! values the call passed, so the body proves it as it proves any
//! `ensures` check. A caller
//! that holds the generator a call made, and steps it with `next`, as a
//! `for` loop does, assumes the clause of each `Step.Item` it receives.
//!
//! The executor tracks which local holds which generator: the local a
//! call of the generator function writes, and locals a plain copy or
//! move writes from it. Any other write of the local forgets it, and a
//! merge keeps only what every path agrees on. Inside a loop, a local
//! that the loop only steps with `next` keeps its generator: `next`
//! changes the generator's position, never the call that made it. The
//! loops the checker writes ask `__aura_advance` whether there is an item
//! and then take it with `__aura_take`, which counts as a `next`.

use std::collections::BTreeMap;

use super::exec::{Exec, State, Val};
use crate::ast::{ContractKind, FunctionDecl};
use crate::mir::{CallTarget, Instruction, MethodDispatch, Operand, Rvalue};

/// A generator a call made: the generator function's MIR name, and the
/// value of each parameter at the call.
pub(super) type Made = (String, Vec<(String, Val)>);

/// The host function a generator body calls for each `yield`.
pub(super) const YIELD: &str = "iter::__aura_generator_yield";

/// The generators every state in `states` holds in the same local.
pub(super) fn shared(states: &[State]) -> BTreeMap<String, Made> {
    let Some((first, rest)) = states.split_first() else {
        return BTreeMap::new();
    };
    first
        .generators
        .iter()
        .filter(|(local, made)| {
            rest.iter()
                .all(|state| state.generators.get(*local) == Some(*made))
        })
        .map(|(local, made)| (local.clone(), made.clone()))
        .collect()
}

/// How a call moves a generator on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StepCall {
    /// `next`, whose result is a `Step`.
    Next,
    /// `__aura_advance`, whose result says whether there is an item.
    Advance,
    /// `__aura_take`, whose result is the item.
    Take,
}

/// How `rvalue` steps the generator in `local`, when it does.
fn step_call(rvalue: &Rvalue, local: &str) -> Option<StepCall> {
    let Rvalue::Call {
        callee:
            CallTarget::Member {
                field,
                receiver_place: Some(receiver),
                dispatch: Some(MethodDispatch::Static { function }),
                ..
            },
        ..
    } = rvalue
    else {
        return None;
    };
    if receiver != local {
        return None;
    }
    match field.as_str() {
        "next" if function.contains("for iter.Generator[T].next") => Some(StepCall::Next),
        "__aura_advance" if function.starts_with("iter::Generator.") => Some(StepCall::Advance),
        "__aura_take" if function.starts_with("iter::Generator.") => Some(StepCall::Take),
        _ => None,
    }
}

/// Whether `rvalue` steps the generator in `local`.
fn steps(rvalue: &Rvalue, local: &str) -> bool {
    step_call(rvalue, local).is_some()
}

/// Whether every write of `local` in `blocks` steps it with `next`.
pub(super) fn only_stepped<'b>(
    mut blocks: impl Iterator<Item = &'b crate::mir::BasicBlock>,
    local: &str,
) -> bool {
    blocks.all(|block| {
        block.instructions.iter().all(|instruction| {
            let mut writes = std::collections::BTreeSet::new();
            super::exec::collect_instruction_writes(
                instruction,
                &BTreeMap::new(),
                true,
                &mut writes,
            );
            !writes.contains(local)
                || matches!(instruction, Instruction::Assign { value, .. } if steps(value, local))
        })
    })
}

impl<'a> Exec<'a> {
    /// The generator function MIR function `name` names, when it states
    /// an `ensures` clause.
    fn contracted_generator(&self, name: &str) -> Option<&'a FunctionDecl> {
        let decl = self.cx.decl(name)?;
        let (module, short) = match name.rfind("::") {
            Some(at) => (&name[..at + 2], &name[at + 2..]),
            None => ("", name),
        };
        let body = format!("{module}{}{short}", crate::diag::GENERATOR_BODY_PREFIX);
        self.cx.generator_of_body(&body)?;
        decl.contracts
            .iter()
            .any(|clause| clause.kind == ContractKind::Ensures)
            .then_some(decl)
    }

    /// The generator `rvalue` makes, read before the call runs: a call of
    /// a generator function that states an `ensures` clause.
    pub(super) fn generator_made(&mut self, state: &mut State, rvalue: &Rvalue) -> Option<Made> {
        let Rvalue::Call {
            callee: CallTarget::Name(name),
            args,
            ..
        } = rvalue
        else {
            return None;
        };
        self.contracted_generator(name)?;
        let function = self.cx.function(name)?;
        if args.len() != function.params.len() || args.iter().any(|arg| arg.name.is_some()) {
            return None;
        }
        let mut values = Vec::new();
        let mut probe = state.clone();
        for (param, arg) in function.params.iter().zip(args) {
            let hint = super::exec::IntTy::of(&param.ty);
            let value = self.operand(&mut probe, &arg.value, hint);
            values.push((param.name.clone(), value));
        }
        Some((name.clone(), values))
    }

    /// Forgets the generator of each local `instruction` writes, other than
    /// by stepping it with `next`.
    pub(super) fn forget_generators(&self, state: &mut State, instruction: &Instruction) {
        if state.generators.is_empty() {
            return;
        }
        let mut writes = std::collections::BTreeSet::new();
        super::exec::collect_instruction_writes(instruction, &BTreeMap::new(), true, &mut writes);
        for root in writes {
            let stepped =
                matches!(instruction, Instruction::Assign { value, .. } if steps(value, &root));
            if !stepped {
                state.generators.remove(&root);
            }
        }
    }

    /// Records the generator `target` holds after `rvalue`, and assumes
    /// the generator's `ensures` of an item a step returned in `value`.
    pub(super) fn note_generator(
        &mut self,
        state: &mut State,
        target: &str,
        rvalue: &Rvalue,
        made: Option<Made>,
        value: &Val,
    ) {
        if target.contains('.') {
            return;
        }
        if let Some(made) = made {
            state.generators.insert(target.to_string(), made);
            return;
        }
        match rvalue {
            Rvalue::Use(Operand::Place(source) | Operand::MovePlace(source)) => {
                if let Some(made) = state.generators.get(source).cloned() {
                    state.generators.insert(target.to_string(), made);
                }
            }
            Rvalue::Call {
                callee:
                    CallTarget::Member {
                        receiver_place: Some(receiver),
                        ..
                    },
                ..
            } => {
                let call = step_call(rvalue, receiver);
                if let (Some(call), Some(made)) = (call, state.generators.get(receiver).cloned()) {
                    self.assume_item(state, &made, call, value);
                }
            }
            _ => {}
        }
    }

    /// Assumes the `ensures` of the generator `made` of the item `step`
    /// holds: the item itself, or a `Step.Item` around it.
    fn assume_item(&mut self, state: &State, made: &Made, call: StepCall, step: &Val) {
        let (item, received) = match (call, step) {
            (StepCall::Advance, _) => return,
            (StepCall::Take, item) => (item, None),
            (StepCall::Next, Val::Enum(name, tag, payloads)) => {
                let Some(index) = self.cx.variant_index(name, "Item") else {
                    return;
                };
                let Some(item) = payloads.get(index).and_then(|items| items.first()) else {
                    return;
                };
                (item, Some(format!("(= {tag} {index})")))
            }
            (StepCall::Next, _) => return,
        };
        let Some(decl) = self.contracted_generator(&made.0) else {
            return;
        };
        let mut env: BTreeMap<String, Val> = made.1.iter().cloned().collect();
        env.insert("result".to_string(), item.clone());
        let module = self.decl_module_name(decl);
        let Some(holds) = self.clause_terms(&decl.contracts, ContractKind::Ensures, &env, &module)
        else {
            return;
        };
        let fact = match received {
            Some(received) => format!("(=> {received} {holds})"),
            None => holds,
        };
        self.assume(&state.pc.clone(), fact);
    }

    fn decl_module_name(&self, decl: &FunctionDecl) -> String {
        self.cx
            .decl_module(decl)
            .map(str::to_string)
            .unwrap_or_else(|| self.spec_module.clone())
    }
}
