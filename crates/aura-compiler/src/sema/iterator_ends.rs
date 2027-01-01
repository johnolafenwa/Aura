//! Iterator calls that read to the end, as loops (ADR-0405).
//!
//! ```text
//! small = source.map(f).filter(keep).collect()
//! ```
//!
//! asks each adapter's `next` for a boxed `Step` per item. The loop that
//! `iterator_pipelines.rs` writes for `for` does not, so the call becomes
//! one, in front of the statement:
//!
//! ```text
//! mut <result>: list[int64] = []
//! for <item> in source.map(f).filter(keep):
//!     <result>.append(<item>)
//! small = <result>
//! ```
//!
//! `count`, `fold`, `any`, `all` and `find` are written the same way. The
//! call moves only when nothing the statement evaluates before it could
//! tell the difference; elsewhere it stays a call.

use super::generator_loops::{count_names, for_each_block, NameUses};
use super::iterator_fast::{
    assign, key_type, name_expr, parse_key, tuple_parts, FRAME_NEW_PREFIX, SCALARS,
};
use super::iterator_frames::{METHODS, READERS};
use super::iterator_loops::ITERATOR_NEXT;
use super::iterator_pipelines::{Apply, Function, Pipeline, Protocol, Stage, Writer};
use super::{BTreeMap, FunctionChecker, Item, LocalBinding, Module, Type};
use crate::ast::{
    AssignStmt, AssignTarget, BinaryOp, BindingTarget, BreakStmt, Expr, ExprKind, MatchArm,
    Pattern, Stmt, TypeRef, WhileStmt,
};
use std::collections::HashMap;

/// The position of a call, and how many calls its receivers chain, which
/// all share that position.
pub(super) type EndSite = (usize, usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Collect,
    Count,
    Fold,
    Any,
    All,
    Find,
}

/// How a call that reads an iterator to its end becomes a loop.
#[derive(Clone, Debug)]
pub(super) struct EndPlan {
    end: End,
    source: Pipeline,
    /// The type of the loop's result.
    result: TypeRef,
    apply: Apply,
}

fn end_named(method: &str, args: usize) -> Option<End> {
    match (method, args) {
        ("collect", 0) => Some(End::Collect),
        ("count", 0) => Some(End::Count),
        ("fold", 2) => Some(End::Fold),
        ("any", 1) => Some(End::Any),
        ("all", 1) => Some(End::All),
        ("find", 1) => Some(End::Find),
        _ => None,
    }
}

/// The receiver of a call that may read an iterator to its end.
fn end_call(expr: &Expr) -> Option<(End, &Expr)> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    let ExprKind::Member { object, field } = &callee.kind else {
        return None;
    };
    if args.iter().any(|arg| arg.name.is_some()) {
        return None;
    }
    Some((end_named(field, args.len())?, object))
}

/// The iterator that `expr` reads to its end, when it is such a call.
pub(super) fn end_receiver(expr: &Expr) -> Option<&Expr> {
    end_call(expr).map(|(_, receiver)| receiver)
}

/// The iterator whose next item `expr` asks for, when that is a place that
/// can be read twice.
pub(super) fn next_receiver(expr: &Expr) -> Option<&Expr> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return None;
    };
    match &callee.kind {
        ExprKind::Member { object, field }
            if field == ITERATOR_NEXT && args.is_empty() && inert(object) =>
        {
            Some(object)
        }
        _ => None,
    }
}

pub(super) fn end_site(expr: &Expr) -> EndSite {
    let mut depth = 0;
    let mut inner = expr;
    loop {
        inner = match &inner.kind {
            ExprKind::Call { callee, .. } => {
                depth += 1;
                callee
            }
            ExprKind::Member { object, .. } => object,
            _ => return (expr.span.line, expr.span.column, depth),
        };
    }
}

