//! Immutable tensor metadata (ADR-0268 and ADR-0269). A dtype names the
//! tensor's type argument. A device is a value, copied by a constructor
//! or a transfer, and preserved by arithmetic and changes of shape.

use super::exec::{Exec, Goal, IntTy, Val};
use crate::sema::Type;

const DEVICE: &str = "tensor.Device";
const TENSOR: &str = "tensor.Tensor";

fn device(kind: String) -> Val {
    Val::Record(
        DEVICE.into(),
        vec![("kind".into(), Val::Int(kind, IntTy::INT64))],
    )
}

fn kind(value: &Val) -> Option<&str> {
    let Val::Record(class, fields) = value else {
        return None;
    };
    match (class.as_str(), fields.as_slice()) {
        (DEVICE, [(_, Val::Int(kind, _))]) => Some(kind),
        _ => None,
    }
}

/// Metadata reads in a contract and calls in a function use the same model.
pub(super) fn read(receiver: &Val, member: &str) -> Option<Val> {
    let Val::Record(class, fields) = receiver else {
        return None;
    };
    match (class.as_str(), member) {
        (TENSOR, "device" | "dtype") => fields
            .iter()
            .find(|(name, _)| name == member)
            .map(|(_, value)| value.clone()),
        (DEVICE, "name") => {
            let k = kind(receiver)?;
            Some(Val::Str(format!(
                r#"(ite (= {k} 1) "metal" (ite (= {k} 2) "cuda" "cpu"))"#
            )))
        }
        (DEVICE, "is_gpu") => Some(Val::Bool(format!("(not (= {} 0))", kind(receiver)?))),
        _ => None,
    }
}

/// Append the two metadata fields after the tensor's shape-bearing node.
/// Merges and contract substitution then treat them like other fields.
pub(super) fn attach(value: &mut Val, ty: &Type, device: Val) {
    let Val::Record(class, fields) = value else {
        return;
    };
    if class != TENSOR {
        return;
    }
    let dtype = crate::sema::tensor_dtype(ty)
        .map(|name| Val::Str(format!("\"{name}\"")))
        .unwrap_or(Val::Opaque);
    fields.push(("dtype".into(), dtype));
    fields.push(("device".into(), device));
}

impl Exec<'_> {
    pub(super) fn fresh_device(&mut self, hint: &str) -> Val {
        let kind = self.fresh_const("Int", &format!("{hint}_device"));
        self.fact(format!("(<= 0 {kind} 2)"));
        device(kind)
    }

    /// Availability is unknown. Only the payload of a successful probe
    /// identifies a GPU.
    pub(super) fn device_call(&mut self, member: &str, ty: Option<&Type>) -> Option<Val> {
        match member {
            "cpu" => Some(device("0".into())),
            "default" => {
                Some(self.unmodeled("the default device", |exec| exec.fresh_device("default")))
            }
            "metal" | "cuda" => {
                let ty = ty?;
                let mut value = self.unmodeled("GPU availability", |exec| exec.fresh(ty, member));
                let Val::Union(_, arms) = &mut value else {
                    return None;
                };
                let arm = arms.iter_mut().find(|v| kind(v).is_some())?;
                *arm = device(if member == "metal" { "1" } else { "2" }.into());
                Some(value)
            }
            _ => None,
        }
    }

    /// Numeric tensor casts use the Array cast kernels. Integer narrowing,
    /// float-to-integer and inexact integer-to-float conversions can fail
    /// on an individual element, which the shape model does not see.
    pub(super) fn check_tensor_cast(&mut self, pc: &str, source: Option<&str>, target: &str) {
        let goal = match (source, target) {
            (Some("bool"), _) => Goal::Holds("false".into()),
            (Some(from), to) if from == to => return,
            (Some("int32"), "int64" | "float64")
            | (
                Some("float16" | "bfloat16" | "float32" | "float64"),
                "float16" | "bfloat16" | "float32" | "float64",
            ) => return,
            _ => Goal::Unsupported("the individual tensor elements are not modeled".into()),
        };
        self.oblige_library(
            self.span,
            &format!("the tensor elements can be converted to `{target}`"),
            pc,
            goal,
        );
    }

    /// The scalar operand is converted by host_tensor_scalar_like.
    pub(super) fn check_tensor_scalar(&mut self, pc: &str, ty: &Type, scalar: &Val) {
        let goal = match (crate::sema::tensor_dtype(ty), scalar) {
            (Some("int32"), Val::Int(value, _)) => {
                Goal::Holds(IntTy(aura_core::integer::IntegerKind::Int32).contains(value))
            }
            (Some("int32" | "int64"), Val::Float(..)) | (Some("bool"), _) => {
                Goal::Holds("false".into())
            }
            _ => return,
        };
        self.oblige_library(self.span, "the scalar fits the tensor dtype", pc, goal);
    }

    pub(super) fn check_devices(&mut self, pc: &str, member: &str, left: &Val, right: &Val) {
        let goal = match (kind(left), kind(right)) {
            (Some(a), Some(b)) => Goal::Holds(format!("(= {a} {b})")),
            _ => Goal::Unsupported("the tensor devices are not modeled".into()),
        };
        self.oblige_library(
            self.span,
            &format!("the operands of `{member}` share a device"),
            pc,
            goal,
        );
    }

    pub(super) fn check_dtype_device(&mut self, pc: &str, ty: &Type, device: &Val) {
        if crate::sema::tensor_dtype(ty) == Some("float64") {
            let goal = match kind(device) {
                Some(k) => Goal::Holds(format!("(not (= {k} 1))")),
                None => Goal::Unsupported("the tensor device is not modeled".into()),
            };
            self.oblige_library(
                self.span,
                "a `float64` tensor uses a CPU or CUDA device",
                pc,
                goal,
            );
        }
    }
}
