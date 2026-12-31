//! Generator values that are frames (ADR-0405).
//!
//! A generator that has a frame class (see `iterator_fast.rs`) can be one
//! wherever the program only asks it for items: as the source of a loop, a
//! comprehension or a builtin that reads an iterator, and as the receiver of
//! an `iter.Iterator` method. There the frame takes the place of the
//! `iter.Generator`, and no item runs on a stack of its own:
//!
//! ```text
//! mut source = readings(n)              # __aura_frame_new_readings(n)
//! for value in mut source:
//!     ...
//! small = readings(n).filter(is_small)  # the same
//! ```
//!
//! A generator in a variable becomes a frame when every read of the variable
//! is such a use. Any other use keeps the generator, because its type can be
//! seen there.

use super::generator_loops::{count_names, for_each_block, NameUses};
use super::iterator_fast::{
    assign, bound_names, call, generated_span, key_type, method_call, name_expr, renumber, ret,
    step_wrapper, tuple_parts, ADVANCE, FRAME_CLASS_PREFIX, FRAME_NEW_PREFIX, ITER_ALIAS, SCALARS,
    TAKE,
};
use super::{BTreeMap, BTreeSet, Item, Module};
use crate::ast::{
    Argument, AssignTarget, BindingTarget, Expr, ExprKind, ExprStmt, ForStmt, FunctionDecl, Stmt,
    TypeRef,
};
use crate::diag::Span;
use aura_core::ops::ReceiverKind;

/// The methods of `iter.Iterator`.
pub(super) const METHODS: &[&str] = &[
    "all",
    "any",
    "chain",
    "collect",
    "count",
    "enumerated",
    "filter",
    "find",
    "fold",
    "map",
    "next",
    "skip",
    "skip_while",
    "take",
    "take_while",
];

/// The builtins that read an iterator argument to its end.
pub(super) const READERS: &[&str] = &[
    "all", "any", "list", "max", "min", "reversed", "sorted", "sum",
];

/// The frame builders of functions and methods that hand on a generator.
#[derive(Default)]
pub(super) struct Relays {
    /// Each builder, with the generator whose frame it returns.
    pub(super) functions: Vec<(FunctionDecl, String)>,
    /// The builders of each class's methods.
    pub(super) methods: BTreeMap<String, Vec<FunctionDecl>>,
}

/// Finds the functions and methods of `module` whose every result is a call
/// of one generator that has a frame, and writes a builder for each:
///
/// ```text
/// def recent(log: Log) -> Generator[int64]:    # def __aura_frame_new_recent(log: Log)
///     check(log)                               #         -> __aura_frame_readings:
///     return readings(log.size)                #     check(log)
///                                              #     return __aura_frame_new_readings(log.size)
/// ```
///
/// The builder runs the same statements at the same time, and only the last
/// call differs, which starts no generator either way.
pub(super) fn relays(
    module: &Module,
    framed: &BTreeMap<String, usize>,
    refused: &BTreeSet<String>,
    columns: &mut usize,
) -> Relays {
    let mut relays = Relays::default();
    // What each function hands on, itself for a generator.
    let mut known: BTreeMap<String, (usize, String)> = framed
        .iter()
        .map(|(name, params)| (name.clone(), (*params, name.clone())))
        .collect();
    loop {
        let before = known.len();
        for item in &module.items {
            let Item::Function(function) = item else {
                continue;
            };
            if known.contains_key(&function.name) || refused.contains(&function.name) {
                continue;
            }
            if let Some((builder, generator)) = relay(function, &known, columns) {
                known.insert(
                    function.name.clone(),
                    (function.params.len(), generator.clone()),
                );
                relays.functions.push((builder, generator));
            }
        }
        if known.len() == before {
            break;
        }
    }
    for item in &module.items {
        let Item::Class(class) = item else {
            continue;
        };
        if !class.type_params.is_empty() || refused.contains(&class.name) {
            continue;
        }
        let builders: Vec<_> = class
            .methods
            .iter()
            .filter_map(|method| relay(method, &known, columns))
            .map(|(builder, _)| builder)
            .collect();
        if !builders.is_empty() {
            relays.methods.insert(class.name.clone(), builders);
        }
    }
    relays
}