impl FunctionChecker<'_> {
    /// The plan of the call `expr`, whose receiver has type `receiver_ty`,
    /// and which gives a value of type `ty`.
    pub(super) fn end_plan(
        &self,
        expr: &Expr,
        ty: &Type,
        receiver_ty: &Type,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<EndPlan> {
        let (end, receiver) = end_call(expr)?;
        let ExprKind::Call { callee, args } = &expr.kind else {
            return None;
        };
        let ExprKind::Member { field, .. } = &callee.kind else {
            return None;
        };
        if !self.keeps_default(receiver_ty, field) {
            return None;
        }
        let item = self.iterator_item_type(receiver_ty)?;
        let source = self.pipeline_of(receiver, receiver_ty, locals);
        if !source.is_fast() {
            return None;
        }
        let span = expr.span;
        let result = match end {
            End::Find => {
                let item = key_type(&self.written_key(&item)?, span);
                TypeRef::union(
                    vec![item, TypeRef::named("None", Vec::new(), false, span)],
                    span,
                )
            }
            _ => key_type(&self.written_key(ty)?, span),
        };
        let apply = match end {
            End::Collect | End::Count => Apply::Direct,
            End::Fold => self.apply_of(&args[1].value, &[ty, &item], locals)?,
            End::Any | End::All | End::Find => self.apply_of(&args[0].value, &[&item], locals)?,
        };
        Some(EndPlan {
            end,
            source,
            result,
            apply,
        })
    }

    /// The key of `ty` when this module can write the type by that name: a
    /// number, `bool`, `str`, a class of this module, and builtin
    /// collections and tuples of those.
    pub(super) fn written_key(&self, ty: &Type) -> Option<String> {
        fn plain(checker: &FunctionChecker<'_>, key: &str) -> bool {
            if let Some(parts) = tuple_parts(key) {
                return parts.iter().all(|part| plain(checker, part));
            }
            let Some((name, args)) = parse_key(key) else {
                return false;
            };
            match name.as_str() {
                "list" | "set" | "dict" => args.iter().all(|arg| plain(checker, arg)),
                _ => {
                    args.is_empty()
                        && (SCALARS.contains(&name.as_str())
                            || name == "str"
                            || checker.classes.get(&name).is_some_and(|info| {
                                info.module_name == checker.module_name
                                    && info.decl.type_params.is_empty()
                            }))
                }
            }
        }
        let key = super::iterator_fast::type_name_key(ty)?;
        plain(self, &key).then_some(key)
    }
}

/// Writes the calls `plans` holds as loops, where the statement around them
/// allows it. Returns how many changed.
pub(super) fn rewrite(module: &mut Module, plans: &BTreeMap<EndSite, EndPlan>) -> usize {
    let mut count = 0;
    for_each_body(module, &mut |body| count += block(body, plans));
    count
}

/// Visits the body of each function and method, and the statements outside
/// them.
fn for_each_body(module: &mut Module, body: &mut dyn FnMut(&mut Vec<Stmt>)) {
    for item in &mut module.items {
        match item {
            Item::Function(function) => body(&mut function.body),
            Item::Class(class) => {
                for method in &mut class.methods {
                    body(&mut method.body);
                }
            }
            Item::Trait(decl) => {
                for method in &mut decl.methods {
                    body(&mut method.body);
                }
            }
            Item::Impl(decl) => {
                for method in &mut decl.methods {
                    body(&mut method.body);
                }
            }
            _ => {}
        }
    }
    body(&mut module.top_level_stmts);
}

/// Writes each `match` on a call of `next` that `sites` holds without the
/// `Step` between them. Returns how many changed.
///
/// ```text
/// match own self.source.next():      # if self.source.__aura_advance():
///     case Item(value):              #     match own self.source.__aura_take():
///         use(value)                 #         case value:
///     case _:                        #             use(value)
///         stop()                     # else:
///                                    #     stop()
/// ```
pub(super) fn split_next(module: &mut Module, sites: &BTreeMap<EndSite, Protocol>) -> usize {
    fn statements(body: &mut Vec<Stmt>, sites: &BTreeMap<EndSite, Protocol>) -> usize {
        let mut count = 0;
        let mut index = 0;
        while index < body.len() {
            for_each_block(&mut body[index], &mut |inner| {
                count += statements(inner, sites)
            });
            let split = match &body[index] {
                Stmt::Match(match_stmt) if item_or_end(&match_stmt.arms) => {
                    let scrutinee = &match_stmt.scrutinee;
                    sites.get(&end_site(scrutinee)).and_then(|protocol| {
                        let receiver = next_receiver(scrutinee)?.clone();
                        let mut writer = Writer::new(match_stmt.span);
                        Some(writer.split_next(receiver, *protocol, match_stmt.clone()))
                    })
                }
                _ => None,
            };
            if let Some(split) = split {
                let added = split.len();
                body.splice(index..=index, split);
                index += added;
                count += 1;
            } else {
                index += 1;
            }
        }
        count
    }
    let mut count = 0;
    for_each_body(module, &mut |body| count += statements(body, sites));
    count
}

