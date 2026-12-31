//! Recovery is available only to the diagnostic loader. Its program is an
//! inventory for import resolution, never input to lowering or verification.

use super::{
    collect_binding_target_names, stmt_references_name, AssignTarget, BTreeSet, BlockFlow,
    Diagnostic, Expr, ExprKind, FunctionChecker, HashMap, Item, LocalBinding, Module,
    ModuleContext, Program, Rc, RefCell, Result, Stmt, Type,
};

#[derive(Default)]
pub(super) struct Recovery {
    limit: usize,
    errors: RefCell<Vec<Diagnostic>>,
    poisoned: BTreeSet<String>,
    failed_locals: Vec<(std::ops::Range<usize>, String)>,
}

impl Recovery {
    pub(super) fn reset(&self) {
        self.errors.borrow_mut().clear();
    }

    pub(super) fn map_errors(&self, map: impl Fn(Diagnostic) -> Diagnostic) {
        let found = self.errors.take();
        // A generated wrapper can move the same borrowed parameter as
        // its source body. Keep the source use and its related declaration.
        let borrows = found
            .iter()
            .filter(|error| error.code == "AU3002")
            .flat_map(|error| error.secondary_spans.iter().map(|related| related.span))
            .collect::<Vec<_>>();
        self.errors.replace(
            found
                .into_iter()
                .filter(|error| {
                    !(error.code == "AU3002"
                        && error.span.is_some_and(|span| borrows.contains(&span)))
                })
                .map(map)
                .collect(),
        );
    }

    fn record(&self, error: Diagnostic) {
        let mut errors = self.errors.borrow_mut();
        let key = |d: &Diagnostic| d.span.map(|span| (span.line, span.written().column));
        let index = errors.partition_point(|other| key(other) <= key(&error));
        if index < self.limit
            && !errors[..index]
                .iter()
                .rev()
                .take_while(|other| key(other) == key(&error))
                .any(|other| other.code == error.code && other.message == error.message)
        {
            errors.insert(index, error);
            errors.truncate(self.limit);
        }
    }
}

