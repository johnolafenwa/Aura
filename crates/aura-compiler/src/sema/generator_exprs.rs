//! Generator expressions (ADR-0298).
//!
//! `(element for target in source if condition)` is a lazy iterator. The
//! checker learns what kind of source it reads only once it knows the
//! source's type, so it records the expression's position, the module is
//! rewritten into calls of the `iter.Iterator` adapters, and the module is
//! checked again, as for `for` loops over user iterators
//! (`iterator_loops.rs`). The rewrite is
//!
//! ```text
//! source'.filter(lambda target: condition).map(lambda target: element)
//! ```
//!
//! where `source'` is the source itself when it is an iterator,
//! `source.into_iter()` when it implements `IntoIterator`, a lazy
//! `iter.range_iter(...)` for a direct `range(...)` call,
//! `iter.list_iter(list(source))` for a copy of a list, set, or span, and
//! otherwise `iter.list_iter([item for item in source])`, a snapshot. The
//! filter is left out without an `if`, and the map when the element is the
//! target itself. A tuple target unpacks the item with a `match` expression.
//!
//! The direct argument of the builtin `any` or `all` becomes
//! `source'.filter(...).any(lambda target: element)`, which stops at the
//! first deciding item. Direct scalar reductions can use the comprehension
//! loop itself. Other builtin reductions collect the iterator first.

use super::{Diagnostic, Expr, ExprKind, FunctionChecker, LocalBinding, Result, Type};
use crate::ast::{
    Argument, BindingTarget, ClosureBody, ComprehensionClause, ComprehensionOutput, LambdaParam,
    MatchExprArm, ParamMode,
};
use crate::diag::{Span, GENERATED_COLUMN_STRIDE};
use aura_core::ops::ReceiverKind;
use std::collections::HashMap;

/// The diagnostic code of generator expression errors.
pub(super) const CODE: &str = "AU2232";

/// The hidden module alias the rewrite uses for the builtin `iter` module.
/// The `#` prevents user code from spelling it.
pub(super) const ITER_ALIAS: &str = "__aura_genexp_iter";

/// How a generator expression reads its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GeneratorSource {
    /// The consuming builtin can use the comprehension loop directly. With
    /// `clone`, an element that is the bare target is copied.
    Reduction { clone: bool },
    /// The consuming builtin reads a list comprehension.
    List { clone: bool },
    /// The source is an iterator and is consumed as it is.
    Iterator,
    /// The source implements `IntoIterator`.
    IntoIterator,
    /// The source is a direct `range(...)` call.
    Range,
    /// The source is a builtin list, set, or span, read through a copy
    /// `list(source)`. `copy` items need no `.clone()` to be owned.
    Copied { copy: bool },
    /// Another builtin source, read through a snapshot comprehension.
    Collection,
}

impl GeneratorSource {
    /// Whether the expression becomes a loop instead of iterator adapters.
    pub(super) fn is_eager(&self) -> bool {
        matches!(self, Self::Reduction { .. } | Self::List { .. })
    }

    /// Whether the source is a builtin range or collection.
    pub(super) fn is_builtin(&self) -> bool {
        matches!(self, Self::Range | Self::Copied { .. } | Self::Collection)
    }

    /// Whether a loop over the source must clone an item to own it.
    pub(super) fn clones_items(&self) -> bool {
        matches!(self, Self::Copied { copy: false } | Self::Collection)
    }
}