/// The frame builder of `function`, and the generator whose frame it
/// returns.
fn relay(
    function: &FunctionDecl,
    known: &BTreeMap<String, (usize, String)>,
    columns: &mut usize,
) -> Option<(FunctionDecl, String)> {
    let plain = function.type_params.is_empty()
        && function.decorators.is_empty()
        && function.contracts.is_empty()
        && function.property.is_none()
        && function.view_return.is_none()
        && function.export.is_none()
        && !(function.spec || function.lemma || function.opaque);
    if !plain {
        return None;
    }
    let bound = bound_names(function);
    let mut generator: Option<String> = None;
    let mut every = true;
    let mut body = function.body.clone();
    returns(&mut body, &mut |value| {
        let found = value.and_then(|value| {
            let ExprKind::Call { callee, args } = &value.kind else {
                return None;
            };
            let ExprKind::Name(name) = &callee.kind else {
                return None;
            };
            let (params, generator) = known.get(name)?;
            let direct = *params == args.len()
                && !bound.contains(name)
                && args.iter().all(|arg| arg.name.is_none());
            if !direct {
                return None;
            }
            let (name, generator) = (name.clone(), generator.clone());
            build(value, &name);
            Some(generator)
        });
        match (&generator, found) {
            (None, Some(found)) => generator = Some(found),
            (Some(first), Some(found)) if *first == found => {}
            _ => every = false,
        }
    });
    let generator = generator.filter(|_| every)?;
    let mut builder = function.clone();
    builder.name = format!("{FRAME_NEW_PREFIX}{}", function.name);
    builder.span = generated_span(function.span, columns);
    builder.doc = None;
    builder.return_type = TypeRef::named(
        format!("{FRAME_CLASS_PREFIX}{generator}"),
        Vec::new(),
        false,
        function.span,
    );
    for param in &mut builder.params {
        param.span = generated_span(param.span, columns);
    }
    renumber(&mut body, columns);
    builder.body = body;
    Some((builder, generator))
}

/// Whether `function` may hand on a generator: each result is a call.
pub(super) fn hands_on(function: &FunctionDecl) -> bool {
    let mut calls = 0;
    let mut other = 0;
    returns(&mut function.body.clone(), &mut |value| match value {
        Some(value) if matches!(value.kind, ExprKind::Call { .. }) => calls += 1,
        _ => other += 1,
    });
    calls > 0 && other == 0
}

/// Visits the value of each `return` in `body`.
fn returns(body: &mut Vec<Stmt>, visit: &mut dyn FnMut(Option<&mut Expr>)) {
    for stmt in body {
        if let Stmt::Return(ret) = stmt {
            visit(ret.value.as_mut());
        }
        for_each_block(stmt, &mut |block| returns(block, visit));
    }
}

/// Calls the frame builder in place of each generator that `framed` holds
/// where only its items are used. Returns the generators placed.
pub(super) fn place(module: &mut Module, framed: &BTreeMap<String, usize>) -> BTreeSet<String> {
    let mut placed = BTreeSet::new();
    let declared: BTreeSet<_> = module
        .items
        .iter()
        .map(|item| item.name().to_string())
        .collect();
    for item in &mut module.items {
        let bodies: Vec<&mut FunctionDecl> = match item {
            Item::Function(function) => vec![function],
            Item::Class(class) => class.methods.iter_mut().collect(),
            Item::Impl(impl_decl) => impl_decl.methods.iter_mut().collect(),
            _ => Vec::new(),
        };
        for function in bodies {
            let bound = bound_names(function);
            let mut uses = BTreeMap::new();
            count_names(&function.body, &mut uses);
            let mut placer = Placer {
                framed,
                bound: &bound,
                declared: &declared,
                held: BTreeMap::new(),
                placed: &mut placed,
            };
            placer.find_held(&function.body, &uses);
            placer.block(&mut function.body);
        }
    }
    placed
}

struct Placer<'a> {
    /// Each generator with a frame, and how many parameters it takes.
    framed: &'a BTreeMap<String, usize>,
    /// The names the function binds, which hide the module's.
    bound: &'a BTreeSet<String>,
    declared: &'a BTreeSet<String>,
    /// The variables that hold a generator and are read only for items.
    held: BTreeMap<String, String>,
    placed: &'a mut BTreeSet<String>,
}