/// Whether one arm takes any item, and the other the end.
fn item_or_end(arms: &[MatchArm]) -> bool {
    fn any(pattern: &Pattern) -> bool {
        match pattern {
            Pattern::Binding(_) | Pattern::Wildcard(_) | Pattern::Rest(_) => true,
            Pattern::Tuple(tuple) => tuple.elements.iter().all(any),
            _ => false,
        }
    }
    let item = |arm: &MatchArm| {
        matches!(&arm.pattern, Pattern::Variant(variant)
            if variant.variant_name == "Item" && matches!(&variant.subpatterns[..], [item] if any(item)))
    };
    let end = |arm: &MatchArm| {
        matches!(&arm.pattern, Pattern::Variant(variant)
            if variant.variant_name == "End" && variant.subpatterns.is_empty())
    };
    let [first, second] = arms else {
        return false;
    };
    arms.iter().all(|arm| arm.guard.is_none())
        && ((item(first) && (end(second) || matches!(second.pattern, Pattern::Wildcard(_))))
            || (end(first) && item(second)))
}

fn block(body: &mut Vec<Stmt>, plans: &BTreeMap<EndSite, EndPlan>) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index < body.len() {
        for_each_block(&mut body[index], &mut |inner| count += block(inner, plans));
        while let Some(loops) = move_first(&mut body[index], plans) {
            let added = loops.len();
            body.splice(index..index, loops);
            index += added;
            count += 1;
        }
        index += 1;
    }
    count
}

/// The loop for the first planned call of `stmt` that can run before it.
fn move_first(stmt: &mut Stmt, plans: &BTreeMap<EndSite, EndPlan>) -> Option<Vec<Stmt>> {
    // The expression the statement evaluates first, exactly once.
    let value = match stmt {
        Stmt::Assign(assign) => {
            let names = match &assign.target {
                AssignTarget::Name(_) => true,
                AssignTarget::Member { object, .. } => inert(object),
                AssignTarget::Index { object, index } => inert(object) && inert(index),
            };
            if !names {
                return None;
            }
            &mut assign.value
        }
        Stmt::Destructure(destructure) => &mut destructure.value,
        Stmt::Return(ret) => ret.value.as_mut()?,
        Stmt::If(if_stmt) => &mut if_stmt.branches.first_mut()?.condition,
        Stmt::Match(match_stmt) => &mut match_stmt.scrutinee,
        Stmt::For(for_stmt) => &mut for_stmt.iterable,
        Stmt::Expr(expr_stmt) => &mut expr_stmt.expr,
        _ => return None,
    };
    let mut read = Vec::new();
    let call = match first(value, plans, &mut read) {
        Search::Found(call) => call,
        _ => return None,
    };
    let site = end_site(call);
    let plan = &plans[&site];
    if !read.iter().all(|name| keeps(call, name)) {
        return None;
    }
    let span = call.span;
    let taken = std::mem::replace(
        call,
        Expr {
            kind: ExprKind::Bool(false),
            span,
        },
    );
    let (stmts, result) = lower(taken, plan, site.2);
    *call = result;
    Some(stmts)
}

enum Search<'e> {
    Found(&'e mut Expr),
    /// Evaluating the expression runs nothing, or reads only names.
    Inert,
    Stop,
}