impl FunctionChecker<'_> {
    /// Checks the shape and source of a generator expression and records it
    /// for rewriting. The returned diagnostic stops this check; the module
    /// is checked again after the rewrite.
    pub(super) fn discover_generator_expression(
        &self,
        element: &Expr,
        clauses: &[ComprehensionClause],
        span: Span,
        locals: &mut HashMap<String, LocalBinding>,
    ) -> Result<Diagnostic> {
        let [clause] = clauses else {
            return Err(Diagnostic::coded_at(
                CODE,
                clauses.get(1).map_or(span, |clause| clause.span),
                "a generator expression takes one `for` clause",
            )
            .with_help(
                "write a generator function with nested loops, or an eager list comprehension",
            ));
        };
        if matches!(&clause.target, BindingTarget::Rest { .. }) {
            return Err(Diagnostic::coded_at(
                CODE,
                clause.span,
                "a generator expression target is a name or a tuple of names",
            ));
        }
        let source_ty = self.type_of_expr(&clause.iterable, locals)?;
        let kind = if self.iterator_item_type(&source_ty).is_some() {
            GeneratorSource::Iterator
        } else if is_direct_range_call(&clause.iterable, &source_ty, locals) {
            GeneratorSource::Range
        } else if self.implements_into_iterator(&source_ty) {
            GeneratorSource::IntoIterator
        } else if !locals.contains_key("list")
            && matches!(&source_ty, Type::Named(name, args)
                if matches!(name.as_str(), "list" | "set" | "Span") && args.len() == 1)
        {
            let copy = matches!(&source_ty, Type::Named(_, args) if self.is_copy_type(&args[0]));
            GeneratorSource::Copied { copy }
        } else {
            GeneratorSource::Collection
        };
        self.note_foldable(element, clause, &kind, span, locals);
        Ok(self.record_generator(span, kind))
    }

    /// Records a generator expression over a builtin source that reads only
    /// locals nothing can change. The loop that consumes it can compute its
    /// items itself (see `generator_loops.rs`).
    fn note_foldable(
        &self,
        element: &Expr,
        clause: &ComprehensionClause,
        kind: &GeneratorSource,
        span: Span,
        locals: &HashMap<String, LocalBinding>,
    ) {
        if !kind.is_builtin() || !steps_forward(&clause.iterable) {
            return;
        }
        let mut fixed = true;
        for part in [element, &clause.iterable]
            .into_iter()
            .chain(&clause.filters)
        {
            super::init::visit_expr(part, &mut |part| {
                if matches!(
                    &part.kind,
                    ExprKind::Lambda {
                        body: ClosureBody::Function { .. },
                        ..
                    }
                ) {
                    fixed = false;
                }
                if let ExprKind::Name(name) = &part.kind {
                    fixed = fixed
                        && locals.get(name).is_none_or(|binding| {
                            !binding.assignable
                                && !binding.mutable_place
                                && binding.view.is_none()
                                && binding.passing != ReceiverKind::BorrowMut
                        });
                }
            });
        }
        if fixed {
            super::iterator_loops::discover_foldable_generator(
                self.module_name,
                span,
                kind.clones_items(),
            );
        }
    }

    pub(super) fn record_generator(&self, span: Span, kind: GeneratorSource) -> Diagnostic {
        super::iterator_loops::discover_generator_expression(self.module_name, span, kind);
        Diagnostic::coded_at(
            CODE,
            span,
            "a generator expression is not available here; use a list comprehension",
        )
    }

    /// Whether `ty` is an iterator, so a builtin reduction collects it.
    pub(super) fn discover_collected_iterator_argument(
        &self,
        argument: &Expr,
        ty: &Type,
    ) -> Option<Diagnostic> {
        self.iterator_item_type(ty)?;
        super::iterator_loops::discover_collected_argument(self.module_name, argument.span);
        Some(Diagnostic::coded_at(
            "AU2002",
            argument.span,
            format!("`{ty}` is collected into a list first"),
        ))
    }
}

