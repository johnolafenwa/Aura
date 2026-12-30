//! `sandbox.run`, which runs a function in a process of its own (ADR-0315).
//!
//! The checker and the lowering read `sandbox.run(limits, function,
//! arguments...)` as two calls they already know how to type, as they do for
//! `control.recover`:
//!
//! ```text
//! sandbox.__aura_sandboxed(limits, sandbox.<raw>(function, arguments...))
//! ```
//!
//! The raw call is checked as `TaskGroup.start` is and has the type
//! `Result[T, str]`. `__aura_sandboxed`, an ordinary generic function in the
//! Aura-source part of `sandbox`, takes the `Limits` and gives the call its
//! type, `Result[T, sandbox.Error]`. Neither call is ever lowered: the
//! lowering emits one host call, and the runtime builds the result.

use std::collections::{BTreeSet, HashMap};

use super::properties::{copy_class_info_from_modules, copy_enum_info_from_modules};
use super::{substitute_type, FunctionChecker, LocalBinding, Type};
use crate::ast::{Argument, Expr, ExprKind, CLASS_INVARIANT_METHOD};
use crate::call::{bind_call_arguments, callable_params_from_decl, CallConvention};
use crate::diag::{Diagnostic, Result, Span};

/// The builtin module that holds `run`.
pub(crate) const MODULE: &str = "sandbox";
/// The member a program calls.
pub(crate) const RUN: &str = "run";
pub(crate) const SIGNATURE: &str =
    "run(limits: sandbox.Limits, function, arguments...) -> Result[T, sandbox.Error]";
pub(crate) const SUMMARY: &str =
    "Runs the function in a process of its own that can use only what the limits allow.";
/// The operation `run` is rewritten to. No program can write the name.
pub(crate) const RUN_RAW: &str = "run:raw";
/// The function that gives the operation its type.
pub(crate) const SANDBOXED: &str = "__aura_sandboxed";

/// The type of the raw call for a function that returns `child_return`.
pub(crate) fn raw_result_type(child_return: Type) -> Type {
    Type::Named("Result".to_string(), vec![child_return, Type::named("str")])
}

/// A type that grows as it nests, such as a `Grow[T]` that holds a
/// `Grow[list[T]]`, has no end to walk to.
const MOST_TYPES: usize = 1_000;

const PLAIN_DATA_HELP: &str =
    "pass data the function can copy: numbers, text, `None`, tuples, collections, and classes and \
     enums made of them";

/// Names the call a program wrote in an error about the function that gives
/// it a type.
pub(crate) fn name_the_call(mut error: Diagnostic) -> Diagnostic {
    let inner = format!("function `{SANDBOXED}`");
    error.message = error.message.replace(&inner, "`sandbox.run`");
    error
}

/// The function is checked as a task's function is; this puts an error of
/// that check in terms of the sandbox.
fn say_sandbox_for_task(mut error: Diagnostic) -> Diagnostic {
    if error.code == "AU3008" {
        error.message = error
            .message
            .replace("a task boundary", "into or out of a sandbox")
            .replace("task ", "");
        for note in &mut error.secondary_spans {
            note.label = note.label.replace("task ", "");
        }
        error.help = vec![PLAIN_DATA_HELP.to_string()];
    }
    error
}

/// Rewrites `module.run(limits, args...)`, where `module` names the
/// `sandbox` module. Every new node carries the span of the call.
pub(crate) fn desugar_run_call(module: &Expr, args: &[Argument], span: Span) -> Expr {
    let call = |field: &str, args: Vec<Argument>| Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr {
                kind: ExprKind::Member {
                    object: Box::new(module.clone()),
                    field: field.to_string(),
                },
                span,
            }),
            args,
        },
        span,
    };
    let (limits, target) = args.split_at(args.len().min(1));
    let mut outer = limits.to_vec();
    outer.push(Argument {
        name: None,
        value: call(RUN_RAW, target.to_vec()),
        span,
    });
    call(SANDBOXED, outer)
}

/// The builtin types whose values cross by copying what they hold.
fn is_plain_builtin(name: &str) -> bool {
    crate::integer::IntegerKind::from_runtime_type_name(name).is_some()
        || matches!(
            name,
            "float32" | "float64" | "bool" | "str" | "Duration" | "list" | "set" | "dict" | "Array"
        )
}

