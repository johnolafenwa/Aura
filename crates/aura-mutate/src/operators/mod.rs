use crate::source::Source;
use aura_compiler::{
    ast::{
        AssignTarget, ClosureBody, ComprehensionOutput, Expr, ExprKind, FunctionDecl, Item, Module,
        Param, Stmt,
    },
    Span,
};
use std::ops::Range;

mod arithmetic;
mod boolean;
mod comparisons;
mod constant_result;
mod drop_statement;
mod off_by_one;
mod swap_operands;

pub const OPERATOR_IDS: &[&str] = &[
    comparisons::ID,
    off_by_one::ID,
    arithmetic::ID,
    boolean::ID,
    drop_statement::ID,
    swap_operands::ID,
    constant_result::ID,
];

type Visitor = fn(&Site<'_>, &mut Edits<'_>);

const VISITORS: [Visitor; 7] = [
    comparisons::visit,
    off_by_one::visit,
    arithmetic::visit,
    boolean::visit,
    drop_statement::visit,
    swap_operands::visit,
    constant_result::visit,
];

pub(crate) enum Site<'a> {
    Expr(&'a Expr),
    Condition(&'a Expr),
    Index(&'a Expr),
    Stmt(&'a Stmt),
}

pub(crate) struct Edit {
    pub operator: &'static str,
    pub range: Range<usize>,
    pub replacement: String,
}

pub(crate) struct Edits<'a> {
    source: &'a Source<'a>,
    module: &'a Module,
    function: &'a FunctionDecl,
    operator: &'static str,
    edits: Vec<Edit>,
}

impl Edits<'_> {
    pub(crate) fn source(&self) -> &str {
        self.source.text()
    }

    pub(crate) fn text(&self, range: Range<usize>) -> &str {
        &self.source()[range]
    }

    pub(crate) fn expression(&self, expr: &Expr) -> Option<Range<usize>> {
        self.source.expression(expr)
    }

    pub(crate) fn binary_operator(
        &self,
        left: &Expr,
        right: &Expr,
        spelling: &str,
    ) -> Option<Range<usize>> {
        self.source.binary_operator(left, right, spelling)
    }

    pub(crate) fn statement(&self, stmt: &Stmt) -> Option<Range<usize>> {
        self.source.statement(stmt)
    }

    pub(crate) fn token(&self, span: Span) -> Option<Range<usize>> {
        self.source.token(span)
    }

    pub(crate) fn function(&self) -> &FunctionDecl {
        self.function
    }

    pub(crate) fn callee_parameters(&self, callee: &Expr) -> Option<&[Param]> {
        let ExprKind::Name(name) = &callee.kind else {
            return None;
        };
        if self.function.params.iter().any(|param| param.name == *name) {
            return None;
        }
        self.module.items.iter().find_map(|item| match item {
            Item::Function(function) if function.name == *name => Some(function.params.as_slice()),
            Item::ExternFunction(function) if function.name == *name => {
                Some(function.params.as_slice())
            }
            _ => None,
        })
    }

    pub(crate) fn replace(&mut self, range: Range<usize>, replacement: impl Into<String>) {
        let replacement = replacement.into();
        if self
            .source()
            .get(range.clone())
            .is_some_and(|original| original != replacement)
        {
            self.edits.push(Edit {
                operator: self.operator,
                range,
                replacement,
            });
        }
    }
}

pub(crate) fn collect(
    source: &Source<'_>,
    module: &Module,
    function: &FunctionDecl,
    operators: &[String],
) -> Vec<Edit> {
    let visitors: Vec<_> = OPERATOR_IDS
        .iter()
        .copied()
        .zip(VISITORS)
        .filter(|(id, _)| operators.is_empty() || operators.iter().any(|operator| operator == id))
        .collect();
    let mut edits = Edits {
        source,
        module,
        function,
        operator: "",
        edits: Vec::new(),
    };
    let mut emit = |site: Site<'_>| {
        for (id, visit) in &visitors {
            edits.operator = id;
            visit(&site, &mut edits);
        }
    };
    for stmt in &function.body {
        walk_stmt(stmt, false, &mut emit);
    }
    edits.edits
}

