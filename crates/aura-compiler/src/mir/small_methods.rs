//! Calls of one-line methods, run where they are called.
//!
//! `self.recent.len()` calls a method that reads two list lengths, and
//! `self.recent.push_back(value)` one that appends to a list. The call itself
//! costs more than the work: an object held in a field is lent to it in a box
//! (see `native_codegen_inline_lends.rs`), and the box hides from the code
//! around the call that the list is the one it used a line before.
//!
//! [`expand`] puts the instructions of such a method in place of its call,
//! with the receiver's place for `self`. The method must be one block of a few
//! instructions that cannot fail and call no function, so nobody can see that
//! its frame is missing: no error names it and no hook runs in it. A debug
//! build keeps every call, so a debugger can stop in the method.
//!
//! This runs on MIR the compiler made, after method resolution and before the
//! ownership pass.

use super::*;
use crate::runtime_ops::{ListOp, ScalarOp};

/// The most instructions a method put in place of its call may hold.
const MAX_INSTRUCTIONS: usize = 8;

/// A method simple enough to run in its caller.
struct Small {
    params: Vec<MirParam>,
    locals: BTreeMap<String, Type>,
    instructions: Vec<Instruction>,
    result: Operand,
    returns: Type,
}

pub(super) fn expand(module: &mut MirModule) {
    let methods = module
        .functions
        .iter()
        .filter_map(|function| Some((function.name.clone(), small(function)?)))
        .collect::<BTreeMap<_, _>>();
    if methods.is_empty() {
        return;
    }
    for function in module
        .functions
        .iter_mut()
        .chain(module.top_level.iter_mut())
    {
        expand_in(function, &methods);
    }
}

/// Whether a value of the type is a number or a truth value, which a copy
/// neither shares nor frees.
fn is_plain(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, args) if args.is_empty() && matches!(
        name.as_str(),
        "bool" | "int8" | "int16" | "int32" | "int64" | "uint8" | "uint16" | "uint32" | "uint64"
            | "float32" | "float64"
    ))
}

fn root(place: &str) -> &str {
    place.split_once('.').map_or(place, |(root, _)| root)
}

fn small(function: &MirFunction) -> Option<Small> {
    let [block] = function.blocks.as_slice() else {
        return None;
    };
    let Terminator::Return(result) = &block.terminator else {
        return None;
    };
    // Entering and leaving a `with` and dropping a value name their methods.
    let special = function
        .name
        .rsplit('.')
        .next()
        .is_some_and(|name| name.starts_with("__"));
    if special
        || !matches!(
            function.receiver,
            Some(MirReceiverKind::Borrow | MirReceiverKind::BorrowMut)
        )
        || !(function.return_type == Type::Unit || is_plain(&function.return_type))
    {
        return None;
    }
    let locals = function
        .local_types
        .iter()
        .map(|local| (local.name.clone(), local.ty.clone()))
        .chain(
            function
                .params
                .iter()
                .map(|param| (param.name.clone(), param.ty.clone())),
        )
        .collect::<BTreeMap<_, _>>();
    let method = Small {
        params: function
            .params
            .iter()
            .filter(|param| param.name != "self")
            .cloned()
            .collect(),
        locals,
        instructions: block
            .instructions
            .iter()
            .filter(|instruction| !matches!(instruction, Instruction::SourceLocation { .. }))
            .cloned()
            .collect(),
        result: result.clone(),
        returns: function.return_type.clone(),
    };
    let fits = method.instructions.len() <= MAX_INSTRUCTIONS
        && method
            .params
            .iter()
            .all(|param| is_plain(&param.ty) || method.moves(param))
        && method.instructions.iter().all(|one| method.is_quiet(one))
        && method.reads_plainly(result);
    fits.then_some(method)
}

impl Small {
    /// Whether the method owns `param` and hands it on, so that nothing is
    /// left of it to release at the method's end.
    fn moves(&self, param: &MirParam) -> bool {
        param.passing == MirReceiverKind::Value
            && self.instructions.iter().any(|instruction| {
                matches!(instruction, Instruction::Assign {
                    value: Rvalue::Call { args, .. },
                    ..
                } if args.iter().any(|arg| {
                    matches!(&arg.value, Operand::MovePlace(place) if *place == param.name)
                }))
            })
    }

    /// Whether `operand` is a constant or a plain value: one in a local, or
    /// one in a field of the receiver whose type the result's local gives.
    fn reads_plainly(&self, operand: &Operand) -> bool {
        match operand {
            Operand::Place(place) | Operand::MovePlace(place) => {
                self.locals.get(place).is_some_and(is_plain)
            }
            Operand::Int(_) | Operand::Float(_) | Operand::Bool(_) | Operand::Unit => true,
            _ => false,
        }
    }

