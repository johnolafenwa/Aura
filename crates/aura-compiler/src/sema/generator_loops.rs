//! Folds generator expressions into the loops that consume them (ADR-0404).
//!
//! ```text
//! for v in (element for target in source if condition):
//!     body
//! ```
//!
//! becomes
//!
//! ```text
//! for target in source:
//!     if condition:
//!         v = element
//!         body
//! ```
//!
//! A generator held in a variable that is read once, by a `for` loop or a
//! builtin of the same block, first moves to where it is read. Both need a
//! generator that reads only locals nothing can change, so that computing
//! an item later, or reading the source in place, gives the same item. The
//! checker records which generators qualify (see
//! `FunctionChecker::note_foldable`), and the caller checks the result and
//! falls back to the lazy form.

use super::generator_exprs::{joined_filters, Spans};
use super::iterator_loops::{EagerForm, LoopSite};
use crate::ast::{
    AssignStmt, AssignTarget, BindingTarget, ClosureBody, ComprehensionOutput, Expr, ExprKind,
    IfBranch, IfStmt, Item, Module, Stmt,
};
use std::collections::BTreeMap;

/// What the checker learned about the generators of a module.
#[derive(Clone, Debug, Default)]
pub(super) struct Candidates {
    /// Generators written directly as a builtin's argument.
    pub(super) forms: BTreeMap<LoopSite, EagerForm>,
    /// Generators that read only fixed locals, and whether a bare target
    /// must be cloned.
    pub(super) foldable: BTreeMap<LoopSite, bool>,
    /// Names written directly as a builtin's argument.
    pub(super) consumers: BTreeMap<LoopSite, EagerForm>,
}

impl Candidates {
    pub(super) fn is_empty(&self) -> bool {
        self.forms.is_empty() && self.foldable.is_empty()
    }

    pub(super) fn merge(&mut self, other: Candidates) {
        for (site, form) in other.forms {
            self.forms.entry(site).or_insert(form);
        }
        for (site, clone) in other.foldable {
            self.foldable.entry(site).or_insert(clone);
        }
        for (site, form) in other.consumers {
            self.consumers.entry(site).or_insert(form);
        }
    }

    /// Leaves the last generator that starts at or before `site` lazy.
    pub(super) fn give_up_at(&mut self, site: LoopSite) -> bool {
        let last = |keys: Option<&LoopSite>| keys.copied();
        let form = last(self.forms.range(..=site).next_back().map(|(site, _)| site));
        let fold = last(
            self.foldable
                .range(..=site)
                .next_back()
                .map(|(site, _)| site),
        );
        let Some(site) = form.max(fold) else {
            return false;
        };
        self.forms.remove(&site);
        self.foldable.remove(&site);
        true
    }
}

/// Folds the generators of `module` that qualify. A generator moved into a
/// builtin's argument is added to `candidates.forms`. Returns how many loops
/// and variables changed.
pub(super) fn fold(module: &mut Module, candidates: &mut Candidates) -> usize {
    let mut folder = Folder {
        candidates,
        count: 0,
    };
    for item in &mut module.items {
        match item {
            Item::Function(function) => folder.function(&mut function.body),
            Item::Class(class) => {
                for method in &mut class.methods {
                    folder.function(&mut method.body);
                }
            }
            Item::Trait(decl) => {
                for method in &mut decl.methods {
                    folder.function(&mut method.body);
                }
            }
            Item::Impl(decl) => {
                for method in &mut decl.methods {
                    folder.function(&mut method.body);
                }
            }
            Item::TypeAlias(_)
            | Item::Enum(_)
            | Item::ExternFunction(_)
            | Item::ExternOpaqueClass(_) => {}
        }
    }
    folder.count
}

struct Folder<'a> {
    candidates: &'a mut Candidates,
    count: usize,
}