impl FunctionChecker<'_> {
    pub(super) fn recovering(mut self, recovery: Option<&Rc<Recovery>>) -> Self {
        self.recovery = recovery.cloned();
        self
    }

    pub(super) fn report(&self, result: Result<()>) -> Result<()> {
        if let Some(recovery) = &self.recovery {
            if let Err(error) = result {
                recovery.record(error);
            }
            Ok(())
        } else {
            result
        }
    }

    // Check only names in independent operands. Rechecking a whole call
    // without its expected type could invent inference and ownership errors.
    fn check_operand_names(
        &self,
        expr: &Expr,
        locals: &HashMap<String, LocalBinding>,
        recovery: &Recovery,
    ) {
        let visit = |child: &Expr| self.check_operand_names(child, locals, recovery);
        match &expr.kind {
            ExprKind::Name(name)
                if !recovery.poisoned.contains(name)
                    && !locals.contains_key(name)
                    && !recovery.failed_locals.iter().any(|(scope, failed)| {
                        scope.contains(&expr.span.line) && failed == name
                    }) =>
            {
                if let Err(error) = self.type_of_expr_without_move_state(expr, locals, None) {
                    if error.code == "AU2001" {
                        recovery.record(error);
                    }
                }
            }
            ExprKind::Binary { left, right, .. } => {
                visit(left);
                visit(right);
            }
            ExprKind::Call { args, .. } => {
                for arg in args {
                    visit(&arg.value);
                }
            }
            ExprKind::Group(inner) => visit(inner),
            ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().for_each(visit),
            _ => {}
        }
    }

    pub(super) fn check_block(
        &self,
        mut body: &[Stmt],
        locals: &mut HashMap<String, LocalBinding>,
        return_type: &Type,
        loop_depth: usize,
        allow_return: bool,
    ) -> Result<BlockFlow> {
        let Some(recovery) = &self.recovery else {
            return self.check_statements(
                body,
                locals,
                return_type,
                loop_depth,
                allow_return,
                None,
            );
        };
        let mut cursor = Cursor::default();
        loop {
            match self.check_statements(
                body,
                locals,
                return_type,
                loop_depth,
                allow_return,
                Some(&mut cursor),
            ) {
                Ok(flow) => return Ok(flow),
                Err(error) => {
                    let Some(stmt) = body.get(cursor.index) else {
                        return Err(error);
                    };
                    *locals = std::mem::take(&mut cursor.locals);
                    if error.code == "AU2001" {
                        let expr = match stmt {
                            Stmt::Assign(assign) => Some(&assign.value),
                            Stmt::Expr(expr) => Some(&expr.expr),
                            Stmt::Return(ret) => ret.value.as_ref(),
                            _ => None,
                        };
                        if let Some(expr) = expr {
                            self.check_operand_names(expr, locals, recovery);
                        }
                    }
                    let line = super::statement_span(stmt).line;
                    let reads_failed_local = recovery.failed_locals.iter().any(|(scope, name)| {
                        scope.contains(&line)
                            && !locals.contains_key(name)
                            && stmt_references_name(stmt, name)
                    });
                    if !reads_failed_local && !depends_on_error(stmt, locals, &recovery.poisoned) {
                        recovery.record(error);
                    }
                    poison_bindings(stmt, locals);
                    // A rejected return still terminates the block. Otherwise
                    // it produces a second, spurious missing-return error.
                    if matches!(stmt, Stmt::Return(_))
                        || (cursor.index + 1 == body.len()
                            && matches!(stmt, Stmt::Match(_) | Stmt::If(_) | Stmt::With(_)))
                    {
                        return Ok(BlockFlow::AlwaysReturns);
                    }
                    body = &body[cursor.index + 1..];
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Cursor {
    index: usize,
    locals: HashMap<String, LocalBinding>,
}

impl Cursor {
    pub(super) fn save(&mut self, index: usize, locals: &HashMap<String, LocalBinding>) {
        self.index = index;
        self.locals.clone_from(locals);
    }
}

// An unspellable nominal type keeps poison local to recovery. It cannot
// collide with source types or escape through a serialized interface.
const ERROR_TYPE: &str = "<error>";

fn depends_on_error(
    stmt: &Stmt,
    locals: &HashMap<String, LocalBinding>,
    poisoned: &BTreeSet<String>,
) -> bool {
    poisoned
        .iter()
        .any(|name| !locals.contains_key(name) && stmt_references_name(stmt, name))
        || locals.iter().any(|(name, binding)| {
            matches!(&binding.ty, Type::Named(tag, _) if tag == ERROR_TYPE)
                && stmt_references_name(stmt, name)
        })
}

fn poison_bindings(stmt: &Stmt, locals: &mut HashMap<String, LocalBinding>) {
    let mut names = BTreeSet::new();
    match stmt {
        Stmt::Assign(assign) => {
            if let AssignTarget::Name(name) = &assign.target {
                names.insert(name.clone());
            }
        }
        Stmt::View(view) => {
            names.insert(view.name.clone());
        }
        Stmt::Destructure(binding) => collect_binding_target_names(&binding.target, &mut names),
        _ => {}
    }
    for name in names {
        if name != "_" {
            locals.entry(name).or_insert_with(|| {
                let mut binding =
                    LocalBinding::local_function(Type::Named(ERROR_TYPE.into(), Vec::new()));
                binding.local_function = None;
                binding
            });
        }
    }
}

pub(crate) fn collect(
    mut module: Module,
    mut context: ModuleContext,
    freestanding: bool,
    mut poisoned: BTreeSet<String>,
    failed_locals: Vec<(std::ops::Range<usize>, String)>,
    errors: &mut Vec<Diagnostic>,
    limit: usize,
) -> Result<Program> {
    if poisoned.is_empty() {
        // Use the normal checker for valid modules, including optimized
        // iterator forms. Revisit only modules that need recovery.
        match super::check_with_profile(
            module.clone(),
            context.clone(),
            freestanding,
            super::CheckedFor::Errors,
        ) {
            Ok(program) => return Ok(program),
            Err(error)
                if module.asm_span.is_some()
                    || (!freestanding && module.constants.iter().any(|decl| decl.mutable)) =>
            {
                return Err(error)
            }
            Err(_) => {}
        }
    }
    if freestanding {
        module.use_freestanding_c_layout();
    }
    let mut rejected_impls = BTreeSet::new();
    loop {
        let recovery = Rc::new(Recovery {
            limit,
            poisoned,
            failed_locals: failed_locals.clone(),
            ..Default::default()
        });
        let result = super::program::check_pipeline(
            module.clone(),
            context.clone(),
            Some(&recovery),
            super::CheckedFor::Errors,
        );
        let mut found = recovery.errors.take();
        found.retain(|diagnostic| !rejected_impls.contains(&diagnostic.message));
        poisoned = recovery.poisoned.clone();
        if let Some(name) = result
            .as_ref()
            .err()
            .into_iter()
            .chain(&found)
            .find_map(|error| super::prelude::missing_name(error, &module, &context))
        {
            super::prelude::import_name(&mut module, &mut context, name)?;
            continue;
        }
        match result {
            Ok(program) => {
                errors.append(&mut found);
                return Ok(program);
            }
            Err(error) => {
                // A failed declaration cannot contribute a usable signature.
                // Remove it from the next inventory and poison its users.
                let dependent = error.code == "AU2001"
                    && error
                        .message
                        .split('`')
                        .nth(1)
                        .is_some_and(|name| poisoned.contains(name));
                if errors.len() + 1 >= limit
                    || !discard_declaration(&mut module, &error, &mut poisoned, &mut rejected_impls)
                {
                    errors.append(&mut found);
                    return Err(error);
                }
                if !dependent {
                    errors.push(error);
                }
            }
        }
    }
}

fn discard_declaration(
    module: &mut Module,
    error: &Diagnostic,
    poisoned: &mut BTreeSet<String>,
    rejected_impls: &mut BTreeSet<String>,
) -> bool {
    let Some(span) = error.span else {
        return false;
    };
    let position = |item: &Item| match item {
        Item::Function(f) => f
            .decorators
            .first()
            .map_or(f.span, |decorator| decorator.span),
        Item::Class(c) => c.span,
        Item::Enum(e) => e.span,
        Item::Trait(t) => t.span,
        Item::Impl(i) => i.span,
        Item::TypeAlias(a) => a.span,
        Item::ExternFunction(f) => f.span,
        Item::ExternOpaqueClass(c) => c.span,
    };
    if let Some(index) = module
        .constants
        .iter()
        .position(|c| c.span.line == span.line)
    {
        poisoned.insert(module.constants.remove(index).name);
        return true;
    }
    let Some(index) = module
        .items
        .iter()
        .rposition(|item| position(item).line <= span.line)
    else {
        return false;
    };
    // A derivation error labels the unsupported field or variant. The
    // enclosing type is still usable. Retry without the requested derive.
    let index = if error.code == "AU2046"
        && matches!(module.items[index], Item::Class(_) | Item::Enum(_))
    {
        let name = module.items[index].name();
        module.items.iter().position(|item| {
            matches!(item, Item::Impl(decl) if decl.derived && decl.for_type.named_parts().is_some_and(|(target, _)| target == name))
        }).unwrap_or(index)
    } else {
        index
    };
    let item = module.items.remove(index);
    // Removing a malformed implementation can make a previously valid
    // use of exactly that trait appear to have no implementation.
    if let Item::Impl(decl) = &item {
        let target = match &decl.for_type.kind {
            crate::ast::TypeRefKind::Tuple(parts) => parts
                .iter()
                .map(super::iterator_fast::type_key)
                .collect::<Option<Vec<_>>>()
                .map(|names| format!("({})", names.join(", "))),
            _ => super::iterator_fast::type_key(&decl.for_type),
        };
        if let Some(target) = target {
            rejected_impls.insert(format!(
                "type `{target}` does not implement trait `{}`",
                decl.trait_name
            ));
            for method in &decl.methods {
                rejected_impls.insert(format!(
                    "unsupported method call `{}` on `{target}`",
                    method.name
                ));
            }
        }
    }
    if !matches!(item, Item::Impl(_))
        && !module.items.iter().any(|other| other.name() == item.name())
    {
        poisoned.insert(item.name().to_owned());
    }
    true
}
