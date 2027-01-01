//! Calls that return a view of a list element or a field.
//!
//! `view mut node = graph.node(i)` calls a function that works out where the
//! element is, reads a copy of it, and returns the copy with the place it
//! came from. The caller drops the copy and starts a loan of the place, which
//! generated code can only reach by walking to it again on every use.
//!
//! [`expand`] splits such a function in two. A copy of it, `Graph.node[at]`,
//! runs everything the function runs but returns the position of the element,
//! and the caller lends that element itself, as `view mut node =
//! graph.nodes[i]` does. The copy checks the position and fails as the
//! function does, in the function's own frame. A function that only names a
//! field, `return view mut self.width`, is not called at all.
//!
//! Only a function whose every return lends an element of one list, or one
//! field, reached from the same parameter is split. This runs on MIR the
//! compiler made, after the proved checks are removed and before the
//! ownership pass.

use super::*;
use crate::runtime_ops::ListOp;

/// Where a function's returned view points, seen from its origin parameter.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    /// The parameter, or `self`, the view comes from.
    origin: String,
    /// The fields from it to the list, or to the value itself.
    path: String,
    /// The place inside the selected element, for a view of an element.
    projection: Option<String>,
}

/// A function that returns a view, and what a caller does instead of taking
/// the view from it.
struct Split {
    target: Target,
    /// The copy that returns the element's position.
    position: Option<MirFunction>,
}