impl FunctionChecker<'_> {
    /// Checks the shape of a `sandbox.run` call before it is rewritten.
    pub(super) fn check_sandbox_call(&self, args: &[Argument], span: Span) -> Result<()> {
        if args.len() < 2 {
            return Err(Diagnostic::coded_at(
                "AU2004",
                span,
                "`sandbox.run` expects limits and a function, followed by the function's arguments",
            )
            .with_help("write `sandbox.run(sandbox.Limits(), function, argument)`"));
        }
        for (argument, what) in args.iter().zip(["limits", "function it runs"]) {
            if argument.name.is_some() {
                return Err(Diagnostic::coded_at(
                    "AU2004",
                    argument.span,
                    format!("`sandbox.run` takes the {what} by position"),
                ));
            }
        }
        Ok(())
    }

    /// The type of the raw call, with every value it carries checked.
    pub(super) fn type_check_sandbox_target(
        &self,
        args: &[Argument],
        span: Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Type> {
        let named = self.resolve_spawn_callable(&args[0].value).is_ok();
        let call = self
            .type_check_task_call(args, 0, span, locals)
            .map_err(say_sandbox_for_task)?;
        if !named {
            return Err(Diagnostic::coded_at(
                "AU3008",
                args[0].span,
                "`sandbox.run` runs a function by its name, not a closure or a stored function",
            )
            .with_help(
                "a sandbox starts the program again and has none of this function's variables; \
                 write a top-level `def` and pass what it needs as arguments",
            ));
        }
        let callable = self.resolve_spawn_callable(&args[0].value)?;
        let given = args.len() - 1;
        if given != callable.decl.params.len() {
            return Err(Diagnostic::coded_at(
                "AU2004",
                span,
                format!(
                    "`sandbox.run` needs every argument of the function, and {given} of {} are given",
                    callable.decl.params.len()
                ),
            )
            .with_help("give the arguments that have a default as well"));
        }
        let given = bind_call_arguments(
            &callable.display_name,
            &callable_params_from_decl(&callable.decl.params),
            &args[1..],
            span,
            CallConvention::PositionalOrNamed,
        )?;
        for (ty, argument) in call.params.iter().zip(given) {
            let span = argument.map_or(span, |argument| argument.span);
            self.require_sandbox_value(ty, "an argument", false, span)?;
        }
        self.require_sandbox_value(&call.return_type, "the result", true, args[0].span)?;
        Ok(call.return_type)
    }

    fn require_sandbox_value(&self, ty: &Type, what: &str, result: bool, span: Span) -> Result<()> {
        let mut seen = BTreeSet::new();
        let Some(mut reason) = self.sandbox_failure(ty, result, &mut seen) else {
            return Ok(());
        };
        if seen.len() > MOST_TYPES {
            reason = "the types it holds have no end".to_string();
        }
        Err(Diagnostic::coded_at(
            "AU3008",
            span,
            format!("{what} of type `{ty}` cannot cross into or out of a sandbox because {reason}"),
        )
        .with_help(PLAIN_DATA_HELP))
    }

    /// Why a value of `ty` cannot be copied between processes. A result is
    /// held to more: the process it comes from may lie, so its type must not
    /// promise what the copy does not check.
    fn sandbox_failure(
        &self,
        ty: &Type,
        result: bool,
        seen: &mut BTreeSet<String>,
    ) -> Option<String> {
        if ty.is_trait_object() {
            return Some(format!(
                "`{ty}` is a trait object, which hides what it holds"
            ));
        }
        let (name, args) = match ty {
            Type::Unit => return None,
            Type::Tuple(elements) => {
                return elements
                    .iter()
                    .find_map(|element| self.sandbox_failure(element, result, seen))
            }
            Type::Union(union) => {
                return union
                    .members
                    .iter()
                    .find_map(|member| self.sandbox_failure(member, result, seen))
            }
            Type::Named(name, args) => (name, args),
            Type::TypeParam(name) => {
                return Some(format!("`{name}` can stand for any type"));
            }
            _ => return Some(format!("`{ty}` is not plain data")),
        };
        if is_plain_builtin(name) {
            return args
                .iter()
                .find_map(|arg| self.sandbox_failure(arg, result, seen));
        }
        if !seen.insert(ty.to_string()) {
            return None;
        }
        if seen.len() > MOST_TYPES {
            return Some(String::new());
        }
        if let Some(class) = self.classes.get(name).or_else(|| {
            copy_class_info_from_modules(name, self.imported_modules, self.module_registry)
        }) {
            if class.is_builtin {
                return Some(format!("`{ty}` is held by the process that made it"));
            }
            if class.methods.contains_key(super::DROP_HOOK) {
                return Some(format!(
                    "`{ty}` has a `{}`, so it stands for something only one process holds",
                    super::DROP_HOOK
                ));
            }
            // The library's own classes keep what their private fields mean.
            if class.is_builtin_source && class.decl.fields.iter().any(|field| !field.public) {
                return Some(format!("`{ty}` has private fields"));
            }
            if result && class.methods.contains_key(CLASS_INVARIANT_METHOD) {
                return Some(format!(
                    "`{ty}` has an `invariant`, which a value made by another process may not keep"
                ));
            }
            let types = class
                .decl
                .type_params
                .iter()
                .cloned()
                .zip(args.iter().cloned());
            let types = types.collect::<HashMap<_, _>>();
            return class.decl.fields.iter().find_map(|field| {
                let ty = substitute_type(&class.fields.get(&field.name)?.ty, &types);
                self.sandbox_failure(&ty, result, seen)
                    .map(|reason| format!("field `{}` of `{name}`: {reason}", field.name))
            });
        }
        if let Some(info) = self.enums.get(name).or_else(|| {
            copy_enum_info_from_modules(name, self.imported_modules, self.module_registry)
        }) {
            let types = info
                .decl
                .type_params
                .iter()
                .cloned()
                .zip(args.iter().cloned());
            let types = types.collect::<HashMap<_, _>>();
            return info.variants.iter().find_map(|(variant, payloads)| {
                payloads.payloads.iter().find_map(|payload| {
                    let ty = substitute_type(&payload.ty, &types);
                    self.sandbox_failure(&ty, result, seen)
                        .map(|reason| format!("variant `{variant}` of `{name}`: {reason}"))
                })
            });
        }
        Some(format!("`{ty}` is not plain data"))
    }
}