    /// Whether `instruction` cannot fail, runs no function, and leaves
    /// nothing for the end of the method to release.
    fn is_quiet(&self, instruction: &Instruction) -> bool {
        match instruction {
            // The unit an append gives.
            Instruction::Eval {
                value: Operand::Place(place),
            } => self
                .locals
                .get(place)
                .is_some_and(|ty| is_plain(ty) || *ty == Type::Unit),
            Instruction::Assign { target, value } => {
                let field = root(target) == "self";
                if !field && target.contains('.') {
                    return false;
                }
                let made = self.locals.get(target);
                match value {
                    Rvalue::Use(Operand::Place(place)) if !field && root(place) == "self" => {
                        made.is_some_and(is_plain)
                    }
                    Rvalue::Use(value) => {
                        (field || made.is_some_and(is_plain)) && self.reads_plainly(value)
                    }
                    Rvalue::Binary {
                        left,
                        right,
                        trap: ArithmeticTrap::None,
                        op,
                        ..
                    } => {
                        !field
                            && made.is_some_and(is_plain)
                            && self.reads_plainly(left)
                            && self.reads_plainly(right)
                            && self.is_float_or_comparison(*op, left, right)
                    }
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                op,
                                receiver: Some(Operand::Place(receiver)),
                                receiver_place: Some(place),
                            },
                        args,
                        ..
                    } if receiver == place && !field => self.is_quiet_op(*op, receiver, args),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// Comparisons never fail, and neither do sums and products of floats.
    fn is_float_or_comparison(&self, op: BinaryOp, left: &Operand, right: &Operand) -> bool {
        let float = |operand: &Operand| match operand {
            Operand::Place(place) | Operand::MovePlace(place) => self
                .locals
                .get(place)
                .is_some_and(|ty| *ty == Type::named("float64") || *ty == Type::named("float32")),
            operand => matches!(operand, Operand::Float(_)),
        };
        match op {
            BinaryOp::Eq
            | BinaryOp::NotEq
            | BinaryOp::Less
            | BinaryOp::LessEq
            | BinaryOp::Greater
            | BinaryOp::GreaterEq => true,
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul => float(left) && float(right),
            _ => false,
        }
    }

    fn is_quiet_op(&self, op: RuntimeOp, receiver: &str, args: &[MirArg]) -> bool {
        let list = root(receiver) == "self" && receiver.contains('.');
        match op {
            RuntimeOp::List(ListOp::Len | ListOp::IsEmpty) => list,
            // The value is a plain one, or a parameter that owns it.
            RuntimeOp::List(ListOp::Push | ListOp::PushScalar(_)) => {
                list && args.iter().all(|arg| {
                    self.reads_plainly(&arg.value)
                        || matches!(&arg.value, Operand::MovePlace(place)
                            if self.params.iter().any(|param| param.name == *place))
                })
            }
            RuntimeOp::Scalar(
                ScalarOp::SaturatingAdd
                | ScalarOp::SaturatingSub
                | ScalarOp::WrappingAdd
                | ScalarOp::WrappingSub
                | ScalarOp::WrappingMul
                | ScalarOp::ToFloat,
            ) => {
                self.locals.get(receiver).is_some_and(is_plain)
                    && args.iter().all(|arg| self.reads_plainly(&arg.value))
            }
            _ => false,
        }
    }

    /// What replaces `target = place.method(args)`, or `None` when an
    /// argument cannot take its parameter's place.
    fn at_call(
        &self,
        target: &str,
        receiver: &str,
        args: &[MirArg],
        fresh: &mut impl FnMut() -> String,
        added: &mut Vec<MirLocalType>,
    ) -> Option<Vec<Instruction>> {
        if args.len() != self.params.len() {
            return None;
        }
        let mut names = BTreeMap::<String, String>::new();
        let mut instructions = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let param = match &arg.name {
                Some(name) => self.params.iter().find(|param| param.name == *name)?,
                None => &self.params[index],
            };
            let simple = match &arg.value {
                Operand::Place(_) => is_plain(&param.ty),
                Operand::MovePlace(_) => true,
                Operand::Int(_) | Operand::Float(_) | Operand::Bool(_) => is_plain(&param.ty),
                _ => false,
            };
            if !simple || arg.writeback_place.is_some() || names.contains_key(&param.name) {
                return None;
            }
            let name = fresh();
            added.push(MirLocalType {
                name: name.clone(),
                ty: param.ty.clone(),
            });
            instructions.push(Instruction::Assign {
                target: name.clone(),
                value: Rvalue::Use(arg.value.clone()),
            });
            names.insert(param.name.clone(), name);
        }
        let mut rename = |place: &str| -> String {
            let (first, rest) = place
                .split_once('.')
                .map_or((place, None), |(first, rest)| (first, Some(rest)));
            let first = if first == "self" {
                receiver.to_string()
            } else {
                names
                    .entry(first.to_string())
                    .or_insert_with(|| {
                        let name = fresh();
                        added.push(MirLocalType {
                            name: name.clone(),
                            ty: self.locals.get(first).cloned().unwrap_or(Type::Unit),
                        });
                        name
                    })
                    .clone()
            };
            rest.map_or(first.clone(), |rest| format!("{first}.{rest}"))
        };
        for instruction in &self.instructions {
            instructions.push(renamed(instruction, &mut rename)?);
        }
        instructions.push(Instruction::Assign {
            target: target.to_string(),
            value: Rvalue::Use(if self.returns == Type::Unit {
                Operand::Unit
            } else {
                renamed_operand(&self.result, &mut rename)
            }),
        });
        Some(instructions)
    }
}

fn renamed_operand(operand: &Operand, rename: &mut impl FnMut(&str) -> String) -> Operand {
    match operand {
        Operand::Place(place) => Operand::Place(rename(place)),
        Operand::MovePlace(place) => Operand::MovePlace(rename(place)),
        operand => operand.clone(),
    }
}

/// One of the instructions [`Small::is_quiet`] accepts, with other names.
fn renamed(
    instruction: &Instruction,
    rename: &mut impl FnMut(&str) -> String,
) -> Option<Instruction> {
    Some(match instruction {
        Instruction::Eval { value } => Instruction::Eval {
            value: renamed_operand(value, rename),
        },
        Instruction::Assign { target, value } => {
            let value = match value {
                Rvalue::Use(value) => Rvalue::Use(renamed_operand(value, rename)),
                Rvalue::Binary {
                    op,
                    left,
                    right,
                    span,
                    trap,
                } => Rvalue::Binary {
                    op: *op,
                    left: renamed_operand(left, rename),
                    right: renamed_operand(right, rename),
                    span: *span,
                    trap: *trap,
                },
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op,
                            receiver: Some(receiver),
                            receiver_place: Some(place),
                        },
                    args,
                    type_args,
                } => Rvalue::Call {
                    callee: CallTarget::Runtime {
                        op: *op,
                        receiver: Some(renamed_operand(receiver, rename)),
                        receiver_place: Some(rename(place)),
                    },
                    args: args
                        .iter()
                        .map(|arg| MirArg {
                            name: arg.name.clone(),
                            value: renamed_operand(&arg.value, rename),
                            writeback_place: arg.writeback_place.as_deref().map(&mut *rename),
                        })
                        .collect(),
                    type_args: type_args.clone(),
                },
                _ => return None,
            };
            Instruction::Assign {
                target: rename(target),
                value,
            }
        }
        _ => return None,
    })
}