pub(super) fn expand(module: &mut MirModule) {
    let called = module
        .functions
        .iter()
        .chain(module.top_level.iter())
        .flat_map(|function| &function.blocks)
        .flat_map(|block| block.instructions.windows(2))
        .filter_map(|pair| match pair {
            [Instruction::Assign {
                value: Rvalue::Call { callee, .. },
                ..
            }, Instruction::BeginReturnedLoan { .. }] => callee_name(callee),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    if called.is_empty() {
        return;
    }
    let splits = module
        .functions
        .iter()
        .filter(|function| called.contains(function.name.as_str()))
        .filter_map(|function| Some((function.name.clone(), split(function)?)))
        .collect::<BTreeMap<_, _>>();
    let fields = module
        .classes
        .iter()
        .filter(|class| class.type_params.is_empty())
        .map(|class| (class.name.clone(), class.fields.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut used = BTreeSet::new();
    for function in module
        .functions
        .iter_mut()
        .chain(module.top_level.iter_mut())
    {
        lend_in(function, &splits, &fields, &mut used);
    }
    module.functions.extend(
        splits
            .into_iter()
            .filter(|(name, _)| used.contains(name))
            .filter_map(|(_, split)| split.position),
    );
}

fn callee_name(callee: &CallTarget) -> Option<&str> {
    match callee {
        CallTarget::Name(name) => Some(name),
        CallTarget::Member {
            dispatch: Some(MethodDispatch::Static { function }),
            ..
        } => Some(function),
        _ => None,
    }
}

pub(super) fn split_place(place: &str) -> (&str, &str) {
    place.split_once('.').unwrap_or((place, ""))
}

fn join_place(root: &str, path: &str) -> String {
    if path.is_empty() {
        root.to_string()
    } else {
        format!("{root}.{path}")
    }
}

fn split(function: &MirFunction) -> Option<Split> {
    let mut targets = Vec::new();
    for block in &function.blocks {
        if let Terminator::Return(value) = &block.terminator {
            targets.push((block, returned(function, block, value)?));
        }
    }
    let target = targets.first()?.1.target.clone();
    if targets
        .iter()
        .any(|(_, returned)| returned.target != target)
    {
        return None;
    }
    if target.projection.is_none() {
        // Nothing but the read of the field.
        let [block] = function.blocks.as_slice() else {
            return None;
        };
        let quiet = block.instructions.iter().all(|instruction| {
            matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Use(_),
                    ..
                } | Instruction::ReturnLoan { .. }
                    | Instruction::SourceLocation { .. }
            )
        });
        return quiet.then_some(Split {
            target,
            position: None,
        });
    }
    let ends = targets
        .into_iter()
        .map(|(block, returned)| (block.label.clone(), returned))
        .collect::<Vec<_>>();
    Some(Split {
        position: Some(position_function(function, &target, ends)?),
        target,
    })
}

/// How one block of a function returns its view.
struct Returned {
    target: Target,
    /// The instructions that read the copy and make the loan.
    left_out: Vec<usize>,
    /// The checked read of the element, and its position.
    read: Option<(Instruction, Operand)>,
}

fn returned(function: &MirFunction, block: &BasicBlock, value: &Operand) -> Option<Returned> {
    let (at, loan, origin) =
        block
            .instructions
            .iter()
            .enumerate()
            .find_map(|(at, instruction)| match instruction {
                Instruction::ReturnLoan { loan, origin } => Some((at, loan, origin)),
                _ => None,
            })?;
    let is_origin = |place: &str| split_place(place).0 == origin;
    if is_origin(loan) && loan != origin {
        return Some(Returned {
            target: Target {
                origin: origin.clone(),
                path: split_place(loan).1.to_string(),
                projection: None,
            },
            left_out: Vec::new(),
            read: None,
        });
    }
    let begin = at.checked_sub(1)?;
    let Instruction::BeginElementLoan {
        loan: element,
        source,
        selector,
        projection,
        ..
    } = &block.instructions[begin]
    else {
        return None;
    };
    let whole_number = match selector {
        Operand::Int(_) => true,
        Operand::Place(place) => {
            local_type(function, place).is_some_and(|ty| *ty == Type::named("int64"))
        }
        _ => false,
    };
    if element != loan || !is_origin(source) || !whole_number {
        return None;
    }
    // The copy: a read of the element, then of the fields the view names.
    let mut left_out = vec![begin, at];
    let mut wanted = match value {
        Operand::Place(place) | Operand::MovePlace(place) => place.as_str(),
        _ => return None,
    };
    for index in (0..begin).rev() {
        let instruction = &block.instructions[index];
        let Instruction::Assign { target, value } = instruction else {
            continue;
        };
        if target != wanted {
            continue;
        }
        left_out.push(index);
        match value {
            Rvalue::Member {
                object: Operand::Place(object) | Operand::MovePlace(object),
                ..
            }
            | Rvalue::Use(Operand::Place(object) | Operand::MovePlace(object)) => wanted = object,
            Rvalue::Call {
                callee:
                    CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::Index),
                        receiver: Some(Operand::Place(list)),
                        ..
                    },
                ..
            } if list == source => {
                return Some(Returned {
                    target: Target {
                        origin: origin.clone(),
                        path: split_place(source).1.to_string(),
                        projection: Some(projection.clone()),
                    },
                    left_out,
                    read: Some((instruction.clone(), selector.clone())),
                });
            }
            _ => return None,
        }
    }
    None
}

pub(super) fn local_type<'f>(function: &'f MirFunction, place: &str) -> Option<&'f Type> {
    function
        .local_types
        .iter()
        .find(|local| local.name == place)
        .map(|local| &local.ty)
}

/// Names temporaries no local of `function` has.
fn fresh_locals(function: &MirFunction) -> impl FnMut() -> String {
    let mut next = function
        .local_types
        .iter()
        .filter_map(|local| local.name.strip_prefix("%t")?.parse::<usize>().ok())
        .max()
        .map_or(0, |last| last + 1);
    move || {
        next += 1;
        format!("%t{}", next - 1)
    }
}