/// Finds the first call to move in evaluation order. Names read before it
/// are added to `read`.
fn first<'e>(
    expr: &'e mut Expr,
    plans: &BTreeMap<EndSite, EndPlan>,
    read: &mut Vec<String>,
) -> Search<'e> {
    if end_call(expr).is_some() && plans.contains_key(&end_site(expr)) {
        return Search::Found(expr);
    }
    let children: Vec<&mut Expr> = match &mut expr.kind {
        ExprKind::Name(name) => {
            read.push(name.clone());
            return Search::Inert;
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::DurationNanos(_)
        | ExprKind::BuiltinOmitted => return Search::Inert,
        ExprKind::Group(inner) => return first(inner, plans, read),
        ExprKind::Member { object, .. } => return first(object, plans, read),
        ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } => vec![expr],
        ExprKind::Try(expr) => vec![expr],
        ExprKind::Binary { op, left, right } => {
            if matches!(op, BinaryOp::And | BinaryOp::Or) {
                vec![left]
            } else {
                vec![left, right]
            }
        }
        ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
            items.iter_mut().collect()
        }
        ExprKind::FString(parts) => parts
            .iter_mut()
            .filter_map(|part| match part {
                crate::ast::FormatPart::Literal(_) => None,
                crate::ast::FormatPart::Expr(expr)
                | crate::ast::FormatPart::Formatted { expr, .. } => Some(expr),
            })
            .collect(),
        ExprKind::Index { object, index } => vec![object, index],
        ExprKind::Slice { object, .. } => vec![object],
        ExprKind::Comprehension { clauses, .. } => match clauses.first_mut() {
            Some(clause) => vec![&mut clause.iterable],
            None => return Search::Stop,
        },
        ExprKind::Call { callee, args } => {
            let mut children = Vec::new();
            match &mut callee.kind {
                ExprKind::Name(_) => {}
                ExprKind::Member { object, .. } => children.push(&mut **object),
                _ => return Search::Stop,
            }
            children.extend(args.iter_mut().map(|arg| &mut arg.value));
            children
        }
        _ => return Search::Stop,
    };
    for child in children {
        match first(child, plans, read) {
            Search::Inert => {}
            found => return found,
        }
    }
    // The expression itself runs something once its parts are read.
    Search::Stop
}

fn inert(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(_) | ExprKind::Int(_) | ExprKind::String(_) => true,
        ExprKind::Member { object, .. } => inert(object),
        _ => false,
    }
}

/// Whether `call` cannot change what `name` holds: it hands the name to
/// nothing but the builders of frames, which only read it, and calls no
/// closure the function holds.
fn keeps(call: &Expr, name: &str) -> bool {
    fn mentions(expr: &Expr, name: &str) -> bool {
        let mut found = false;
        super::init::visit_expr(expr, &mut |part| {
            found |= matches!(&part.kind, ExprKind::Name(read) if read == name);
        });
        found
    }
    let mut keeps = true;
    super::init::visit_expr(call, &mut |part| {
        if let ExprKind::Call { callee, args } = &part.kind {
            match &callee.kind {
                ExprKind::Name(function) if function.starts_with(FRAME_NEW_PREFIX) => {}
                _ => {
                    keeps &= !args.iter().any(|arg| {
                        !matches!(arg.value.kind, ExprKind::Lambda { .. })
                            && mentions(&arg.value, name)
                            || matches!(arg.value.kind, ExprKind::Name(_))
                    });
                    if let ExprKind::Member { object, .. } = &callee.kind {
                        keeps &=
                            !matches!(object.kind, ExprKind::Name(_) | ExprKind::Member { .. })
                                || !mentions(object, name);
                    }
                }
            }
        }
    });
    keeps
}