pub(crate) fn has_loop_contract(body: &[Stmt]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::While(stmt) => !stmt.contracts.is_empty() || has_loop_contract(&stmt.body),
        Stmt::For(stmt) => !stmt.contracts.is_empty() || has_loop_contract(&stmt.body),
        Stmt::If(stmt) => {
            stmt.branches
                .iter()
                .any(|branch| has_loop_contract(&branch.body))
                || stmt.else_body.as_deref().is_some_and(has_loop_contract)
        }
        Stmt::Match(stmt) => stmt.arms.iter().any(|arm| has_loop_contract(&arm.body)),
        Stmt::With(stmt) => has_loop_contract(&stmt.body),
        _ => false,
    })
}

pub(crate) fn mentions_result(expr: &Expr) -> bool {
    let mut found = false;
    walk_expr(expr, false, &mut |site| {
        if let Site::Expr(expr) = site {
            found |= matches!(&expr.kind, ExprKind::Name(name) if name == "result");
        }
    });
    found
}

fn walk_stmt(stmt: &Stmt, local_function: bool, emit: &mut dyn FnMut(Site<'_>)) {
    // Ghost initializers are executable only in proofs.
    if let Stmt::Assign(assign) = stmt {
        if matches!(&assign.target, AssignTarget::Name(name) if name.starts_with("ghost ")) {
            return;
        }
    }
    // The outer function's signature cannot determine the type of a
    // local function's return value.
    if !local_function || !matches!(stmt, Stmt::Return(_)) {
        emit(Site::Stmt(stmt));
    }
    match stmt {
        Stmt::Assign(stmt) => {
            match &stmt.target {
                AssignTarget::Name(_) => {}
                AssignTarget::Member { object, .. } => walk_expr(object, local_function, emit),
                AssignTarget::Index { object, index } => {
                    walk_expr(object, local_function, emit);
                    walk_index(index, local_function, emit);
                }
            }
            walk_expr(&stmt.value, local_function, emit);
        }
        Stmt::View(stmt) => walk_expr(&stmt.source, local_function, emit),
        Stmt::Destructure(stmt) => walk_expr(&stmt.value, local_function, emit),
        Stmt::Return(stmt) => {
            if let Some(value) = &stmt.value {
                walk_expr(value, local_function, emit);
            }
        }
        Stmt::If(stmt) => {
            for branch in &stmt.branches {
                walk_condition(&branch.condition, local_function, emit);
                for stmt in &branch.body {
                    walk_stmt(stmt, local_function, emit);
                }
            }
            for stmt in stmt.else_body.as_deref().unwrap_or_default() {
                walk_stmt(stmt, local_function, emit);
            }
        }
        Stmt::Match(stmt) => {
            walk_expr(&stmt.scrutinee, local_function, emit);
            for arm in &stmt.arms {
                if let Some(guard) = &arm.guard {
                    walk_condition(guard, local_function, emit);
                }
                for stmt in &arm.body {
                    walk_stmt(stmt, local_function, emit);
                }
            }
        }
        Stmt::For(stmt) => {
            walk_expr(&stmt.iterable, local_function, emit);
            for stmt in &stmt.body {
                walk_stmt(stmt, local_function, emit);
            }
        }
        Stmt::With(stmt) => {
            walk_expr(&stmt.value, local_function, emit);
            for stmt in &stmt.body {
                walk_stmt(stmt, local_function, emit);
            }
        }
        Stmt::While(stmt) => {
            walk_condition(&stmt.condition, local_function, emit);
            for stmt in &stmt.body {
                walk_stmt(stmt, local_function, emit);
            }
        }
        Stmt::Expr(stmt) => walk_expr(&stmt.expr, local_function, emit),
        Stmt::Assert(_) | Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
    }
}

fn walk_condition(expr: &Expr, local_function: bool, emit: &mut dyn FnMut(Site<'_>)) {
    emit(Site::Condition(expr));
    walk_expr(expr, local_function, emit);
}

fn walk_index(expr: &Expr, local_function: bool, emit: &mut dyn FnMut(Site<'_>)) {
    if let ExprKind::Tuple(coordinates) = &expr.kind {
        for coordinate in coordinates {
            emit(Site::Index(coordinate));
        }
    } else {
        emit(Site::Index(expr));
    }
    walk_expr(expr, local_function, emit);
}

fn walk_expr(expr: &Expr, local_function: bool, emit: &mut dyn FnMut(Site<'_>)) {
    emit(Site::Expr(expr));
    match &expr.kind {
        ExprKind::Name(_)
        | ExprKind::Int(_)
        | ExprKind::DurationNanos(_)
        | ExprKind::BuiltinOmitted
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::String(_)
        | ExprKind::FString(_) => {}
        ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
            for item in items {
                walk_expr(item, local_function, emit);
            }
        }
        ExprKind::Map(entries) => {
            for entry in entries {
                walk_expr(&entry.key, local_function, emit);
                walk_expr(&entry.value, local_function, emit);
            }
        }
        ExprKind::Comprehension { output, clauses } => {
            match output {
                ComprehensionOutput::List(item)
                | ComprehensionOutput::Set(item)
                | ComprehensionOutput::Generator(item) => {
                    walk_expr(item, local_function, emit);
                }
                ComprehensionOutput::Map { key, value } => {
                    walk_expr(key, local_function, emit);
                    walk_expr(value, local_function, emit);
                }
            }
            for clause in clauses {
                walk_expr(&clause.iterable, local_function, emit);
                for filter in &clause.filters {
                    walk_condition(filter, local_function, emit);
                }
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Cast { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Specialize { expr, .. }
        | ExprKind::Group(expr)
        | ExprKind::Member { object: expr, .. }
        | ExprKind::IsNone { value: expr, .. } => {
            walk_expr(expr, local_function, emit);
        }
        ExprKind::Binary { left, right, .. }
        | ExprKind::Membership {
            value: left,
            container: right,
            ..
        } => {
            walk_expr(left, local_function, emit);
            walk_expr(right, local_function, emit);
        }
        ExprKind::Conditional {
            then_expr,
            condition,
            else_expr,
        } => {
            walk_expr(then_expr, local_function, emit);
            walk_condition(condition, local_function, emit);
            walk_expr(else_expr, local_function, emit);
        }
        ExprKind::Lambda { body, .. } => match body {
            ClosureBody::Expression(value) => walk_expr(value, true, emit),
            ClosureBody::Function { statements, .. } => {
                for stmt in statements {
                    walk_stmt(stmt, true, emit);
                }
            }
        },
        ExprKind::Call { callee, args } => {
            walk_expr(callee, local_function, emit);
            for arg in args {
                walk_expr(&arg.value, local_function, emit);
            }
        }
        ExprKind::Index { object, index } => {
            walk_expr(object, local_function, emit);
            walk_index(index, local_function, emit);
        }
        ExprKind::Slice {
            object, start, end, ..
        } => {
            walk_expr(object, local_function, emit);
            for endpoint in [start, end].into_iter().flatten() {
                walk_index(endpoint, local_function, emit);
            }
        }
        ExprKind::Match {
            scrutinee, arms, ..
        } => {
            walk_expr(scrutinee, local_function, emit);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    walk_condition(guard, local_function, emit);
                }
                walk_expr(&arm.value, local_function, emit);
            }
        }
        ExprKind::CompareChain { first, links } => {
            walk_expr(first, local_function, emit);
            for link in links {
                walk_expr(&link.operand, local_function, emit);
            }
        }
    }
}