/// A copy of `function` that returns the position its view selects, counted
/// from the start of the list.
fn position_function(
    function: &MirFunction,
    target: &Target,
    ends: Vec<(String, Returned)>,
) -> Option<MirFunction> {
    let int64 = Type::named("int64");
    let mut copy = function.clone();
    copy.name = format!("{}[at]", function.name);
    copy.return_type = int64.clone();
    let list = join_place(&target.origin, &target.path);
    let mut fresh = fresh_locals(function);
    for (label, returned) in ends {
        let (read, selector) = returned.read?;
        let mut names = Vec::new();
        for ty in ["int64", "int64", "bool", "bool", "int64", "bool"] {
            let name = fresh();
            copy.local_types.push(MirLocalType {
                name: name.clone(),
                ty: Type::named(ty),
            });
            names.push(name);
        }
        let [position, length, below, counted, from_end, within]: [String; 6] =
            names.try_into().ok()?;
        let place = |place: &str| Operand::Place(place.to_string());
        let binary = |target: &str, op, left, right, trap| Instruction::Assign {
            target: target.to_string(),
            value: Rvalue::Binary {
                op,
                left,
                right,
                span: function.span,
                trap,
            },
        };
        let blocks = [
            "from_start",
            "from_end",
            "found",
            "found_from_end",
            "missing",
        ]
        .map(|part| format!("{label}_view_{part}"));
        let [start, end, found, found_end, missing] = &blocks;
        let branch = |condition: &str, yes: &String, no: &String| Terminator::Branch {
            condition: place(condition),
            then_label: yes.clone(),
            else_label: no.clone(),
        };
        let block = copy.blocks.iter_mut().find(|block| block.label == label)?;
        let mut index = 0;
        block.instructions.retain(|_| {
            index += 1;
            !returned.left_out.contains(&(index - 1))
        });
        block.instructions.extend([
            Instruction::Assign {
                target: position.clone(),
                value: Rvalue::Use(selector),
            },
            Instruction::Assign {
                target: length.clone(),
                value: Rvalue::Call {
                    callee: CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::Len),
                        receiver: Some(place(&list)),
                        receiver_place: Some(list.clone()),
                    },
                    args: Vec::new(),
                    type_args: Default::default(),
                },
            },
            binary(
                &below,
                BinaryOp::Less,
                place(&position),
                place(&length),
                ArithmeticTrap::None,
            ),
        ]);
        block.terminator = branch(&below, start, missing);
        let made = |label: &String, instructions, terminator| BasicBlock {
            label: label.clone(),
            instructions,
            terminator,
        };
        copy.blocks.extend([
            made(
                start,
                vec![binary(
                    &counted,
                    BinaryOp::GreaterEq,
                    place(&position),
                    Operand::Int(0),
                    ArithmeticTrap::None,
                )],
                branch(&counted, found, end),
            ),
            // A negative position counts back from the end.
            made(
                end,
                vec![
                    binary(
                        &from_end,
                        BinaryOp::Add,
                        place(&position),
                        place(&length),
                        ArithmeticTrap::Overflow,
                    ),
                    binary(
                        &within,
                        BinaryOp::GreaterEq,
                        place(&from_end),
                        Operand::Int(0),
                        ArithmeticTrap::None,
                    ),
                ],
                branch(&within, found_end, missing),
            ),
            made(found, Vec::new(), Terminator::Return(place(&position))),
            made(found_end, Vec::new(), Terminator::Return(place(&from_end))),
            // The read reports the position it was given.
            made(missing, vec![read], Terminator::Return(place(&position))),
        ]);
    }
    if let Some(passing) = copy.receiver.take() {
        let ty = local_type(function, "self")?.clone();
        copy.params.insert(
            0,
            MirParam {
                name: "self".to_string(),
                passing,
                ty,
                default_function: None,
                keyword_only: false,
            },
        );
    }
    // The view may change the origin and the copy does not, unless the rest
    // of the function does.
    let origin = copy
        .params
        .iter()
        .position(|param| param.name == target.origin)?;
    if copy.params[origin].passing == MirReceiverKind::BorrowMut
        && copy
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .all(|instruction| reads_only(instruction, &target.origin))
    {
        copy.params[origin].passing = MirReceiverKind::Borrow;
    }
    Some(copy)
}