impl Folder<'_> {
    fn function(&mut self, body: &mut Vec<Stmt>) {
        let mut uses = BTreeMap::new();
        count_names(body, &mut uses);
        self.block(body, &uses);
    }

    fn block(&mut self, body: &mut Vec<Stmt>, uses: &BTreeMap<String, NameUses>) {
        self.move_stored(body, uses);
        for stmt in body {
            self.fold_loop(stmt);
            for_each_block(stmt, &mut |block| self.block(block, uses));
        }
    }

    /// Whether `expr` is a generator expression recorded as foldable.
    fn foldable(&self, expr: &Expr) -> Option<bool> {
        matches!(
            &expr.kind,
            ExprKind::Comprehension {
                output: ComprehensionOutput::Generator(_),
                ..
            }
        )
        .then(|| self.candidates.foldable.get(&site(expr)).copied())
        .flatten()
    }

    /// Moves each generator held in a variable to its one reader in `body`.
    fn move_stored(&mut self, body: &mut Vec<Stmt>, uses: &BTreeMap<String, NameUses>) {
        let mut index = 0;
        while index < body.len() {
            let (before, after) = body.split_at_mut(index + 1);
            let stored = match &before[index] {
                Stmt::Assign(AssignStmt {
                    target: AssignTarget::Name(name),
                    annotation: None,
                    op: None,
                    value,
                    ..
                }) if self.foldable(value).is_some()
                    && reads_at_no_cost(value)
                    && uses.get(name).is_some_and(|uses| {
                        uses.assigned == 1 && uses.read == 1 && uses.bound == 0
                    }) =>
                {
                    Some((name.clone(), value.clone()))
                }
                _ => None,
            };
            let moved = stored.is_some_and(|(name, value)| {
                after
                    .iter_mut()
                    .any(|stmt| self.replace_reader(stmt, &name, &value))
            });
            if moved {
                body.remove(index);
                self.count += 1;
            } else {
                index += 1;
            }
        }
    }

    fn replace_reader(&mut self, stmt: &mut Stmt, name: &str, value: &Expr) -> bool {
        match stmt {
            Stmt::For(for_stmt) if is_name(&for_stmt.iterable, name) => {
                for_stmt.iterable = value.clone();
                true
            }
            // A condition a loop evaluates again reads the variable again.
            Stmt::While(_) => false,
            _ => {
                let mut found = false;
                stmt.for_each_own_expr_mut(&mut |expr| {
                    found = found || self.replace_argument(expr, name, value);
                });
                found
            }
        }
    }

    fn replace_argument(&mut self, expr: &mut Expr, name: &str, value: &Expr) -> bool {
        match &mut expr.kind {
            ExprKind::Lambda { .. } | ExprKind::Comprehension { .. } => return false,
            ExprKind::Call { args, .. } => {
                if let Some(arg) = args.iter_mut().find(|arg| is_name(&arg.value, name)) {
                    let Some(form) = self.candidates.consumers.get(&site(&arg.value)) else {
                        return false;
                    };
                    self.candidates.forms.insert(site(value), *form);
                    arg.value = value.clone();
                    return true;
                }
            }
            _ => {}
        }
        let mut found = false;
        expr.for_each_child_mut(&mut |child| {
            found = found || self.replace_argument(child, name, value);
        });
        found
    }

    /// Folds a generator a `for` loop reads into the loop.
    fn fold_loop(&mut self, stmt: &mut Stmt) {
        let Stmt::For(for_stmt) = stmt else {
            return;
        };
        let Some(clone) = self.foldable(&for_stmt.iterable) else {
            return;
        };
        let BindingTarget::Name {
            name: item,
            span: item_span,
        } = &for_stmt.target
        else {
            return;
        };
        if item == "_" || for_stmt.borrow_mode.is_some() || !for_stmt.contracts.is_empty() {
            return;
        }
        let span = for_stmt.iterable.span;
        let ExprKind::Comprehension {
            output: ComprehensionOutput::Generator(element),
            clauses,
        } = &for_stmt.iterable.kind
        else {
            return;
        };
        let [clause] = clauses.as_slice() else {
            return;
        };
        let mut clause = clause.clone();
        let mut element = (**element).clone();
        // The target now shares the body's scope.
        let mut names = Vec::new();
        target_names(&clause.target, &mut names);
        let mut uses = BTreeMap::new();
        count_names(&for_stmt.body, &mut uses);
        for name in names {
            if name != *item && !uses.contains_key(&name) {
                continue;
            }
            let fresh = format!("__aura_{name}_{}_{}", span.line, span.column);
            rename_target(&mut clause.target, &name, &fresh);
            rename(&mut element, &name, &fresh);
            for filter in &mut clause.filters {
                rename(filter, &name, &fresh);
            }
        }
        let mut spans = Spans::new(span);
        let element =
            super::generator_exprs::owned_element(element, &clause.target, clone, &mut spans);
        let mut body = vec![Stmt::Assign(AssignStmt {
            member_span: None,
            mutable: false,
            target: AssignTarget::Name(item.clone()),
            annotation: None,
            op: None,
            span: *item_span,
            value: element,
        })];
        body.append(&mut for_stmt.body);
        if let Some(condition) = joined_filters(clause.filters) {
            let span = spans.fresh();
            body = vec![Stmt::If(IfStmt {
                branches: vec![IfBranch {
                    condition,
                    body,
                    span,
                }],
                else_body: None,
                span,
            })];
        }
        for_stmt.target = clause.target;
        for_stmt.iterable = clause.iterable;
        for_stmt.body = body;
        self.count += 1;
    }
}

