//! Loops over chains of lazy adapters (ADR-0405).
//!
//! ```text
//! for v in source.map(f).filter(keep).take(n):
//!     body
//! ```
//!
//! builds one adapter object per call, and each item passes through every
//! adapter's `next` in a boxed `Step`. The loop here owns only the innermost
//! iterator and the adapters' counters, and runs the adapters' steps itself:
//!
//! ```text
//! mut <iterator> = source
//! mut <left> = n
//! while true:
//!     if <left> <= 0:
//!         break
//!     <step> = <iterator>.__aura_advance()
//!     if <step> is not None:
//!         <item> = f(<step>)
//!         if not keep(<item>):
//!             continue
//!         <left> -= 1
//!         v = <item>
//!         body
//!     else:
//!         break
//! ```
//!
//! The source and the arguments are evaluated once, in their written order,
//! before the first item, as the adapter calls do. A lambda whose captures
//! nothing can change, over items that are copied, is written in place of
//! its call.
//!
//! The checker makes the plan, because only it knows that each call is an
//! adapter of `iter.Iterator` (see [`FunctionChecker::pipeline_of`]).

use super::generator_exprs::Spans;
use super::iterator_fast::{ADVANCE, FRAME_NEW_PREFIX, TAKE};
use super::iterator_loops::{ITERATOR_NEXT, ITER_MODULE};
use super::{FunctionChecker, LocalBinding, Type};
use crate::ast::{
    Argument, AssignStmt, AssignTarget, BinaryOp, BindingPattern, BindingTarget, BreakStmt,
    ClosureBody, ContinueStmt, Expr, ExprKind, ExprStmt, IfBranch, IfStmt, MatchArm, MatchStmt,
    ParamMode, Pattern, Stmt, TypeRef, TypeRefKind, UnaryOp, VariantPattern,
};
use crate::diag::Span;
use aura_core::ops::ReceiverKind;
use std::collections::HashMap;

/// How a loop asks an iterator for its next item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Protocol {
    /// `next()`, a `Step[T]`.
    Step,
    /// `__aura_advance()`, `T | None`.
    Advance,
    /// `__aura_advance()`, whether there is an item, and `__aura_take()`.
    Pair,
}

/// How a stage applies its function to an item.
#[derive(Clone, Debug)]
pub(super) enum Apply {
    /// The argument is a lambda written in place of the call.
    Inline,
    /// The argument names a function of a module, called directly.
    Direct,
    /// The argument is evaluated once and called through a local. A lambda
    /// there has no call to give its parameters types, so these are written.
    Held(Vec<TypeRef>),
}

#[derive(Clone, Debug)]
pub(super) enum Stage {
    Map(Apply),
    Filter(Apply),
    TakeWhile(Apply),
    SkipWhile(Apply),
    Take,
    Skip,
    Enumerate,
}

impl Stage {
    /// Whether the stage can drop an item and ask for another.
    fn retries(&self) -> bool {
        matches!(self, Self::Filter(_) | Self::SkipWhile(_) | Self::Skip)
    }
}

/// How a loop reads one iterator operand.
#[derive(Clone, Debug)]
pub(super) struct Pipeline {
    /// The adapter calls around the innermost iterator, innermost first.
    stages: Vec<Stage>,
    protocol: Protocol,
    /// The frame builder that takes the place of the generator the
    /// innermost iterator calls.
    builder: Option<Builder>,
}

/// What builds the frame of a generator.
#[derive(Clone, Debug)]
enum Builder {
    /// A function, by its name in this module.
    Function(String),
    /// A method of the object whose method the program calls.
    Method(String),
}

impl Pipeline {
    /// The plan of a loop that calls `next()` on the operand as written.
    pub(super) fn plain() -> Self {
        Self {
            stages: Vec::new(),
            protocol: Protocol::Step,
            builder: None,
        }
    }

    /// Whether the loop is better than one that calls `next()`.
    pub(super) fn is_fast(&self) -> bool {
        !self.stages.is_empty() || self.protocol != Protocol::Step
    }

    /// How the operand gives its next item without a `Step`, when it is an
    /// iterator the program can ask for one.
    pub(super) fn direct(&self) -> Option<Protocol> {
        (self.is_place() && self.protocol != Protocol::Step).then_some(self.protocol)
    }