/// A direct reduction can bind a scalar in its caller, without creating an
/// iterator or a closure. No call in the producer can mutate the source or
/// a capture: reading a list in place then sees exactly its snapshot.
pub(super) fn scalar_reduction(
    checker: &FunctionChecker<'_>,
    argument: &Expr,
    locals: &HashMap<String, LocalBinding>,
) -> bool {
    let ExprKind::Comprehension {
        output: ComprehensionOutput::Generator(element),
        clauses,
    } = &argument.kind
    else {
        return false;
    };
    let [clause] = clauses.as_slice() else {
        return false;
    };
    let BindingTarget::Name { name: target, .. } = &clause.target else {
        return false;
    };
    if locals.contains_key(target) {
        return false;
    }
    let scalar = |ty: &Type| super::is_numeric_type(ty) || *ty == Type::named("bool");
    match &clause.iterable.kind {
        ExprKind::Name(name) if !locals.contains_key("list") => {
            let Some(Type::Named(kind, args)) = locals.get(name).map(|binding| &binding.ty) else {
                return false;
            };
            if kind != "list" || !matches!(args.as_slice(), [item] if scalar(item)) {
                return false;
            }
        }
        ExprKind::Call { callee, args }
            if matches!(&callee.kind, ExprKind::Name(name) if name == "range" && !locals.contains_key(name))
                && args.iter().all(|arg| arg.name.is_none()) =>
        {
            // range_iter takes int64 arguments. The ordinary range builtin
            // also takes narrower integer types, so keep their diagnostics.
            if !args.iter().all(|arg| match &arg.value.kind {
                ExprKind::Int(n) => *n <= i64::MAX as u128,
                ExprKind::Name(name) => locals
                    .get(name)
                    .is_some_and(|b| b.ty == Type::named("int64")),
                _ => false,
            }) {
                return false;
            }
            // Keep dynamic, zero and descending steps on RangeIter. In
            // particular a zero step must fail at the original assertion.
            match args.as_slice() {
                [_] | [_, _] => {}
                [_, _, step] if matches!(step.value.kind, ExprKind::Int(n) if n > 0 && n <= i64::MAX as u128) =>
                    {}
                _ => return false,
            }
        }
        _ => return false,
    }
    let variable = |name: &str| {
        name == target
            || locals.get(name).is_some_and(|b| {
                !b.assignable
                    && !b.mutable_place
                    && b.view.is_none()
                    && b.passing != ReceiverKind::BorrowMut
                    && scalar(&b.ty)
            })
    };
    // A call through a local can capture the source. Neither a local nor
    // the item binder may stand between the name and its declaration.
    let helper = |name: &str, arity| {
        name != target
            && !locals.contains_key(name)
            && super::BuiltinFunction::from_name(name).is_none()
            && checker.resolve_function_info(name).is_some_and(|function| {
                function.module_name == checker.module_name && scalar_helper(function, arity)
            })
    };
    let eligible = |expr: &Expr| scalar_expression(expr, &variable, &helper);
    eligible(element) && clause.filters.iter().all(eligible)
}

/// A single scalar return can neither mutate a capture nor observe a
/// change to the source list. Check the body and contracts structurally,
/// without assuming a proof marker implies purity. Keep the actual call:
/// preconditions, arithmetic and postconditions run in their usual order.
fn scalar_helper(function: &super::FunctionInfo, arity: usize) -> bool {
    let decl = &function.decl;
    let [crate::ast::Stmt::Return(ret)] = decl.body.as_slice() else {
        return false;
    };
    let scalar = |ty: &Type| super::is_numeric_type(ty) || *ty == Type::named("bool");
    let parameter = |name: &str| decl.params.iter().any(|p| p.name == name);
    let no_calls = |_: &str, _: usize| false;
    decl.params.len() == arity
        && decl
            .params
            .iter()
            .all(|p| p.mode == ParamMode::Default && !p.keyword_only && p.default.is_none())
        && decl.type_params.is_empty()
        && decl.decorators.is_empty()
        && decl.machine.is_none()
        && !decl.spec
        && !decl.lemma
        && function.signature.params.iter().all(scalar)
        && scalar(&function.signature.return_type)
        && ret
            .value
            .as_ref()
            .is_some_and(|expr| scalar_expression(expr, &parameter, &no_calls))
        && decl.contracts.iter().all(|c| {
            let name = |n: &str| {
                parameter(n) || n == "result" && c.kind == crate::ast::ContractKind::Ensures
            };
            c.olds.is_empty() && scalar_expression(&c.condition, &name, &no_calls)
        })
}