impl Placer<'_> {
    /// The framed generator `expr` calls.
    fn generator(&self, expr: &Expr) -> Option<String> {
        let ExprKind::Call { callee, args } = &expr.kind else {
            return None;
        };
        let ExprKind::Name(name) = &callee.kind else {
            return None;
        };
        (self.framed.get(name) == Some(&args.len())
            && !self.bound.contains(name)
            && args.iter().all(|arg| arg.name.is_none()))
        .then(|| name.clone())
    }

    /// Whether `name` is the builtin of that name here.
    fn builtin(&self, name: &str) -> bool {
        !self.bound.contains(name) && !self.declared.contains(name)
    }

    fn find_held(&mut self, body: &[Stmt], uses: &BTreeMap<String, NameUses>) {
        let mut found = Vec::new();
        assignments(body, &mut |name, value| {
            if let Some(generator) = self.generator(value) {
                found.push((name.to_string(), generator));
            }
        });
        found.retain(|(name, _)| {
            uses.get(name)
                .is_some_and(|uses| uses.assigned == 1 && uses.bound == 0 && uses.read > 0)
        });
        for (name, generator) in found {
            let mut reads = 0;
            let mut body = body.to_vec();
            self.sources(&mut body, &mut |expr| {
                if matches!(&expr.kind, ExprKind::Name(read) if *read == name) {
                    reads += 1;
                }
            });
            if uses.get(&name).is_some_and(|uses| uses.read == reads) {
                self.held.insert(name, generator);
            }
        }
    }

    fn block(&mut self, body: &mut Vec<Stmt>) {
        let mut placed = BTreeSet::new();
        self.sources(body, &mut |expr| {
            if let Some(generator) = self.generator(expr) {
                build(expr, &generator);
                placed.insert(generator);
            }
        });
        let held = &self.held;
        for_each_assignment(body, &mut |name, value| {
            if let Some(generator) = held.get(name) {
                build(value, generator);
                placed.insert(generator.clone());
            }
        });
        self.placed.extend(placed);
    }

    /// Visits each expression of `body` that is read for its items only.
    /// The source of a plain loop is visited when it is a variable: a loop
    /// over a call has a form of its own.
    fn sources(&self, body: &mut Vec<Stmt>, visit: &mut dyn FnMut(&mut Expr)) {
        for stmt in body {
            if let Stmt::For(ForStmt {
                iterable,
                borrow_mode,
                ..
            }) = stmt
            {
                match &mut iterable.kind {
                    ExprKind::Name(_) if *borrow_mode != Some(ReceiverKind::Value) => {
                        visit(iterable)
                    }
                    ExprKind::Call { callee, args }
                        if matches!(&callee.kind, ExprKind::Name(name)
                            if matches!(name.as_str(), "zip" | "enumerate")
                                && self.builtin(name)) =>
                    {
                        for arg in args {
                            visit(&mut arg.value);
                        }
                    }
                    _ => {}
                }
            }
            stmt.for_each_own_expr_mut(&mut |expr| self.expr_sources(expr, visit));
            for_each_block(stmt, &mut |block| self.sources(block, visit));
        }
    }

    fn expr_sources(&self, expr: &mut Expr, visit: &mut dyn FnMut(&mut Expr)) {
        match &mut expr.kind {
            // The names in a lambda are its captures, which keep their type.
            ExprKind::Lambda { .. } => return,
            ExprKind::Comprehension { clauses, .. } => {
                for clause in clauses {
                    visit(&mut clause.iterable);
                }
            }
            ExprKind::Call { callee, args } => match &mut callee.kind {
                ExprKind::Member { object, field } if METHODS.contains(&field.as_str()) => {
                    let chain = field == "chain";
                    visit(object);
                    if chain {
                        for arg in args {
                            visit(&mut arg.value);
                        }
                    }
                }
                ExprKind::Name(name) if READERS.contains(&name.as_str()) && self.builtin(name) => {
                    if let [arg, ..] = args.as_mut_slice() {
                        visit(&mut arg.value);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        expr.for_each_child_mut(&mut |child| self.expr_sources(child, visit));
    }
}

/// Turns a call of `generator` into a call of its frame builder.
fn build(expr: &mut Expr, generator: &str) {
    if let ExprKind::Call { callee, .. } = &mut expr.kind {
        callee.kind = ExprKind::Name(format!("{FRAME_NEW_PREFIX}{generator}"));
    }
}

fn assignments(body: &[Stmt], visit: &mut dyn FnMut(&str, &Expr)) {
    let mut body = body.to_vec();
    for_each_assignment(&mut body, &mut |name, value| visit(name, value));
}

/// Visits each plain assignment to a name without a written type.
fn for_each_assignment(body: &mut Vec<Stmt>, visit: &mut dyn FnMut(&str, &mut Expr)) {
    for stmt in body {
        if let Stmt::Assign(assign) = stmt {
            if let (AssignTarget::Name(name), None, None) =
                (&assign.target, &assign.annotation, &assign.op)
            {
                visit(name, &mut assign.value);
            }
        }
        for_each_block(stmt, &mut |block| for_each_assignment(block, visit));
    }
}

/// `impl iter.Iterator[item] for` the frame class of `generator`:
///
/// ```text
/// def next(mut self) -> iter.Step[item]     # around __aura_advance
/// def collect(own self) -> list[item]:
///     mut source = self
///     mut items: list[item] = []
///     for value in source:
///         items.append(value)
///     return items
/// def count(own self) -> int64              # likewise
/// ```
///
/// The last two replace the trait's own, which ask `next` for each item.
pub(super) fn iterator_impl(generator: &str, item: &str, columns: &mut usize) -> Item {
    let span = Span::new(1, 1);
    let item_ty = key_type(item, span);
    let paired = tuple_parts(item)
        .is_some_and(|parts| parts.iter().all(|part| SCALARS.contains(&part.as_str())));
    let step_ty = TypeRef::named(
        format!("{ITER_ALIAS}.Step"),
        vec![item_ty.clone()],
        false,
        span,
    );
    let source = "source frame";
    let start = |receiver: &str| assign(source, name_expr(receiver, span), true, span);
    let each = |target: &str, body: Vec<Stmt>| {
        Stmt::For(ForStmt {
            target: BindingTarget::Name {
                name: target.to_string(),
                span,
            },
            iterable: name_expr(source, span),
            borrow_mode: None,
            contracts: Vec::new(),
            body,
            span,
        })
    };
    let with = |object: &str, method: &str, value: Expr| {
        let mut called = method_call(name_expr(object, span), method, span);
        if let ExprKind::Call { args, .. } = &mut called.kind {
            args.push(Argument {
                name: None,
                value,
                span,
            });
        }
        called
    };
    let one = Expr {
        kind: ExprKind::Int(1),
        span,
    };
    let zero = Expr {
        kind: ExprKind::Int(0),
        span,
    };
    let empty = Expr {
        kind: ExprKind::List(Vec::new()),
        span,
    };
    let list_ty = TypeRef::named("list", vec![item_ty.clone()], false, span);
    let mut items = assign("items", empty, true, span);
    if let Stmt::Assign(assign) = &mut items {
        assign.annotation = Some(list_ty.clone());
    }
    let next = if paired {
        paired_next(span)
    } else {
        step_wrapper(span)
    };
    let methods = [
        ("next", ReceiverKind::BorrowMut, step_ty, next),
        (
            "collect",
            ReceiverKind::Value,
            list_ty,
            vec![
                start("self"),
                items,
                each(
                    "value",
                    vec![Stmt::Expr(ExprStmt {
                        expr: with("items", "append", name_expr("value", span)),
                        span,
                        discarded: false,
                    })],
                ),
                ret(Some(name_expr("items", span)), span),
            ],
        ),
        (
            "count",
            ReceiverKind::Value,
            key_type("int64", span),
            vec![
                start("self"),
                assign("total", zero, true, span),
                each(
                    "_",
                    vec![assign(
                        "total",
                        with("total", "saturating_add", one),
                        false,
                        span,
                    )],
                ),
                ret(Some(name_expr("total", span)), span),
            ],
        ),
    ];
    let methods = methods
        .into_iter()
        .map(|(name, receiver, return_type, body)| {
            let mut body = body;
            renumber(&mut body, columns);
            FunctionDecl {
                public: false,
                name: name.to_string(),
                type_params: Vec::new(),
                type_param_bounds: std::collections::BTreeMap::new(),
                receiver: Some(receiver),
                params: Vec::new(),
                return_type,
                view_return: None,
                body,
                span: generated_span(span, columns),
                property: None,
                decorators: Vec::new(),
                proof: None,
                machine: None,
                doc: None,
                contracts: Vec::new(),
                spec: false,
                lemma: false,
                opaque: false,
                export: None,
                allowed_lints: Vec::new(),
            }
        })
        .collect();
    Item::Impl(crate::ast::ImplDecl {
        delegation: None,
        type_params: Vec::new(),
        type_param_bounds: std::collections::BTreeMap::new(),
        trait_name: format!("{ITER_ALIAS}.Iterator"),
        trait_args: vec![item_ty],
        for_type: TypeRef::named(
            format!("{FRAME_CLASS_PREFIX}{generator}"),
            Vec::new(),
            false,
            span,
        ),
        methods,
        span: generated_span(span, columns),
        derived: false,
        assoc_types: Vec::new(),
    })
}

/// `next` for a frame that keeps its item in fields:
///
/// ```text
/// if self.__aura_advance():
///     return iter.Step.Item(self.__aura_take())
/// return iter.Step.End
/// ```
fn paired_next(span: Span) -> Vec<Stmt> {
    let step = |field: &str| {
        super::iterator_fast::member(name_expr(ITER_ALIAS, span), "Step", span, field)
    };
    vec![
        Stmt::If(crate::ast::IfStmt {
            branches: vec![crate::ast::IfBranch {
                condition: method_call(name_expr("self", span), ADVANCE, span),
                body: vec![ret(
                    Some(call(
                        step("Item"),
                        vec![method_call(name_expr("self", span), TAKE, span)],
                        span,
                    )),
                    span,
                )],
                span,
            }],
            else_body: None,
            span,
        }),
        ret(Some(step("End")), span),
    ]
}
