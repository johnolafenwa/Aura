//! The types of `sandbox.run` calls in MIR (ADR-0315).
//!
//! The two processes of a call pass values by their types. A call's last
//! argument is a constant that says what the types are, down to the fields
//! of each class, so neither the runtime nor a backend has to know a
//! program's classes.

use aura_runtime::sandbox::codec::{CallTypes, ClassShape, EnumShape};
use aura_runtime::sandbox::host::NAME;

use crate::mir::{CallTarget, Instruction, MirModule, Operand, Rvalue};
use crate::runtime_ops::RuntimeOp;
use crate::sema::Type;

/// Whether the module calls `sandbox.run`, so its program must be able to
/// start as its own sandbox.
pub(crate) fn is_used(module: &MirModule) -> bool {
    calls_host(module, NAME)
}

/// Whether the module calls the operation `name` of the runtime.
pub(crate) fn calls_host(module: &MirModule, name: &str) -> bool {
    module
        .functions
        .iter()
        .chain(&module.top_level)
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.instructions)
        .any(|instruction| {
            matches!(
                instruction,
                Instruction::Assign {
                    value: Rvalue::Call {
                        callee: CallTarget::Runtime {
                            op: RuntimeOp::Host(builtin),
                            ..
                        },
                        ..
                    },
                    ..
                } if builtin.name() == name
            )
        })
}

/// Fills in the types of every `sandbox.run` call.
pub(crate) fn describe_calls(module: &mut MirModule) {
    let mut functions = std::mem::take(&mut module.functions);
    let top_level = module.top_level.take();
    let mut all = functions.iter_mut().collect::<Vec<_>>();
    let mut top_level = top_level;
    all.extend(top_level.iter_mut());
    for instruction in all
        .into_iter()
        .flat_map(|function| &mut function.blocks)
        .flat_map(|block| &mut block.instructions)
    {
        let Instruction::Assign {
            value:
                Rvalue::Call {
                    callee: CallTarget::Name(name),
                    args,
                    ..
                },
            ..
        } = instruction
        else {
            continue;
        };
        if name != NAME {
            continue;
        }
        let Operand::Function { signature, .. } = &args[1].value else {
            unreachable!("a sandbox call names its function");
        };
        let types = call_types(module, signature);
        let text = serde_json::to_string(&types).expect("types are plain data");
        args[3].value = Operand::String(text);
    }
    module.functions = functions;
    module.top_level = top_level;
}

fn call_types(module: &MirModule, signature: &Type) -> CallTypes {
    let Type::Function {
        params,
        return_type,
    } = signature
    else {
        unreachable!("a function has a function type");
    };
    let mut types = CallTypes {
        params: params.iter().map(|param| param.ty.clone()).collect(),
        result: (**return_type).clone(),
        classes: Default::default(),
        enums: Default::default(),
    };
    let mut open = types.params.clone();
    open.push(types.result.clone());
    while let Some(ty) = open.pop() {
        match ty {
            Type::Tuple(elements) => open.extend(elements),
            Type::Union(union) => open.extend(union.members),
            Type::Named(name, args) => {
                open.extend(args);
                if types.classes.contains_key(&name) || types.enums.contains_key(&name) {
                    continue;
                }
                if let Some(class) = module.classes.iter().find(|class| class.name == name) {
                    let fields = class
                        .fields
                        .iter()
                        .map(|field| (field.name.clone(), field.ty.clone()))
                        .collect::<Vec<_>>();
                    open.extend(fields.iter().map(|(_, ty)| ty.clone()));
                    types.classes.insert(
                        name,
                        ClassShape {
                            type_params: class.type_params.clone(),
                            fields,
                        },
                    );
                } else if let Some(shape) = module.enums.iter().find(|shape| shape.name == name) {
                    let variants = shape
                        .variants
                        .iter()
                        .map(|variant| (variant.name.clone(), variant.payloads.clone()))
                        .collect::<Vec<_>>();
                    open.extend(variants.iter().flat_map(|(_, payloads)| payloads.clone()));
                    types.enums.insert(
                        name,
                        EnumShape {
                            type_params: shape.type_params.clone(),
                            variants,
                        },
                    );
                }
            }
            _ => {}
        }
    }
    types
}