fn scalar_expression(
    expr: &Expr,
    variable: &impl Fn(&str) -> bool,
    helper: &impl Fn(&str, usize) -> bool,
) -> bool {
    let visit = |e: &Expr| scalar_expression(e, variable, helper);
    match &expr.kind {
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) => true,
        ExprKind::Name(name) => variable(name),
        ExprKind::Call { callee, args } => {
            matches!(&callee.kind, ExprKind::Name(name) if helper(name, args.len()))
                && args
                    .iter()
                    .all(|arg| arg.name.is_none() && visit(&arg.value))
        }
        ExprKind::Unary { expr, .. } | ExprKind::Group(expr) => visit(expr),
        ExprKind::Binary { left, right, .. } => visit(left) && visit(right),
        ExprKind::CompareChain { first, links } => {
            visit(first) && links.iter().all(|link| visit(&link.operand))
        }
        ExprKind::Conditional {
            then_expr,
            condition,
            else_expr,
        } => visit(condition) && visit(then_expr) && visit(else_expr),
        _ => false,
    }
}

/// Whether `source` is not a `range` with a step other than a positive
/// literal. Such a range stays lazy, because a zero step must fail in
/// `iter.range_iter`.
fn steps_forward(source: &Expr) -> bool {
    let ExprKind::Call { callee, args } = &source.kind else {
        return true;
    };
    !matches!(&callee.kind, ExprKind::Name(name) if name == "range")
        || match args.as_slice() {
            [_, _, step] => {
                matches!(step.value.kind, ExprKind::Int(n) if n > 0 && n <= i64::MAX as u128)
            }
            _ => true,
        }
}

/// Records that a builtin reads `argument`, a generator expression or a name
/// that may hold one, at once.
pub(super) fn note_eager(module: &str, argument: &Expr, form: super::iterator_loops::EagerForm) {
    match &argument.kind {
        ExprKind::Comprehension {
            output: ComprehensionOutput::Generator(_),
            clauses,
        } if clauses.iter().all(|clause| steps_forward(&clause.iterable)) => {}
        ExprKind::Name(_) => {}
        _ => return,
    }
    super::iterator_loops::discover_eager_generator(module, argument, form);
}

/// Records that the direct generator expression argument of the builtin
/// `any` or `all` folds into the iterator's own short-circuiting method.
pub(super) fn note_lazy_reducer(module: &str, argument: &Expr, reducer: &str) {
    if matches!(
        &argument.kind,
        ExprKind::Comprehension {
            output: ComprehensionOutput::Generator(_),
            ..
        }
    ) {
        super::iterator_loops::discover_lazy_reducer(module, argument.span, reducer);
    }
}

fn is_direct_range_call(source: &Expr, ty: &Type, locals: &HashMap<String, LocalBinding>) -> bool {
    let ExprKind::Call { callee, args } = &source.kind else {
        return false;
    };
    matches!(&callee.kind, ExprKind::Name(name) if name == "range" && !locals.contains_key(name))
        && matches!(ty, Type::Named(name, args) if name == "Range" && args.is_empty())
        && (1..=3).contains(&args.len())
        && args.iter().all(|arg| arg.name.is_none())
}

/// Builds generated nodes with spans of their own: the written position
/// plus a multiple of the generated-column stride.
pub(super) struct Spans {
    base: Span,
    next: usize,
}

impl Spans {
    pub(super) fn new(base: Span) -> Self {
        Self { base, next: 0 }
    }

    /// Leaves out the next `count` positions, which another rewrite of the
    /// same place uses.
    pub(super) fn skip(&mut self, count: usize) {
        self.next += count;
    }

    pub(super) fn fresh(&mut self) -> Span {
        self.next += 1;
        Span::new(
            self.base.line,
            self.base.column + (200 + self.next) * GENERATED_COLUMN_STRIDE,
        )
    }
}

