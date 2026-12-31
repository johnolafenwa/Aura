//! `array.map(function)` as a loop.
//!
//! The runtime's `map` boxes each element and calls the function through its
//! value. [`expand`] states the loop a program could write itself instead:
//! it reads each element of the flattened Array, calls the function, and
//! writes the result into a new Array, which then takes the shape of the
//! first. Generated code reads and writes the elements in place and calls a
//! named function directly. A mask, an `Array[bool]`, has no element reads and
//! writes of that kind, so a `map` that takes or makes one stays as it is.
//!
//! This runs on MIR the compiler made, after the proved checks are removed,
//! so the verifier reads `map` as the one operation the source names.

use super::*;
use crate::runtime_ops::{ArrayOp, FunctionOp};

/// Expands every `Array.map` whose Array is a place.
pub(super) fn expand(module: &mut MirModule) {
    let named = module
        .functions
        .iter()
        .filter(|function| {
            function.receiver.is_none()
                && matches!(
                    function.params.as_slice(),
                    [param] if param.passing == MirReceiverKind::Borrow
                )
        })
        .map(|function| function.name.clone())
        .collect::<BTreeSet<_>>();
    for function in module
        .functions
        .iter_mut()
        .chain(module.top_level.iter_mut())
    {
        let mut block = 0;
        while block < function.blocks.len() {
            if let Some((at, map)) = find(function, block) {
                write(function, block, at, map, &named);
            }
            // What follows the call is in a block at the end.
            block += 1;
        }
    }
}

struct Map {
    target: String,
    array: String,
    callback: Operand,
    line: MirArg,
    column: MirArg,
    element: Type,
    result: Type,
}

fn find(function: &MirFunction, block: usize) -> Option<(usize, Map)> {
    let place_type = |place: &str| {
        function
            .local_types
            .iter()
            .find(|local| local.name == place)
            .map(|local| &local.ty)
    };
    let element_of = |place: &str| match place_type(place)? {
        Type::Named(name, args)
            if name == "Array" && args.len() == 1 && args[0] != Type::named("bool") =>
        {
            Some(args[0].clone())
        }
        _ => None,
    };
    function.blocks[block]
        .instructions
        .iter()
        .enumerate()
        .find_map(|(at, instruction)| {
            let Instruction::Assign {
                target,
                value:
                    Rvalue::Call {
                        callee:
                            CallTarget::Runtime {
                                op: RuntimeOp::Array(ArrayOp::Map),
                                receiver: Some(Operand::Place(array)),
                                ..
                            },
                        args,
                        ..
                    },
            } = instruction
            else {
                return None;
            };
            let [callback] = args.as_slice() else {
                return None;
            };
            let coordinate = |value: usize| MirArg {
                name: None,
                value: Operand::Int(value as u128),
                writeback_place: None,
            };
            Some((
                at,
                Map {
                    target: target.clone(),
                    array: array.clone(),
                    callback: callback.value.clone(),
                    line: coordinate(function.span.line),
                    column: coordinate(function.span.column),
                    element: element_of(array)?,
                    result: element_of(target)?,
                },
            ))
        })
}