/// The statements that run `call`, and the name of its result.
fn lower(call: Expr, plan: &EndPlan, depth: usize) -> (Vec<Stmt>, Expr) {
    let span = call.span;
    let ExprKind::Call { callee, args } = call.kind else {
        unreachable!("the plan is about a call");
    };
    let ExprKind::Member { object, .. } = callee.kind else {
        unreachable!("the plan is about a method call");
    };
    let mut args = args.into_iter().map(|arg| arg.value);
    // Calls chained at one position get names and positions of their own.
    let mut writer = Writer::nested(span, depth);
    let mut out = Vec::new();
    let mut operand = writer.prepare(*object, &plan.source, false, &mut out);
    let result = writer.fresh_name("result");
    let item = writer.fresh_name("each");
    let start = match plan.end {
        End::Collect => writer.expr(ExprKind::List(Vec::new())),
        End::Count => writer.expr(ExprKind::Int(0)),
        End::Any => writer.expr(ExprKind::Bool(false)),
        End::All => writer.expr(ExprKind::Bool(true)),
        End::Find => writer.expr(ExprKind::Name("None".to_string())),
        End::Fold => args.next().expect("`fold` has two arguments"),
    };
    out.push(writer.declare(&result, start, plan.result.clone()));
    let stop = Stmt::Break(BreakStmt { span });
    let body = match plan.end {
        End::Collect => {
            let read = writer.read(&item);
            vec![writer.method_stmt(&result, "append", read)]
        }
        End::Count => {
            let one = writer.expr(ExprKind::Int(1));
            let next = writer.method_value(&result, "saturating_add", one);
            vec![writer.assign(&result, next, false)]
        }
        End::Any | End::All => {
            let stage = writer.ready(Stage::Map(plan.apply.clone()), args.next(), &mut out);
            operand.push(stage);
            let read = writer.read(&item);
            let all = plan.end == End::All;
            let decided = if all { writer.not(read) } else { read };
            let value = writer.expr(ExprKind::Bool(!all));
            let set = writer.assign(&result, value, false);
            vec![writer.when(decided, vec![set, stop], None)]
        }
        End::Find => {
            let stage = writer.ready(Stage::Filter(plan.apply.clone()), args.next(), &mut out);
            operand.push(stage);
            let read = writer.read(&item);
            vec![writer.assign(&result, read, false), stop]
        }
        End::Fold => {
            let function = writer.function(plan.apply.clone(), args.next(), &mut out);
            let mut body = Vec::new();
            let left = writer.read(&result);
            let right = writer.read(&item);
            let value = match function {
                Function::Inline(params, value) => {
                    for (param, given) in params.iter().zip([left, right]) {
                        body.push(writer.assign(param, given, false));
                    }
                    value
                }
                Function::Callee(callee) => {
                    super::iterator_fast::call(callee, vec![left, right], span)
                }
            };
            body.push(writer.assign(&result, value, false));
            body
        }
    };
    let target = BindingTarget::Name {
        name: if plan.end == End::Count {
            "_".to_string()
        } else {
            item
        },
        span,
    };
    let body = writer.items(vec![operand], vec![target], body);
    out.push(Stmt::While(WhileStmt {
        condition: Expr {
            kind: ExprKind::Bool(true),
            span,
        },
        contracts: Vec::new(),
        body,
        span: writer.loop_span(),
    }));
    let result = Expr {
        kind: ExprKind::Name(result),
        span,
    };
    (out, result)
}

/// What a chain of adapter calls held in a variable needs to move to where
/// the variable is read: for each call, innermost first, whether its
/// argument is evaluated where the variable was.
pub(super) type HeldPlan = Vec<bool>;

impl FunctionChecker<'_> {
    /// The plan of the chain `expr`, of type `ty`.
    pub(super) fn held_plan(
        &self,
        expr: &Expr,
        ty: &Type,
        locals: &HashMap<String, LocalBinding>,
    ) -> Option<HeldPlan> {
        let mut plan = Vec::new();
        let (mut expr, mut ty) = (expr, ty);
        while let Some((_, inner, inner_ty)) = self.adapter_stage(expr, ty, locals) {
            let ExprKind::Call { args, .. } = &expr.kind else {
                return None;
            };
            plan.push(match args.first().map(|arg| &arg.value) {
                None => false,
                Some(arg) => match &arg.kind {
                    ExprKind::Int(_) => false,
                    // A lambda gets its parameter types from the call.
                    ExprKind::Lambda { captures, .. } => {
                        let mut fixed = captures.is_none();
                        super::init::visit_expr(arg, &mut |part| {
                            if let ExprKind::Name(name) = &part.kind {
                                fixed &= super::iterator_pipelines::fixed(name, locals);
                            }
                        });
                        if !fixed {
                            return None;
                        }
                        false
                    }
                    ExprKind::Name(name) => locals.contains_key(name),
                    _ => true,
                },
            });
            (expr, ty) = (inner, inner_ty);
        }
        plan.reverse();
        (!plan.is_empty()).then_some(plan)
    }
}

/// Moves each planned chain held in a variable to the one place that reads
/// the variable, when that place consumes it:
///
/// ```text
/// small = source.map(f).filter(keep)     # mut <base> = source
/// for v in small.take(n):                # for v in <base>.map(f).filter(keep).take(n):
/// ```
///
/// The adapters run nothing until they are read. Their arguments are
/// evaluated where they were, except for functions and lambdas that read
/// only locals nothing can change. Returns how many moved.
pub(super) fn move_held(module: &mut Module, plans: &BTreeMap<EndSite, HeldPlan>) -> usize {
    let mut count = 0;
    let mut function = |body: &mut Vec<Stmt>| {
        let mut uses = BTreeMap::new();
        count_names(body, &mut uses);
        count += held_block(body, plans, &uses);
    };
    for item in &mut module.items {
        match item {
            Item::Function(decl) => function(&mut decl.body),
            Item::Class(class) => {
                for method in &mut class.methods {
                    function(&mut method.body);
                }
            }
            Item::Impl(decl) => {
                for method in &mut decl.methods {
                    function(&mut method.body);
                }
            }
            _ => {}
        }
    }
    count
}