    /// Whether the operand is an iterator the loop reads as it is.
    pub(super) fn is_place(&self) -> bool {
        self.stages.is_empty() && self.builder.is_none()
    }

    /// Whether dropping an item runs the operand again, which a loop over
    /// several operands can only do for the first one.
    pub(super) fn retries(&self) -> bool {
        self.stages.iter().any(|stage| stage.retries())
    }
}

/// The adapter method a chained call names, its receiver and its argument.
fn adapter_call(expr: &Expr) -> Option<(&str, &Expr, Option<&Expr>)> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    let ExprKind::Member { object, field } = &callee.kind else {
        return None;
    };
    match args.as_slice() {
        [] => Some((field, object, None)),
        [arg] if arg.name.is_none() => Some((field, object, Some(&arg.value))),
        _ => None,
    }
}

impl FunctionChecker<'_> {
    /// How a loop over `source`, of type `ty`, can read it.
    pub(super) fn pipeline_of(
        &self,
        source: &Expr,
        ty: &Type,
        locals: &HashMap<String, LocalBinding>,
    ) -> Pipeline {
        let mut stages = Vec::new();
        let mut source = source;
        let mut ty = ty;
        while let Some((stage, inner, inner_ty)) = self.adapter_stage(source, ty, locals) {
            stages.push(stage);
            source = inner;
            ty = inner_ty;
        }
        stages.reverse();
        let has = |class: &str, method: &str| {
            self.resolve_class_info(class)
                .is_some_and(|info| info.methods.contains_key(method))
        };
        let protocol = |class: &str, args: &[Type]| {
            if has(class, TAKE) {
                Protocol::Pair
            } else if args.is_empty() && has(class, ADVANCE) {
                Protocol::Advance
            } else {
                Protocol::Step
            }
        };
        if let Some((builder, class)) = self.frame_builder(source, locals) {
            return Pipeline {
                stages,
                protocol: protocol(&class, &[]),
                builder: Some(builder),
            };
        }
        let protocol = match ty {
            Type::Named(class, args) => protocol(class, args),
            _ => Protocol::Step,
        };
        Pipeline {
            stages,
            protocol,
            builder: None,
        }
    }

    /// The builder of the frame that can take the place of the generator the
    /// call `source` returns, and the frame's class.
    fn frame_builder(
        &self,
        source: &Expr,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<(Builder, String)> {
        let ExprKind::Call { callee, .. } = &source.kind else {
            return None;
        };
        let class_of = |result: &Type| match result {
            Type::Named(class, _) => Some(class.clone()),
            _ => None,
        };
        // The function's module and its name there.
        let (module, function) = match &callee.kind {
            ExprKind::Name(name) if !locals.contains_key(name) => {
                let builder = format!("{FRAME_NEW_PREFIX}{name}");
                if let Some(info) = self.functions.get(&builder) {
                    let class = class_of(&info.signature.return_type)?;
                    return Some((Builder::Function(builder), class));
                }
                let info = self.functions.get(name)?;
                if info.module_name == self.module_name {
                    return None;
                }
                (info.module_name.clone(), info.decl.name.clone())
            }
            ExprKind::Member { object, field } => match self.place_type(object, locals) {
                Some(Type::Named(class, _)) => {
                    let builder = format!("{FRAME_NEW_PREFIX}{field}");
                    let info = self.resolve_class_info(&class)?.methods.get(&builder)?;
                    let class = class_of(&info.signature.return_type)?;
                    return Some((Builder::Method(builder), class));
                }
                Some(Type::Module(_)) | None => self.qualified_module_item(callee)?,
                Some(_) => return None,
            },
            _ => return None,
        };
        let namespace = self.module_namespace(&module)?;
        let builder = namespace
            .all_functions
            .get(&format!("{FRAME_NEW_PREFIX}{function}"))?;
        let class = class_of(&builder.signature.return_type)?;
        // The space keeps the name apart from any the program can write.
        let name = format!("{FRAME_NEW_PREFIX}{function} {module}");
        self.bind_builder(&name, builder);
        Some((Builder::Function(name), class))
    }

    /// The type of a local, or of a field reached through one.
    fn place_type(&self, expr: &Expr, locals: &HashMap<String, LocalBinding>) -> Option<Type> {
        match &expr.kind {
            ExprKind::Name(name) => locals.get(name).map(|local| local.ty.clone()),
            ExprKind::Member { object, field } => {
                let Type::Named(class, args) = self.place_type(object, locals)? else {
                    return None;
                };
                if !args.is_empty() {
                    return None;
                }
                let info = self.resolve_class_info(&class)?;
                info.fields.get(field).map(|field| field.ty.clone())
            }
            _ => None,
        }
    }

    /// The stage `source` adds when it calls an adapter of `iter.Iterator`,
    /// with the iterator it reads and that iterator's type.
    pub(super) fn adapter_stage<'e, 't>(
        &self,
        source: &'e Expr,
        ty: &'t Type,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<(Stage, &'e Expr, &'t Type)> {
        let (method, inner, arg) = adapter_call(source)?;
        let Type::Named(class, args) = ty else {
            return None;
        };
        let adapter = class.strip_prefix(ITER_MODULE)?.strip_prefix('.')?;
        let inner_ty = args.last()?;
        // The class behind a type parameter may declare the method too, but
        // it cannot return an adapter that reads anything else, because only
        // `iter.Iterator` makes them.
        if matches!(inner_ty, Type::Named(..)) && !self.keeps_default(inner_ty, method) {
            return None;
        }
        let item = self.iterator_item_type(inner_ty)?;
        let apply = || arg.and_then(|arg| self.apply_of(arg, &[&item], locals));
        let stage = match (method, adapter) {
            ("map", "MapIter") => Stage::Map(apply()?),
            ("filter", "FilterIter") => Stage::Filter(apply()?),
            ("take_while", "TakeWhileIter") => Stage::TakeWhile(apply()?),
            ("skip_while", "SkipWhileIter") => Stage::SkipWhile(apply()?),
            ("take", "TakeIter") => arg.map(|_| Stage::Take)?,
            ("skip", "SkipIter") => arg.map(|_| Stage::Skip)?,
            ("enumerated", "EnumerateIter") if arg.is_none() => Stage::Enumerate,
            _ => return None,
        };
        Some((stage, inner, inner_ty))
    }

    /// How a loop calls `function` with arguments of the types `items`.
    /// `None` when it would need a type this module cannot write.
    pub(super) fn apply_of(
        &self,
        function: &Expr,
        items: &[&Type],
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<Apply> {
        match &function.kind {
            ExprKind::Name(name)
                if !locals.contains_key(name)
                    && self
                        .resolve_function_info(name)
                        .is_some_and(|info| info.decl.type_params.is_empty()) =>
            {
                Some(Apply::Direct)
            }
            ExprKind::Lambda {
                captures,
                params,
                return_type,
                body,
            } if params.iter().all(|param| param.ty.is_none()) => {
                let inline = captures.is_none()
                    && return_type.is_none()
                    && params.len() == items.len()
                    && params
                        .iter()
                        .all(|param| param.mode == ParamMode::Default && !param.keyword_only)
                    && items.iter().all(|item| self.is_copy_type(item));
                if let (true, ClosureBody::Expression(body)) = (inline, body) {
                    let mut stays = true;
                    super::init::visit_expr(body, &mut |part| match &part.kind {
                        // Both would act on the function that holds the loop.
                        ExprKind::Try(_) | ExprKind::Lambda { .. } => stays = false,
                        ExprKind::Name(name) if !params.iter().any(|param| param.name == *name) => {
                            stays &= fixed(name, locals);
                        }
                        _ => {}
                    });
                    if stays {
                        return Some(Apply::Inline);
                    }
                }
                let types = items
                    .iter()
                    .map(|item| {
                        let key = self.written_key(item)?;
                        Some(super::iterator_fast::key_type(&key, function.span))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(Apply::Held(types))
            }
            _ => Some(Apply::Held(Vec::new())),
        }
    }
}

/// Whether nothing can change what `name` holds.
pub(super) fn fixed(name: &str, locals: &HashMap<String, LocalBinding>) -> bool {
    locals.get(name).is_none_or(|binding| {
        !binding.assignable
            && !binding.mutable_place
            && binding.view.is_none()
            && binding.passing != ReceiverKind::BorrowMut
    })
}

/// An item on its way through the stages.
enum Item {
    Name(String),
    /// A position and the item it numbers.
    Pair(String, Box<Item>),
}

/// Writes the loops over pipelines at one source position.
pub(super) struct Writer {
    span: Span,
    spans: Spans,
    names: usize,
    /// The position of the loop, which names the iterators it reads.
    loop_span: Span,
    iterators: usize,
}

/// One operand, ready to be read by the loop.
pub(super) struct Operand {
    /// The iterator to advance: a hidden local, or the borrowed place.
    receiver: Expr,
    protocol: Protocol,
    stages: Vec<Ready>,
}

impl Operand {
    /// Adds a stage after the ones the operand has.
    pub(super) fn push(&mut self, stage: Ready) {
        self.stages.push(stage);
    }
}

/// A stage whose argument has been evaluated.
pub(super) enum Ready {
    Map(Function),
    Filter(Function),
    TakeWhile(Function),
    /// The function, and the local that says whether an item was kept.
    SkipWhile(Function, String),
    /// How many items are left.
    Take(String),
    /// How many items to drop.
    Skip(String),
    /// The next position.
    Enumerate(String),
}

pub(super) enum Function {
    /// A lambda's parameters and body.
    Inline(Vec<String>, Expr),
    Callee(Expr),
}

impl Writer {
    pub(super) fn new(span: Span) -> Self {
        Self {
            span,
            spans: Spans::new(span),
            names: 0,
            loop_span: span,
            iterators: 0,
        }
    }

    /// The writer of the `depth`th loop at one position.
    pub(super) fn nested(span: Span, depth: usize) -> Self {
        let mut writer = Self::new(span);
        writer.spans.skip(depth * 1000);
        writer.names = depth * 1000;
        writer.loop_span = writer.spans.fresh();
        writer
    }

    /// The position of the loop this writes.
    pub(super) fn loop_span(&self) -> Span {
        self.loop_span
    }

    pub(super) fn fresh_name(&mut self, role: &str) -> String {
        self.names += 1;
        format!(
            "{role} {}:{} {}",
            self.span.line, self.span.column, self.names
        )
    }

    /// Evaluates the operand's source and arguments into hidden locals, in
    /// their written order. A `borrowed` source is a place the loop advances
    /// and leaves usable; it has no stages.
    pub(super) fn prepare(
        &mut self,
        source: Expr,
        plan: &Pipeline,
        borrowed: bool,
        out: &mut Vec<Stmt>,
    ) -> Operand {
        let mut arguments = Vec::new();
        let mut source = source;
        for _ in 0..plan.stages.len() {
            let ExprKind::Call { callee, mut args } = source.kind else {
                unreachable!("each stage was planned from an adapter call");
            };
            let ExprKind::Member { object, .. } = callee.kind else {
                unreachable!("each stage was planned from a method call");
            };
            arguments.push(args.pop().map(|arg| arg.value));
            source = *object;
        }
        arguments.reverse();
        if let (Some(builder), ExprKind::Call { callee, .. }) = (&plan.builder, &mut source.kind) {
            match builder {
                Builder::Function(name) => callee.kind = ExprKind::Name(name.clone()),
                Builder::Method(name) => {
                    if let ExprKind::Member { field, .. } = &mut callee.kind {
                        field.clone_from(name);
                    }
                }
            }
        }
        let receiver = if borrowed {
            source
        } else {
            // Lowering looks for these names after the loop, and keeps the
            // iterators until then, so an exit from the loop closes them
            // after the body and not when the last item is out.
            let name = format!(
                "iterator {}:{} {}",
                self.loop_span.line, self.loop_span.column, self.iterators
            );
            self.iterators += 1;
            let at = source.span;
            out.push(self.assign(&name, source, true));
            Expr {
                kind: ExprKind::Name(name),
                span: at,
            }
        };
        let stages = plan
            .stages
            .iter()
            .zip(arguments)
            .map(|(stage, argument)| self.ready(stage.clone(), argument, out))
            .collect();
        Operand {
            receiver,
            protocol: plan.protocol,
            stages,
        }
    }

    pub(super) fn ready(
        &mut self,
        stage: Stage,
        argument: Option<Expr>,
        out: &mut Vec<Stmt>,
    ) -> Ready {
        match stage {
            Stage::Map(apply) => Ready::Map(self.function(apply, argument, out)),
            Stage::Filter(apply) => Ready::Filter(self.function(apply, argument, out)),
            Stage::TakeWhile(apply) => Ready::TakeWhile(self.function(apply, argument, out)),
            Stage::SkipWhile(apply) => {
                let function = self.function(apply, argument, out);
                let started = self.fresh_name("started");
                let no = self.expr(ExprKind::Bool(false));
                out.push(self.assign(&started, no, true));
                Ready::SkipWhile(function, started)
            }
            Stage::Take => Ready::Take(self.counter("left", argument, out)),
            Stage::Skip => Ready::Skip(self.counter("left", argument, out)),
            Stage::Enumerate => Ready::Enumerate(self.counter("position", None, out)),
        }
    }

    /// An `int64` local that starts at `value`, or at zero.
    fn counter(&mut self, role: &str, value: Option<Expr>, out: &mut Vec<Stmt>) -> String {
        let name = self.fresh_name(role);
        let value = value.unwrap_or_else(|| self.expr(ExprKind::Int(0)));
        let Stmt::Assign(mut stmt) = self.assign(&name, value, true) else {
            unreachable!("`assign` builds an assignment");
        };
        stmt.annotation = Some(TypeRef {
            kind: TypeRefKind::Named {
                name: "int64".to_string(),
                args: Vec::new(),
            },
            indirect: false,
            span: self.span,
        });
        out.push(Stmt::Assign(stmt));
        name
    }

    /// `mut name: ty = value`.
    pub(super) fn declare(&mut self, name: &str, value: Expr, ty: TypeRef) -> Stmt {
        let Stmt::Assign(mut stmt) = self.assign(name, value, true) else {
            unreachable!("`assign` builds an assignment");
        };
        stmt.annotation = Some(ty);
        Stmt::Assign(stmt)
    }

    /// `name.method(value)`.
    pub(super) fn method_value(&mut self, name: &str, method: &str, value: Expr) -> Expr {
        let receiver = self.read(name);
        let at = self.spans.fresh();
        let mut call = method_call(receiver, method, at);
        if let ExprKind::Call { args, .. } = &mut call.kind {
            args.push(Argument {
                name: None,
                span: value.span,
                value,
            });
        }
        call
    }

    pub(super) fn method_stmt(&mut self, name: &str, method: &str, value: Expr) -> Stmt {
        Stmt::Expr(ExprStmt {
            expr: self.method_value(name, method, value),
            span: self.span,
            discarded: false,
        })
    }

    pub(super) fn function(
        &mut self,
        apply: Apply,
        argument: Option<Expr>,
        out: &mut Vec<Stmt>,
    ) -> Function {
        let argument = argument.expect("the plan saw the stage's function");
        match apply {
            Apply::Direct => Function::Callee(argument),
            Apply::Held(types) => {
                let name = self.fresh_name("function");
                let at = argument.span;
                let mut argument = argument;
                if let ExprKind::Lambda { params, .. } = &mut argument.kind {
                    for (param, ty) in params.iter_mut().zip(types) {
                        param.ty.get_or_insert(ty);
                    }
                }
                out.push(self.assign(&name, argument, false));
                Function::Callee(Expr {
                    kind: ExprKind::Name(name),
                    span: at,
                })
            }
            Apply::Inline => {
                let ExprKind::Lambda {
                    params,
                    body: ClosureBody::Expression(mut body),
                    ..
                } = argument.kind
                else {
                    unreachable!("the plan saw a lambda");
                };
                let names = params
                    .into_iter()
                    .map(|param| {
                        let name = self.fresh_name(&param.name);
                        super::generator_loops::rename(&mut body, &param.name, &name);
                        name
                    })
                    .collect();
                Function::Inline(names, *body)
            }
        }
    }

    /// The body of a `while true:` loop that reads one item from each
    /// operand, in order, and runs `body` with the items bound to `targets`.
    pub(super) fn items(
        &mut self,
        operands: Vec<Operand>,
        targets: Vec<BindingTarget>,
        body: Vec<Stmt>,
    ) -> Vec<Stmt> {
        let mut body = body;
        for (operand, target) in operands.into_iter().zip(targets).rev() {
            body = self.item(operand, target, body);
        }
        body
    }

    fn item(&mut self, operand: Operand, target: BindingTarget, body: Vec<Stmt>) -> Vec<Stmt> {
        let mut out = Vec::new();
        for stage in &operand.stages {
            if let Ready::Take(left) = stage {
                let exhausted = self.compare(BinaryOp::LessEq, left);
                let stop = self.break_stmt();
                out.push(self.when(exhausted, vec![stop], None));
            }
        }
        // Without stages the item binds straight to the target.
        let direct = operand.stages.is_empty();
        let name = self.fresh_name("item");
        let mut taken = Vec::new();
        if !direct {
            let mut item = Item::Name(name.clone());
            for stage in operand.stages {
                item = self.stage(stage, item, &mut taken);
            }
            taken.extend(self.bind(item, target.clone(), body.clone()));
        }
        let at = operand.receiver.span;
        let receiver = operand.receiver;
        match operand.protocol {
            Protocol::Step => {
                let pattern = if direct {
                    super::iterator_loops::target_pattern(target.clone())
                } else {
                    Pattern::Binding(BindingPattern {
                        name,
                        span: self.spans.fresh(),
                    })
                };
                let taken = if direct { body } else { taken };
                let next = method_call(receiver, ITERATOR_NEXT, at);
                let stop = self.break_stmt();
                out.push(Stmt::Match(MatchStmt {
                    scrutinee: next,
                    capability: ReceiverKind::Value,
                    arms: vec![
                        MatchArm {
                            pattern: Pattern::Variant(VariantPattern {
                                enum_name: None,
                                variant_name: "Item".to_string(),
                                subpatterns: vec![pattern],
                                span: target.span(),
                            }),
                            guard: None,
                            body: taken,
                            span: self.span,
                        },
                        MatchArm {
                            pattern: Pattern::Wildcard(self.span),
                            guard: None,
                            body: vec![stop],
                            span: self.span,
                        },
                    ],
                    span: self.span,
                }));
            }
            Protocol::Advance => {
                let step = self.fresh_name("step");
                out.push(self.assign(&step, method_call(receiver, ADVANCE, at), false));
                let present = ExprKind::IsNone {
                    value: Box::new(self.read(&step)),
                    negated: true,
                    operator_span: self.span,
                };
                let present = self.expr(present);
                let read = self.read(&step);
                let taken = self.receive(direct, name, read, target, taken, body);
                let stop = self.break_stmt();
                out.push(self.when(present, taken, Some(vec![stop])));
            }
            Protocol::Pair => {
                let more = method_call(receiver.clone(), ADVANCE, at);
                let mut again = receiver;
                again.span = self.spans.fresh();
                let take_at = self.spans.fresh();
                let take = method_call(again, TAKE, take_at);
                let taken = self.receive(direct, name, take, target, taken, body);
                let stop = self.break_stmt();
                out.push(self.when(more, taken, Some(vec![stop])));
            }
        }
        out
    }

    /// `match_stmt`, which reads the next item of `receiver`, with the
    /// question whether there is one asked before the item is taken.
    pub(super) fn split_next(
        &mut self,
        receiver: Expr,
        protocol: Protocol,
        match_stmt: MatchStmt,
    ) -> Vec<Stmt> {
        let at = match_stmt.scrutinee.span;
        let advance = method_call(receiver.clone(), ADVANCE, at);
        let mut out = Vec::new();
        let (more, item) = if protocol == Protocol::Pair {
            let mut again = receiver;
            again.span = self.spans.fresh();
            let take_at = self.spans.fresh();
            (advance, method_call(again, TAKE, take_at))
        } else {
            let step = self.fresh_name("step");
            out.push(self.assign(&step, advance, false));
            let present = ExprKind::IsNone {
                value: Box::new(self.read(&step)),
                negated: true,
                operator_span: self.span,
            };
            (self.expr(present), self.read(&step))
        };
        let mut taken = Vec::new();
        let mut ended = Vec::new();
        for arm in match_stmt.arms {
            match arm.pattern {
                Pattern::Variant(mut variant) if !variant.subpatterns.is_empty() => {
                    taken.push(MatchArm {
                        pattern: variant.subpatterns.remove(0),
                        ..arm
                    });
                }
                _ => ended = arm.body,
            }
        }
        // The item is matched, not assigned, so a name keeps the scope the
        // pattern gives it.
        let taken = Stmt::Match(MatchStmt {
            scrutinee: item,
            capability: match_stmt.capability,
            arms: taken,
            span: match_stmt.span,
        });
        out.push(self.when(more, vec![taken], Some(ended)));
        out
    }

    /// Binds a received value to the target, or to the name the stages read.
    fn receive(
        &mut self,
        direct: bool,
        name: String,
        value: Expr,
        target: BindingTarget,
        staged: Vec<Stmt>,
        body: Vec<Stmt>,
    ) -> Vec<Stmt> {
        if direct {
            return self.bind_value(value, target, body);
        }
        let mut out = vec![self.assign(&name, value, false)];
        out.extend(staged);
        out
    }

    fn stage(&mut self, stage: Ready, item: Item, out: &mut Vec<Stmt>) -> Item {
        match stage {
            Ready::Map(function) => {
                let value = self.apply(function, &item, out);
                let name = self.fresh_name("item");
                out.push(self.assign(&name, value, false));
                Item::Name(name)
            }
            Ready::Filter(function) => {
                let keep = self.apply(function, &item, out);
                let next = self.continue_stmt();
                let dropped = self.not(keep);
                out.push(self.when(dropped, vec![next], None));
                item
            }
            Ready::TakeWhile(function) => {
                let keep = self.apply(function, &item, out);
                let stop = self.break_stmt();
                let ended = self.not(keep);
                out.push(self.when(ended, vec![stop], None));
                item
            }
            Ready::SkipWhile(function, started) => {
                let mut skipping = Vec::new();
                let drop = self.apply(function, &item, &mut skipping);
                let next = self.continue_stmt();
                skipping.push(self.when(drop, vec![next], None));
                let yes = self.expr(ExprKind::Bool(true));
                skipping.push(self.assign(&started, yes, false));
                let waiting = self.read(&started);
                let waiting = self.not(waiting);
                out.push(self.when(waiting, skipping, None));
                item
            }
            Ready::Take(left) => {
                out.push(self.decrement(&left));
                item
            }
            Ready::Skip(left) => {
                let some = self.compare(BinaryOp::Greater, &left);
                let less = self.decrement(&left);
                let next = self.continue_stmt();
                out.push(self.when(some, vec![less, next], None));
                item
            }
            Ready::Enumerate(position) => {
                let name = self.fresh_name("position");
                let read = self.read(&position);
                out.push(self.assign(&name, read, false));
                // The position grows by one per item, so it never saturates.
                let read = self.read(&position);
                let at = self.spans.fresh();
                let mut next = method_call(read, "saturating_add", at);
                if let ExprKind::Call { args, .. } = &mut next.kind {
                    let one = self.expr(ExprKind::Int(1));
                    args.push(Argument {
                        name: None,
                        span: one.span,
                        value: one,
                    });
                }
                out.push(self.assign(&position, next, false));
                Item::Pair(name, Box::new(item))
            }
        }
    }

    /// `function(item)`.
    fn apply(&mut self, function: Function, item: &Item, out: &mut Vec<Stmt>) -> Expr {
        let value = self.value(item);
        match function {
            Function::Inline(params, body) => {
                if let Some(param) = params.first().filter(|param| !param.starts_with("_ ")) {
                    out.push(self.assign(param, value, false));
                }
                body
            }
            Function::Callee(callee) => {
                let span = callee.span;
                Expr {
                    kind: ExprKind::Call {
                        callee: Box::new(callee),
                        args: vec![Argument {
                            name: None,
                            span: value.span,
                            value,
                        }],
                    },
                    span,
                }
            }
        }
    }

    fn value(&mut self, item: &Item) -> Expr {
        match item {
            Item::Name(name) => self.read(name),
            Item::Pair(position, item) => {
                let elements = vec![self.read(position), self.value(item)];
                self.expr(ExprKind::Tuple(elements))
            }
        }
    }

    /// `body` with `item` bound to the loop's target.
    fn bind(&mut self, item: Item, target: BindingTarget, body: Vec<Stmt>) -> Vec<Stmt> {
        match (item, target) {
            // The parts of a pair bind without a tuple between them.
            (Item::Pair(position, item), BindingTarget::Tuple { elements, .. })
                if elements.len() == 2
                    && !elements
                        .iter()
                        .any(|element| matches!(element, BindingTarget::Rest { .. })) =>
            {
                let mut elements = elements.into_iter();
                let (first, second) = (
                    elements.next().expect("two elements"),
                    elements.next().expect("two elements"),
                );
                let body = self.bind(*item, second, body);
                self.bind(Item::Name(position), first, body)
            }
            (item, target) => {
                let value = self.value(&item);
                self.bind_value(value, target, body)
            }
        }
    }

    fn bind_value(&mut self, value: Expr, target: BindingTarget, body: Vec<Stmt>) -> Vec<Stmt> {
        match target {
            BindingTarget::Name { name, .. } if name == "_" => {
                // The item is still taken and dropped.
                let name = self.fresh_name("unused");
                let mut out = vec![self.assign(&name, value, false)];
                out.extend(body);
                out
            }
            BindingTarget::Name { name, span } => {
                let mut out = vec![Stmt::Assign(AssignStmt {
                    member_span: None,
                    mutable: false,
                    target: AssignTarget::Name(name),
                    annotation: None,
                    op: None,
                    value,
                    span,
                })];
                out.extend(body);
                out
            }
            target => vec![Stmt::Match(MatchStmt {
                scrutinee: value,
                capability: ReceiverKind::Value,
                arms: vec![MatchArm {
                    pattern: super::iterator_loops::target_pattern(target),
                    guard: None,
                    body,
                    span: self.span,
                }],
                span: self.span,
            })],
        }
    }

    pub(super) fn expr(&mut self, kind: ExprKind) -> Expr {
        Expr {
            kind,
            span: self.spans.fresh(),
        }
    }

    pub(super) fn read(&mut self, name: &str) -> Expr {
        self.expr(ExprKind::Name(name.to_string()))
    }

    pub(super) fn not(&mut self, expr: Expr) -> Expr {
        self.expr(ExprKind::Unary {
            op: UnaryOp::Not,
            expr: Box::new(Expr {
                span: expr.span,
                kind: ExprKind::Group(Box::new(expr)),
            }),
        })
    }

    /// `name <op> 0`.
    fn compare(&mut self, op: BinaryOp, name: &str) -> Expr {
        let left = Box::new(self.read(name));
        let right = Box::new(self.expr(ExprKind::Int(0)));
        self.expr(ExprKind::Binary { op, left, right })
    }

    pub(super) fn assign(&self, name: &str, value: Expr, mutable: bool) -> Stmt {
        Stmt::Assign(AssignStmt {
            member_span: None,
            mutable,
            target: AssignTarget::Name(name.to_string()),
            annotation: None,
            op: None,
            value,
            span: self.span,
        })
    }

    fn decrement(&mut self, name: &str) -> Stmt {
        let one = self.expr(ExprKind::Int(1));
        let Stmt::Assign(mut stmt) = self.assign(name, one, false) else {
            unreachable!("`assign` builds an assignment");
        };
        stmt.op = Some(BinaryOp::Sub);
        Stmt::Assign(stmt)
    }

    pub(super) fn when(
        &self,
        condition: Expr,
        body: Vec<Stmt>,
        otherwise: Option<Vec<Stmt>>,
    ) -> Stmt {
        Stmt::If(IfStmt {
            branches: vec![IfBranch {
                condition,
                body,
                span: self.span,
            }],
            else_body: otherwise,
            span: self.span,
        })
    }

    fn break_stmt(&self) -> Stmt {
        Stmt::Break(BreakStmt { span: self.span })
    }

    fn continue_stmt(&self) -> Stmt {
        Stmt::Continue(ContinueStmt { span: self.span })
    }
}

/// `receiver.method()`.
fn method_call(receiver: Expr, method: &str, span: Span) -> Expr {
    Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr {
                kind: ExprKind::Member {
                    object: Box::new(receiver),
                    field: method.to_string(),
                },
                span,
            }),
            args: Vec::new(),
        },
        span,
    }
}