fn expr(kind: ExprKind, span: Span) -> Expr {
    Expr { kind, span }
}

fn name_expr(name: &str, span: Span) -> Expr {
    expr(ExprKind::Name(name.to_string()), span)
}

fn call(callee: Expr, args: Vec<Expr>, span: Span) -> Expr {
    expr(
        ExprKind::Call {
            callee: Box::new(callee),
            args: args
                .into_iter()
                .map(|value| Argument {
                    name: None,
                    span: value.span,
                    value,
                })
                .collect(),
        },
        span,
    )
}

fn method(receiver: Expr, name: &str, args: Vec<Expr>, spans: &mut Spans, span: Span) -> Expr {
    let member_span = spans.fresh();
    call(
        expr(
            ExprKind::Member {
                object: Box::new(receiver),
                field: name.to_string(),
            },
            member_span,
        ),
        args,
        span,
    )
}

/// `lambda target: body`, unpacking a tuple target in an indented body.
fn lambda(target: &BindingTarget, body: Expr, spans: &mut Spans) -> Expr {
    let span = spans.fresh();
    match target {
        BindingTarget::Name {
            name,
            span: name_span,
        } => expr(
            ExprKind::Lambda {
                captures: None,
                params: vec![LambdaParam {
                    name: name.clone(),
                    mode: ParamMode::Default,
                    keyword_only: false,
                    ty: None,
                    span: *name_span,
                }],
                return_type: None,
                body: ClosureBody::Expression(Box::new(body)),
            },
            span,
        ),
        _ => {
            let item = format!("__aura_item_{}_{}", span.line, span.column);
            let item_span = spans.fresh();
            let scrutinee = name_expr(&item, spans.fresh());
            let arm_span = spans.fresh();
            let match_span = spans.fresh();
            let unpack = expr(
                ExprKind::Match {
                    scrutinee: Box::new(scrutinee),
                    capability: ReceiverKind::Borrow,
                    arms: vec![MatchExprArm {
                        pattern: super::iterator_loops::target_pattern(target.clone()),
                        guard: None,
                        value: body,
                        span: arm_span,
                    }],
                },
                match_span,
            );
            expr(
                ExprKind::Lambda {
                    captures: None,
                    params: vec![LambdaParam {
                        name: item,
                        mode: ParamMode::Default,
                        keyword_only: false,
                        ty: None,
                        span: item_span,
                    }],
                    return_type: None,
                    body: ClosureBody::Expression(Box::new(unpack)),
                },
                span,
            )
        }
    }
}

/// `iter.list_iter(values)`: a lazy iterator over an owned list.
fn list_iter(values: Expr, spans: &mut Spans) -> Expr {
    let alias = name_expr(ITER_ALIAS, spans.fresh());
    let member_span = spans.fresh();
    let call_span = spans.fresh();
    call(
        expr(
            ExprKind::Member {
                object: Box::new(alias),
                field: "list_iter".to_string(),
            },
            member_span,
        ),
        vec![values],
        call_span,
    )
}

/// The filters of one clause joined with `and`.
pub(super) fn joined_filters(filters: Vec<Expr>) -> Option<Expr> {
    filters.into_iter().reduce(|left, right| {
        let span = left.span;
        expr(
            ExprKind::Binary {
                op: crate::ast::BinaryOp::And,
                left: Box::new(left),
                right: Box::new(right),
            },
            span,
        )
    })
}

/// `element` for a loop that reads the source in place. The bare target
/// lends the item, so with `clone` it is copied.
pub(super) fn owned_element(
    element: Expr,
    target: &BindingTarget,
    clone: bool,
    spans: &mut Spans,
) -> Expr {
    match (&element.kind, target) {
        (ExprKind::Name(name), BindingTarget::Name { name: target, .. })
            if clone && name == target =>
        {
            let call_span = spans.fresh();
            method(element, "clone", Vec::new(), spans, call_span)
        }
        _ => element,
    }
}