fn expand_in(function: &mut MirFunction, methods: &BTreeMap<String, Small>) {
    let loans = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::BeginLoan { loan, .. }
            | Instruction::BeginElementLoan { loan, .. }
            | Instruction::BeginReturnedLoan { loan, .. }
            | Instruction::Reborrow { loan, .. }
            | Instruction::ReborrowElement { loan, .. } => Some(loan.clone()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let mut next = function
        .local_types
        .iter()
        .filter_map(|local| local.name.strip_prefix("%t")?.parse::<usize>().ok())
        .max()
        .map_or(0, |last| last + 1);
    let mut fresh = move || {
        next += 1;
        format!("%t{}", next - 1)
    };
    for block in &mut function.blocks {
        let mut at = 0;
        while at < block.instructions.len() {
            let changed = match &block.instructions[at] {
                Instruction::Assign {
                    target,
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Member {
                                    object: Operand::Place(object),
                                    receiver_place: Some(place),
                                    dispatch: Some(MethodDispatch::Static { function }),
                                    ..
                                },
                            args,
                            ..
                        },
                } if object == place && !loans.contains(root(place)) => {
                    methods.get(function).and_then(|method| {
                        let mut added = Vec::new();
                        let instructions =
                            method.at_call(target, place, args, &mut fresh, &mut added)?;
                        Some((instructions, added))
                    })
                }
                _ => None,
            };
            let Some((instructions, added)) = changed else {
                at += 1;
                continue;
            };
            function.local_types.extend(added);
            let taken = instructions.len();
            block.instructions.splice(at..=at, instructions);
            at += taken;
        }
    }
}

#[cfg(test)]
#[path = "small_methods_tests.rs"]
mod tests;