fn write(function: &mut MirFunction, block: usize, at: usize, map: Map, named: &BTreeSet<String>) {
    let mut next = function
        .local_types
        .iter()
        .filter_map(|local| local.name.strip_prefix("%t")?.parse::<usize>().ok())
        .max()
        .map_or(0, |last| last + 1);
    let mut local = |ty: Type| {
        let name = format!("%t{next}");
        next += 1;
        function.local_types.push(MirLocalType {
            name: name.clone(),
            ty,
        });
        name
    };
    let int64 = Type::named("int64");
    let ints = Type::Named("list".to_string(), vec![int64.clone()]);
    let array_of = |element: &Type| Type::Named("Array".to_string(), vec![element.clone()]);
    let flat = local(array_of(&map.element));
    let length = local(int64.clone());
    let lengths = local(ints.clone());
    let output = local(array_of(&map.result));
    let index = local(int64);
    let more = local(Type::named("bool"));
    let element = local(map.element.clone());
    let result = local(map.result.clone());
    let ignored = local(Type::Unit);
    let shape = local(ints);

    let place = |place: &str| Operand::Place(place.to_string());
    let arg = |value: Operand| MirArg {
        name: None,
        value,
        writeback_place: None,
    };
    let call = |target: &str, callee: CallTarget, args: Vec<MirArg>| Instruction::Assign {
        target: target.to_string(),
        value: Rvalue::Call {
            callee,
            args,
            type_args: Default::default(),
        },
    };
    let member = |op: ArrayOp, array: &str| CallTarget::Runtime {
        op: RuntimeOp::Array(op),
        receiver: Some(place(array)),
        receiver_place: Some(array.to_string()),
    };
    let step = |op: BinaryOp, right: Operand, trap: ArithmeticTrap| Rvalue::Binary {
        op,
        left: place(&index),
        right,
        span: function.span,
        trap,
    };
    let label = |part: &str| {
        format!(
            "{}_array_map_{part}_{}",
            function.blocks[block].label,
            function.blocks.len()
        )
    };
    let [dispatch, body, done] = ["dispatch", "body", "done"].map(label);
    let callee = match &map.callback {
        Operand::Function { name, .. } if named.contains(name) => CallTarget::Name(name.clone()),
        callback => CallTarget::Value(callback.clone()),
    };

    let rest = function.blocks[block].instructions.split_off(at + 1);
    let before = &mut function.blocks[block];
    before.instructions.pop();
    let after = std::mem::replace(&mut before.terminator, Terminator::Goto(dispatch.clone()));
    before.instructions.extend([
        call(&flat, member(ArrayOp::Flatten, &map.array), Vec::new()),
        call(&length, member(ArrayOp::Len, &flat), Vec::new()),
        Instruction::Assign {
            target: lengths.clone(),
            value: Rvalue::VecLiteral {
                elements: vec![place(&length)],
                element_type: Type::named("int64"),
            },
        },
        call(
            &output,
            CallTarget::Runtime {
                op: RuntimeOp::Function(FunctionOp::ArrayZeros),
                receiver: None,
                receiver_place: None,
            },
            vec![arg(place(&lengths))],
        ),
        Instruction::Assign {
            target: index.clone(),
            value: Rvalue::Use(Operand::Int(0)),
        },
    ]);
    let mut finish = vec![
        call(&shape, member(ArrayOp::Shape, &map.array), Vec::new()),
        call(
            &map.target,
            member(ArrayOp::Reshape, &output),
            vec![arg(place(&shape))],
        ),
    ];
    finish.extend(rest);
    function.blocks.extend([
        BasicBlock {
            label: dispatch.clone(),
            instructions: vec![Instruction::Assign {
                target: more.clone(),
                value: step(BinaryOp::Less, place(&length), ArithmeticTrap::None),
            }],
            terminator: Terminator::Branch {
                condition: place(&more),
                then_label: body.clone(),
                else_label: done.clone(),
            },
        },
        BasicBlock {
            label: body,
            instructions: vec![
                call(
                    &element,
                    member(ArrayOp::Index, &flat),
                    vec![arg(place(&index)), map.line.clone(), map.column.clone()],
                ),
                call(&result, callee, vec![arg(place(&element))]),
                call(
                    &ignored,
                    member(ArrayOp::WriteAt, &output),
                    vec![
                        arg(Operand::Int(1)),
                        arg(place(&index)),
                        arg(Operand::Int(0)),
                        arg(Operand::Int(0)),
                        arg(Operand::Int(0)),
                        arg(place(&result)),
                        map.line,
                        map.column,
                    ],
                ),
                Instruction::Assign {
                    target: index.clone(),
                    value: step(BinaryOp::Add, Operand::Int(1), ArithmeticTrap::Overflow),
                },
                Instruction::Safepoint,
            ],
            terminator: Terminator::Goto(dispatch),
        },
        BasicBlock {
            label: done,
            instructions: finish,
            terminator: after,
        },
    ]);
}