fn site(expr: &Expr) -> LoopSite {
    (expr.span.line, expr.span.column)
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(&expr.kind, ExprKind::Name(found) if found == name)
}

/// Whether the source of the generator expression `value` is a place or a
/// `range` of names and literals, which can be read later instead.
fn reads_at_no_cost(value: &Expr) -> bool {
    fn place(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Name(_) => true,
            ExprKind::Member { object, .. } => place(object),
            _ => false,
        }
    }
    let ExprKind::Comprehension { clauses, .. } = &value.kind else {
        return false;
    };
    clauses.iter().all(|clause| match &clause.iterable.kind {
        ExprKind::Call { callee, args } => {
            is_name(callee, "range")
                && args
                    .iter()
                    .all(|arg| matches!(arg.value.kind, ExprKind::Name(_) | ExprKind::Int(_)))
        }
        _ => place(&clause.iterable),
    })
}

/// How often a function body assigns, binds and reads one name.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct NameUses {
    pub(super) assigned: usize,
    pub(super) bound: usize,
    pub(super) read: usize,
}

pub(super) fn target_names(target: &BindingTarget, names: &mut Vec<String>) {
    match target {
        BindingTarget::Name { name, .. } | BindingTarget::Rest { name, .. } => {
            names.push(name.clone());
        }
        BindingTarget::Tuple { elements, .. } => {
            for element in elements {
                target_names(element, names);
            }
        }
    }
}

fn rename_target(target: &mut BindingTarget, from: &str, to: &str) {
    match target {
        BindingTarget::Name { name, .. } | BindingTarget::Rest { name, .. } => {
            if name == from {
                *name = to.to_string();
            }
        }
        BindingTarget::Tuple { elements, .. } => {
            for element in elements {
                rename_target(element, from, to);
            }
        }
    }
}

/// Renames the reads of a generator's target. Nothing inside a foldable
/// generator binds the name again, because a binding cannot shadow another.
pub(super) fn rename(expr: &mut Expr, from: &str, to: &str) {
    if let ExprKind::Name(name) = &mut expr.kind {
        if name == from {
            *name = to.to_string();
        }
    }
    expr.for_each_child_mut(&mut |child| rename(child, from, to));
}

/// Counts the names in `body`. Names a pattern, a `with` or a `view` binds
/// matter only when something reads them, and those reads are counted.
pub(super) fn count_names(body: &[Stmt], uses: &mut BTreeMap<String, NameUses>) {
    fn expr(value: &mut Expr, uses: &mut BTreeMap<String, NameUses>) {
        if let ExprKind::Name(name) = &value.kind {
            uses.entry(name.clone()).or_default().read += 1;
        }
        if let ExprKind::Lambda {
            body: ClosureBody::Function { statements, .. },
            ..
        } = &value.kind
        {
            count_names(statements, uses);
        }
        value.for_each_child_mut(&mut |child| expr(child, uses));
    }
    for stmt in body {
        let mut stmt = stmt.clone();
        let mut bound = Vec::new();
        match &stmt {
            Stmt::Assign(assign) => {
                if let AssignTarget::Name(name) = &assign.target {
                    uses.entry(name.clone()).or_default().assigned += 1;
                }
            }
            Stmt::For(for_stmt) => target_names(&for_stmt.target, &mut bound),
            Stmt::Destructure(destructure) => target_names(&destructure.target, &mut bound),
            _ => {}
        }
        for name in bound {
            uses.entry(name).or_default().bound += 1;
        }
        stmt.for_each_own_expr_mut(&mut |value| expr(value, uses));
        for_each_block(&mut stmt, &mut |block| count_names(block, uses));
    }
}

pub(super) fn for_each_block(stmt: &mut Stmt, visit: &mut dyn FnMut(&mut Vec<Stmt>)) {
    match stmt {
        Stmt::If(if_stmt) => {
            for branch in &mut if_stmt.branches {
                visit(&mut branch.body);
            }
            if let Some(body) = &mut if_stmt.else_body {
                visit(body);
            }
        }
        Stmt::Match(match_stmt) => {
            for arm in &mut match_stmt.arms {
                visit(&mut arm.body);
            }
        }
        Stmt::For(for_stmt) => visit(&mut for_stmt.body),
        Stmt::With(with) => visit(&mut with.body),
        Stmt::While(while_stmt) => visit(&mut while_stmt.body),
        Stmt::Assign(_)
        | Stmt::View(_)
        | Stmt::Destructure(_)
        | Stmt::Pass(_)
        | Stmt::Assert(_)
        | Stmt::Return(_)
        | Stmt::Break(_)
        | Stmt::Continue(_)
        | Stmt::Expr(_) => {}
    }
}