fn held_block(
    body: &mut Vec<Stmt>,
    plans: &BTreeMap<EndSite, HeldPlan>,
    uses: &BTreeMap<String, NameUses>,
) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index < body.len() {
        let held = match &body[index] {
            Stmt::Assign(AssignStmt {
                target: AssignTarget::Name(name),
                annotation: None,
                op: None,
                value,
                ..
            }) if uses
                .get(name)
                .is_some_and(|uses| uses.assigned == 1 && uses.read == 1 && uses.bound == 0) =>
            {
                plans
                    .get(&end_site(value))
                    .map(|plan| (name.clone(), value.clone(), plan))
            }
            _ => None,
        };
        if let Some((name, value, plan)) = held {
            let span = value.span;
            let mut before = Vec::new();
            let mut chain = value;
            split_chain(&mut chain, plan, &name, span, &mut before);
            let mut found = false;
            for stmt in &mut body[index + 1..] {
                consumers(stmt, &mut |expr| {
                    if !found && matches!(&expr.kind, ExprKind::Name(read) if *read == name) {
                        *expr = chain.clone();
                        found = true;
                    }
                });
            }
            if found {
                let added = before.len();
                body.splice(index..=index, before);
                index += added;
                count += 1;
                continue;
            }
        }
        for_each_block(&mut body[index], &mut |inner| {
            count += held_block(inner, plans, uses)
        });
        index += 1;
    }
    count
}

/// Replaces the source of `chain`, and each argument `plan` marks, by a
/// local that `before` sets.
fn split_chain(
    chain: &mut Expr,
    plan: &[bool],
    name: &str,
    span: crate::diag::Span,
    before: &mut Vec<Stmt>,
) {
    let Some((moved, inner)) = plan.split_last() else {
        let base = format!("{name} source");
        let read = name_expr(&base, chain.span);
        let source = std::mem::replace(chain, read);
        before.push(assign(&base, source, true, span));
        return;
    };
    let ExprKind::Call { callee, args } = &mut chain.kind else {
        unreachable!("the plan is about a chain of calls");
    };
    let ExprKind::Member { object, .. } = &mut callee.kind else {
        unreachable!("the plan is about a chain of method calls");
    };
    split_chain(object, inner, name, span, before);
    if let (true, Some(arg)) = (*moved, args.first_mut()) {
        let local = format!("{name} argument {}", inner.len());
        let read = name_expr(&local, arg.value.span);
        let value = std::mem::replace(&mut arg.value, read);
        before.push(assign(&local, value, false, span));
    }
}

/// Visits each expression in `stmt` that is an iterator its place consumes.
fn consumers(stmt: &mut Stmt, visit: &mut dyn FnMut(&mut Expr)) {
    fn walk(expr: &mut Expr, visit: &mut dyn FnMut(&mut Expr)) {
        match &mut expr.kind {
            ExprKind::Lambda { .. } => return,
            ExprKind::Comprehension { clauses, .. } => {
                for clause in clauses {
                    visit(&mut clause.iterable);
                }
            }
            ExprKind::Call { callee, args } => match &mut callee.kind {
                ExprKind::Member { object, field }
                    if field != "next" && METHODS.contains(&field.as_str()) =>
                {
                    visit(object);
                }
                ExprKind::Name(name)
                    if READERS.contains(&name.as_str())
                        || matches!(name.as_str(), "zip" | "enumerate") =>
                {
                    for arg in args {
                        visit(&mut arg.value);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        expr.for_each_child_mut(&mut |child| walk(child, visit));
    }
    if let Stmt::For(for_stmt) = stmt {
        if for_stmt.borrow_mode.is_none() {
            visit(&mut for_stmt.iterable);
        }
    }
    stmt.for_each_own_expr_mut(&mut |expr| walk(expr, visit));
    for_each_block(stmt, &mut |body| {
        for stmt in body {
            consumers(stmt, visit);
        }
    });
}