/// Whether `instruction` can only read `root`.
fn reads_only(instruction: &Instruction, root: &str) -> bool {
    let mut mentions = Vec::new();
    instruction_place_mentions(instruction, &mut mentions);
    if let Instruction::Assign { target, .. } = instruction {
        if split_place(target).0 == root {
            return false;
        }
    }
    mentions.iter().all(|place| split_place(place).0 != root)
        || matches!(
            instruction,
            Instruction::Assign {
                value: Rvalue::Use(Operand::Place(_))
                    | Rvalue::Member { .. }
                    | Rvalue::Binary { .. }
                    | Rvalue::Unary { .. }
                    | Rvalue::Cast { .. }
                    | Rvalue::Call {
                        callee: CallTarget::Runtime {
                            op: RuntimeOp::List(ListOp::Len | ListOp::Index),
                            ..
                        },
                        ..
                    },
                ..
            }
        )
}

/// The type of the field `path` inside a value of type `ty`, when every
/// class on the way has no type parameters.
pub(super) fn field_type(
    ty: &Type,
    path: &str,
    fields: &BTreeMap<String, Vec<MirClassField>>,
) -> Option<Type> {
    let mut ty = ty.clone();
    for name in path.split('.').filter(|name| !name.is_empty()) {
        let Type::Named(class, args) = &ty else {
            return None;
        };
        let field = fields
            .get(class)
            .filter(|_| args.is_empty())?
            .iter()
            .find(|field| field.name == name)?;
        ty = field.ty.clone();
    }
    Some(ty)
}

fn lend_in(
    function: &mut MirFunction,
    splits: &BTreeMap<String, Split>,
    fields: &BTreeMap<String, Vec<MirClassField>>,
    used: &mut BTreeSet<String>,
) {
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
    let mut fresh = fresh_locals(function);
    for block in 0..function.blocks.len() {
        let mut at = 0;
        while at + 1 < function.blocks[block].instructions.len() {
            if let Some(change) = plan(
                function, block, at, splits, fields, &loans, &mut fresh, used,
            ) {
                let taken = change.instructions.len();
                function.local_types.extend(change.locals);
                function.blocks[block]
                    .instructions
                    .splice(at..at + 2, change.instructions);
                if let Some((loan, held)) = change.held {
                    end_after(function, &loan, &held);
                }
                at += taken;
            } else {
                at += 1;
            }
        }
    }
}

/// Ends the loan `held` wherever `loan`, which goes through it, ends.
fn end_after(function: &mut MirFunction, loan: &str, held: &str) {
    for block in &mut function.blocks {
        let mut at = 0;
        while at < block.instructions.len() {
            let ends = matches!(&block.instructions[at], Instruction::EndLoan { loan: ended } if ended == loan);
            at += 1;
            if ends {
                block.instructions.insert(
                    at,
                    Instruction::EndLoan {
                        loan: held.to_string(),
                    },
                );
                at += 1;
            }
        }
    }
}

struct Change {
    instructions: Vec<Instruction>,
    locals: Vec<MirLocalType>,
    /// The loan the caller asked for and the loan it goes through.
    held: Option<(String, String)>,
}