/// The adapter calls a recorded generator expression stands for.
/// `reducer` is `any` or `all` for the direct argument of that builtin.
pub(super) fn lower_generator_expression(
    element: Expr,
    clause: ComprehensionClause,
    source: &GeneratorSource,
    reducer: Option<&str>,
    span: Span,
) -> Expr {
    let mut spans = Spans::new(span);
    let iterable = clause.iterable;
    let iterable_span = iterable.span;
    let mut chain = match source {
        GeneratorSource::Reduction { clone } | GeneratorSource::List { clone } => {
            let element = owned_element(element, &clause.target, *clone, &mut spans);
            // Only this rewrite reaches legal generator sites. The following
            // check runs the regular comprehension and builtin rules.
            return expr(
                ExprKind::Comprehension {
                    output: ComprehensionOutput::List(Box::new(element)),
                    clauses: vec![ComprehensionClause {
                        direct_reduction: matches!(source, GeneratorSource::Reduction { .. }),
                        iterable,
                        ..clause
                    }],
                },
                span,
            );
        }
        GeneratorSource::Iterator => iterable,
        GeneratorSource::IntoIterator => {
            let call_span = spans.fresh();
            method(iterable, "into_iter", Vec::new(), &mut spans, call_span)
        }
        GeneratorSource::Range => {
            let ExprKind::Call { args, .. } = iterable.kind else {
                unreachable!("a range source is a call");
            };
            let mut values = args.into_iter().map(|arg| arg.value).collect::<Vec<_>>();
            if values.len() == 1 {
                values.insert(0, expr(ExprKind::Int(0), spans.fresh()));
            }
            if values.len() == 2 {
                values.push(expr(ExprKind::Int(1), spans.fresh()));
            }
            let alias = name_expr(ITER_ALIAS, spans.fresh());
            let member_span = spans.fresh();
            call(
                expr(
                    ExprKind::Member {
                        object: Box::new(alias),
                        field: "range_iter".to_string(),
                    },
                    member_span,
                ),
                values,
                iterable_span,
            )
        }
        GeneratorSource::Copied { .. } => {
            let list_span = spans.fresh();
            let copy_span = spans.fresh();
            let copy = call(name_expr("list", list_span), vec![iterable], copy_span);
            list_iter(copy, &mut spans)
        }
        GeneratorSource::Collection => {
            let item = format!("__aura_item_{}_{}", span.line, span.column);
            let item_span = spans.fresh();
            let snapshot_span = spans.fresh();
            let snapshot = expr(
                ExprKind::Comprehension {
                    output: ComprehensionOutput::List(Box::new(name_expr(&item, item_span))),
                    clauses: vec![ComprehensionClause {
                        direct_reduction: false,
                        target: BindingTarget::Name {
                            name: item.clone(),
                            span: spans.fresh(),
                        },
                        iterable,
                        filters: Vec::new(),
                        span: spans.fresh(),
                        triggers: Vec::new(),
                    }],
                },
                snapshot_span,
            );
            list_iter(snapshot, &mut spans)
        }
    };
    if let Some(condition) = joined_filters(clause.filters) {
        let keep = lambda(&clause.target, condition, &mut spans);
        let call_span = spans.fresh();
        chain = method(chain, "filter", vec![keep], &mut spans, call_span);
    }
    if let Some(reducer) = reducer {
        let test = lambda(&clause.target, element, &mut spans);
        return method(chain, reducer, vec![test], &mut spans, span);
    }
    let identity = matches!(
        (&element.kind, &clause.target),
        (ExprKind::Name(element), BindingTarget::Name { name, .. }) if element == name
    );
    if identity {
        // The outermost node carries the expression's own span, so a
        // reduction that collects it finds it.
        chain.span = span;
        return chain;
    }
    let f = lambda(&clause.target, element, &mut spans);
    method(chain, "map", vec![f], &mut spans, span)
}