#[allow(clippy::too_many_arguments)]
fn plan(
    function: &MirFunction,
    block: usize,
    at: usize,
    splits: &BTreeMap<String, Split>,
    fields: &BTreeMap<String, Vec<MirClassField>>,
    loans: &BTreeSet<String>,
    fresh: &mut impl FnMut() -> String,
    used: &mut BTreeSet<String>,
) -> Option<Change> {
    let [Instruction::Assign {
        target: copied,
        value: Rvalue::Call {
            callee,
            args,
            type_args,
        },
    }, Instruction::BeginReturnedLoan {
        loan,
        origin,
        mutable,
        ..
    }] = &function.blocks[block].instructions[at..at + 2]
    else {
        return None;
    };
    let name = callee_name(callee)?;
    let split = splits.get(name)?;
    // The copy is the caller's only to drop, and one loan has one place it
    // begins and is not handed on.
    let mut begins = 0;
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        match instruction {
            Instruction::BeginReturnedLoan { loan: other, .. } if other == loan => begins += 1,
            Instruction::ReturnLoan { loan: other, .. } if split_place(other).0 == loan => {
                return None
            }
            _ => {}
        }
        let mut mentions = Vec::new();
        instruction_place_mentions(instruction, &mut mentions);
        if mentions.iter().any(|place| split_place(place).0 == copied) {
            return None;
        }
    }
    if begins != 1
        || function
            .blocks
            .iter()
            .flat_map(|block| terminator_place_mentions(&block.terminator))
            .any(|place| split_place(place).0 == copied)
    {
        return None;
    }

    let mut instructions = Vec::new();
    let mut locals = Vec::new();
    let position = match &split.position {
        Some(called) => {
            let position = fresh();
            locals.push(MirLocalType {
                name: position.clone(),
                ty: Type::named("int64"),
            });
            let mut args = args.clone();
            if let CallTarget::Member { object, .. } = callee {
                args.insert(
                    0,
                    MirArg {
                        name: None,
                        value: object.clone(),
                        writeback_place: Some(origin.clone()),
                    },
                );
            }
            // An argument the function no longer changes is not written back.
            for (index, arg) in args.iter_mut().enumerate() {
                let param = match &arg.name {
                    Some(name) => called.params.iter().find(|param| param.name == *name),
                    None => called.params.get(index),
                }?;
                if param.passing != MirReceiverKind::BorrowMut {
                    arg.writeback_place = None;
                }
            }
            instructions.push(Instruction::Assign {
                target: position.clone(),
                value: Rvalue::Call {
                    callee: CallTarget::Name(called.name.clone()),
                    args,
                    type_args: type_args.clone(),
                },
            });
            Some((position, split.target.projection.clone()?))
        }
        None => None,
    };
    let (root, inside) = split_place(origin);
    let path = join_place(inside, &split.target.path);
    let path = path.trim_matches('.').to_string();
    let mut held = None;
    if loans.contains(root) {
        let mut parent = root.to_string();
        if let (Some(_), false) = (&position, path.is_empty()) {
            let through = fresh();
            locals.push(MirLocalType {
                name: through.clone(),
                ty: field_type(local_type(function, root)?, &path, fields)?,
            });
            instructions.push(Instruction::Reborrow {
                loan: through.clone(),
                parent,
                projection: path.clone(),
                mutable: *mutable,
            });
            held = Some((loan.clone(), through.clone()));
            parent = through;
        }
        instructions.push(match position {
            Some((position, projection)) => Instruction::ReborrowElement {
                loan: loan.clone(),
                parent,
                selector: Operand::Place(position),
                projection,
                mutable: *mutable,
                span: function.span,
                proved: false,
            },
            None => Instruction::Reborrow {
                loan: loan.clone(),
                parent,
                projection: path,
                mutable: *mutable,
            },
        });
    } else {
        let source = join_place(root, &path);
        instructions.push(match position {
            Some((position, projection)) => Instruction::BeginElementLoan {
                loan: loan.clone(),
                source,
                selector: Operand::Place(position),
                projection,
                mutable: *mutable,
                span: function.span,
                checked: true,
                proved: false,
            },
            None => Instruction::BeginLoan {
                loan: loan.clone(),
                source,
                mutable: *mutable,
            },
        });
    }
    used.insert(name.to_string());
    Some(Change {
        instructions,
        locals,
        held,
    })
}

#[cfg(test)]
#[path = "returned_views_tests.rs"]
mod tests;
