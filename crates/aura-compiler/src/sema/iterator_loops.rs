//! `for` loops over user iterators (Batch 9 step 9b).
//!
//! A `for` loop whose source implements the builtin `iter.Iterator[T]`
//! trait is spelled with the protocol's own calls. The checker learns that a
//! loop iterates a user iterator only once it knows the source's type, so it
//! records the loop's source position, the module is rewritten, and the
//! module is checked again, as for property reads. The bare form
//!
//! ```text
//! for target in source:
//!     body
//! ```
//!
//! becomes
//!
//! ```text
//! mut <iterator L:C> = source
//! while true:
//!     match own <iterator L:C>.next():
//!         case Item(target):
//!             body
//!         case _:
//!             break
//! ```
//!
//! and `for target in mut place:` calls `place.next()` directly, so the loop
//! borrows the iterator and leaves it usable afterwards. The hidden local's
//! name contains a space, so no source program can name it. Every later
//! phase, including ownership analysis and both backends, sees ordinary
//! statements.

use super::generator_exprs::GeneratorSource;
use super::generator_loops::Candidates;
use super::iterator_ends::{EndPlan, EndSite, HeldPlan};
use super::iterator_pipelines::{Pipeline, Protocol, Writer};
use super::program::CheckedFor;
use super::{
    BTreeMap, BTreeSet, Diagnostic, Expr, ExprKind, FunctionChecker, Item, Module, ModuleContext,
    ReceiverKind, Result, Stmt, Type,
};
use crate::ast::{
    AssertStmt, AssignStmt, AssignTarget, BindingTarget, BreakStmt, ForStmt, MatchArm, MatchStmt,
    Pattern, RestPattern, TuplePattern, VariantPattern, WhileStmt,
};
use std::cell::RefCell;
use std::collections::HashMap;

/// The module and name of the builtin iteration trait.
pub(crate) const ITER_MODULE: &str = "iter";
pub(crate) const ITERATOR_TRAIT: &str = "Iterator";
pub(crate) const ITERATOR_NEXT: &str = "next";
/// The `Iterator[T]` default method that drains an iterator into a list.
pub(crate) const ITERATOR_COLLECT: &str = "collect";
/// The builtin trait for values that turn into an iterator, and its method.
pub(crate) const INTO_ITERATOR_TRAIT: &str = "IntoIterator";
pub(crate) const INTO_ITERATOR_METHOD: &str = "into_iter";

/// The builtin types a `for` loop, a comprehension, `enumerate`, and `zip`
/// read directly. An `IntoIterator` implementation never replaces that loop.
const BUILTIN_LOOP_SOURCES: [&str; 5] = ["list", "set", "Span", "Range", "Queue"];

/// A source position: line and column of the `for` statement.
pub(super) type LoopSite = (usize, usize);

#[derive(Default)]
struct LoopState {
    /// The module this check belongs to. An importer also checks the method
    /// bodies of imported classes, which carry their own module's loops.
    module: String,
    discovered: BTreeSet<LoopSite>,
    /// `for` loops over `enumerate(...)` or `zip(...)` of user iterators.
    lockstep: BTreeMap<LoopSite, Vec<Pipeline>>,
    /// Loop and comprehension sources that implement `IntoIterator`.
    into_iter: BTreeSet<LoopSite>,
    /// Discovered loops that can read their source without a boxed `Step`
    /// for each item (see `iterator_pipelines.rs`).
    fast: BTreeMap<LoopSite, Pipeline>,
    /// Generator expressions and how each reads its source.
    generators: BTreeMap<LoopSite, GeneratorSource>,
    /// Generator expressions passed straight to the builtin `any` or `all`.
    reducers: BTreeMap<LoopSite, String>,
    /// Iterator arguments of builtin reductions, collected into lists.
    collected: BTreeSet<LoopSite>,
    /// Generator expressions that can run as the loop that consumes them.
    candidates: Candidates,
    /// The types of the iterators the check has seen, by the address and
    /// position of their expressions.
    iterators: HashMap<(usize, LoopSite), Type>,
    /// Calls that read an iterator to its end (see `iterator_ends.rs`).
    ends: BTreeMap<EndSite, EndPlan>,
    /// Chains of adapter calls that can move out of a variable.
    held: BTreeMap<EndSite, HeldPlan>,
    /// Calls of `next` that can be split into its two halves.
    split: BTreeMap<EndSite, Protocol>,
    /// Frame builders of other modules, by the name loops call them here.
    builders: BTreeMap<String, super::FunctionInfo>,
}

/// The loop a builtin's generator expression argument can become (ADR-0404).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EagerForm {
    /// `sum`, `min`, `max`, `any` and `all` fold the items in one loop.
    Reduction,
    /// `list`, `sorted` and `reversed` read a list comprehension.
    List,
}

thread_local! {
    static LOOP_STATE: RefCell<Vec<LoopState>> = const { RefCell::new(Vec::new()) };
}

fn site(span: crate::diag::Span) -> LoopSite {
    (span.line, span.column)
}

/// The name of the hidden local that owns a consumed iterator.
fn hidden_iterator_name(span: crate::diag::Span) -> String {
    format!("iterator {}:{}", span.line, span.column)
}

/// Checks a module, rewriting `for` loops over user iterators and generator
/// expressions.
///
/// The lazy form of a generator expression decides whether the program is
/// valid. A valid program is then checked again with the generators a
/// builtin reads at once written as loops. A generator whose loop form does
/// not check keeps its lazy form. A check for errors has no second check.
pub(super) fn check_with_iterator_loops(
    module: Module,
    context: ModuleContext,
    checked_for: CheckedFor,
    check: impl Fn(Module, ModuleContext) -> Result<super::Program>,
) -> Result<super::Program> {
    let mut candidates = Candidates::default();
    let mut found = GeneratorUses::default();
    let lazy = check_rewritten(
        module.clone(),
        context.clone(),
        &check,
        &mut candidates,
        &mut found,
        checked_for,
    )?;
    while checked_for == CheckedFor::Build && !candidates.is_empty() {
        let mut folded = module.clone();
        let mut chosen = candidates.clone();
        let count = super::generator_loops::fold(&mut folded, &mut chosen);
        if count == 0 && chosen.forms.is_empty() {
            break;
        }
        // The first pass found how each generator reads its source, so this
        // pass starts from the rewritten module.
        let mut folded_context = context.clone();
        let mut uses = found.clone();
        uses.make_eager(&chosen.forms);
        uses.rewrite(&mut folded, &mut folded_context);
        let result = check_rewritten(
            folded,
            folded_context,
            &check,
            &mut Candidates::default(),
            &mut GeneratorUses::default(),
            checked_for,
        );
        let error = match result {
            Ok(program) => return Ok(program),
            Err(error) => error,
        };
        // The generator the error is in is the last one that starts before
        // it.
        if !error
            .span
            .is_some_and(|span| candidates.give_up_at(site(span)))
        {
            break;
        }
    }
    Ok(lazy)
}

/// The generator expressions a check found, and how each is read.
#[derive(Clone, Default)]
struct GeneratorUses {
    generators: BTreeMap<LoopSite, GeneratorSource>,
    reducers: BTreeMap<LoopSite, String>,
    collected: BTreeSet<LoopSite>,
}

impl GeneratorUses {
    /// Gives the generators in `forms` their loop form.
    fn make_eager(&mut self, forms: &BTreeMap<LoopSite, EagerForm>) {
        for (site, source) in &mut self.generators {
            // An iterator source stays lazy: a comprehension would collect it.
            if let Some(form) = forms.get(site).filter(|_| source.is_builtin()) {
                let clone = source.clones_items();
                *source = match form {
                    EagerForm::Reduction => GeneratorSource::Reduction { clone },
                    EagerForm::List => GeneratorSource::List { clone },
                };
                // A loop has no iterator to collect.
                self.collected.remove(site);
            }
        }
    }

    /// Writes generator expressions as adapter calls or loops, and iterator
    /// arguments of builtin reductions as `collect()` calls; the next check
    /// sees ordinary method calls. Returns whether anything changed.
    fn rewrite(&self, module: &mut Module, context: &mut ModuleContext) -> bool {
        if self.generators.is_empty() && self.collected.is_empty() {
            return false;
        }
        if rewrite_generator_expressions(module, &self.generators, &self.reducers, &self.collected)
            == 0
        {
            return false;
        }
        if self.generators.values().any(|source| !source.is_eager()) {
            let namespace =
                crate::builtin_sources::internal_builtin_namespace(&[ITER_MODULE.to_string()])
                    .expect("the builtin `iter` module is importable");
            // The adapters live in the Aura-source part of `iter`, which the
            // module's registry holds only once the module imports `iter`.
            context
                .module_registry
                .insert(ITER_MODULE.to_string(), namespace.clone());
            context.imported_bindings.insert(
                super::generator_exprs::ITER_ALIAS.to_string(),
                super::ImportedBinding::Module(namespace),
            );
        }
        true
    }

    fn merge(&mut self, other: Self) {
        self.generators.extend(other.generators);
        self.reducers.extend(other.reducers);
        self.collected.extend(other.collected);
    }
}

/// Checks a module, rewriting it until the check discovers nothing further.
/// `candidates` gathers the generator expressions that could become loops,
/// and `found` every generator expression.
fn check_rewritten(
    module: Module,
    context: ModuleContext,
    check: &impl Fn(Module, ModuleContext) -> Result<super::Program>,
    candidates: &mut Candidates,
    found: &mut GeneratorUses,
    checked_for: CheckedFor,
) -> Result<super::Program> {
    let mut context = context;
    let module_name = if context.module_name.is_empty() {
        "<main>".to_string()
    } else {
        context.module_name.clone()
    };
    let mut module = module;
    let mut without_ends = None;
    let mut keep_ends = checked_for == CheckedFor::Errors;
    loop {
        LOOP_STATE.with(|state| {
            state.borrow_mut().push(LoopState {
                module: module_name.clone(),
                discovered: BTreeSet::new(),
                lockstep: BTreeMap::new(),
                into_iter: BTreeSet::new(),
                fast: BTreeMap::new(),
                generators: BTreeMap::new(),
                reducers: BTreeMap::new(),
                collected: BTreeSet::new(),
                candidates: Candidates::default(),
                iterators: HashMap::new(),
                ends: BTreeMap::new(),
                held: BTreeMap::new(),
                split: BTreeMap::new(),
                builders: BTreeMap::new(),
            })
        });
        struct Pop;
        impl Drop for Pop {
            fn drop(&mut self) {
                LOOP_STATE.with(|state| {
                    state.borrow_mut().pop();
                });
            }
        }
        let pop = Pop;
        let result = check(module.clone(), context.clone());
        if super::iterator_fast::is_answering(&module_name) {
            return result;
        }
        let (discovered, lockstep, into_iter, fast, uses, ends, held, split) =
            LOOP_STATE.with(|state| {
                state
                    .borrow_mut()
                    .last_mut()
                    .map(|state| {
                        candidates.merge(std::mem::take(&mut state.candidates));
                        for (name, builder) in std::mem::take(&mut state.builders) {
                            context
                                .imported_bindings
                                .insert(name, super::ImportedBinding::Function(builder));
                        }
                        (
                            std::mem::take(&mut state.discovered),
                            std::mem::take(&mut state.lockstep),
                            std::mem::take(&mut state.into_iter),
                            std::mem::take(&mut state.fast),
                            GeneratorUses {
                                generators: std::mem::take(&mut state.generators),
                                reducers: std::mem::take(&mut state.reducers),
                                collected: std::mem::take(&mut state.collected),
                            },
                            std::mem::take(&mut state.ends),
                            std::mem::take(&mut state.held),
                            std::mem::take(&mut state.split),
                        )
                    })
                    .unwrap_or_default()
            });
        drop(pop);
        let rewritten = uses.rewrite(&mut module, &mut context);
        found.merge(uses);
        if rewritten {
            continue;
        }
        // `IntoIterator` sources become `into_iter()` calls first; the next
        // check then finds ordinary iterator loops.
        if !into_iter.is_empty() && rewrite_into_iter_sources(&mut module, &into_iter) > 0 {
            continue;
        }
        if !keep_ends && (!ends.is_empty() || !held.is_empty() || !split.is_empty()) {
            let before = without_ends
                .is_none()
                .then(|| (module.clone(), context.clone()));
            let mut moved = super::iterator_ends::move_held(&mut module, &held);
            // The other plans of this pass are about the chains as they were.
            if moved == 0 {
                moved = super::iterator_ends::rewrite(&mut module, &ends)
                    + super::iterator_ends::split_next(&mut module, &split);
                if moved > 0 {
                    rewrite_module(&mut module, &discovered, &lockstep, &fast);
                }
            }
            if moved > 0 {
                without_ends = before.or(without_ends);
                continue;
            }
        }
        if (discovered.is_empty() && lockstep.is_empty())
            || rewrite_module(&mut module, &discovered, &lockstep, &fast) == 0
        {
            // A module that does not check with such a call as a loop is
            // checked again with all of them as written.
            if result.is_err() {
                if let Some((unchanged, before)) = without_ends.take() {
                    module = unchanged;
                    context = before;
                    keep_ends = true;
                    continue;
                }
            }
            return result;
        }
    }
}

/// Records that the comprehension source at `span` iterates a user
/// iterator, so the rewrite collects it first.
pub(super) fn discover_comprehension_source(module: &str, span: crate::diag::Span) {
    discover(module, span);
}

/// Records that the loop at `span` iterates a user iterator.
fn discover(module: &str, span: crate::diag::Span) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                state.discovered.insert(site(span));
            }
        }
    });
}

/// Records how the generator expression at `span` reads its source.
pub(super) fn discover_generator_expression(
    module: &str,
    span: crate::diag::Span,
    kind: GeneratorSource,
) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                state.generators.insert(site(span), kind);
            }
        }
    });
}

/// Records that the generator expression at `span` is the direct argument
/// of the builtin `any` or `all` (`reducer`).
pub(super) fn discover_lazy_reducer(module: &str, span: crate::diag::Span, reducer: &str) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                state.reducers.insert(site(span), reducer.to_string());
            }
        }
    });
}

/// Records that a builtin reads `argument` at once, so that a generator
/// expression there can become a loop.
pub(super) fn discover_eager_generator(module: &str, argument: &Expr, form: EagerForm) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                let forms = match argument.kind {
                    ExprKind::Name(_) => &mut state.candidates.consumers,
                    _ => &mut state.candidates.forms,
                };
                forms.insert(site(argument.span), form);
            }
        }
    });
}

/// Records that the generator expression at `span` reads only locals nothing
/// can change. `clone` says whether a bare target must be cloned.
pub(super) fn discover_foldable_generator(module: &str, span: crate::diag::Span, clone: bool) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                state.candidates.foldable.insert(site(span), clone);
            }
        }
    });
}

/// Records that the iterator argument at `span` of a builtin reduction is
/// collected into a list first.
pub(super) fn discover_collected_argument(module: &str, span: crate::diag::Span) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                state.collected.insert(site(span));
            }
        }
    });
}

/// Records that the `for` loop at `span` iterates `enumerate(...)` or
/// `zip(...)` of user iterators, which the rewrite spells lazily.
pub(super) fn discover_lockstep_loop(
    module: &str,
    span: crate::diag::Span,
    operands: Vec<Pipeline>,
) {
    LOOP_STATE.with(|state| {
        if let Some(state) = state.borrow_mut().last_mut() {
            if state.module == module {
                state.lockstep.insert(site(span), operands);
            }
        }
    });
}

impl FunctionChecker<'_> {
    /// The item type `T` when `ty` implements the builtin `iter.Iterator[T]`.
    pub(super) fn iterator_item_type(&self, ty: &Type) -> Option<Type> {
        // A type parameter bounded by `Iterator[T]` iterates its `T`.
        if let Type::TypeParam(name) = ty {
            return self
                .type_param_bound_closure(name, ty)
                .iter()
                .find_map(|bound| {
                    let short = bound.trait_name.rsplit(['.', ':']).next();
                    (short == Some(ITERATOR_TRAIT) && bound.trait_args.len() == 1)
                        .then(|| bound.trait_args[0].clone())
                });
        }
        // A trait object of `Iterator[T]`, or of a trait that has it as a
        // supertrait, iterates its `T` through the held value's `next`.
        if ty.is_trait_object() {
            return self
                .trait_object_traits(ty)
                .into_iter()
                .find_map(|exposed| {
                    (exposed.info.module_name == ITER_MODULE
                        && exposed.info.decl.name == ITERATOR_TRAIT
                        && exposed.args.len() == 1)
                        .then(|| exposed.args[0].clone())
                });
        }
        if !matches!(ty, Type::Named(..)) {
            return None;
        }
        let (trait_impl, substitutions) = self.iterator_impl_of(ty)?;
        let item = trait_impl.trait_args.first()?;
        Some(super::types::substitute_type(item, &substitutions))
    }

    /// The implementation of `iter.Iterator` for the class type `ty`.
    fn iterator_impl_of(
        &self,
        ty: &Type,
    ) -> Option<(&super::TraitImplInfo, HashMap<String, Type>)> {
        self.trait_impls_in_scope().find_map(|trait_impl| {
            let info = self.trait_info_for_impl(trait_impl)?;
            if info.module_name != ITER_MODULE || info.decl.name != ITERATOR_TRAIT {
                return None;
            }
            let substitutions = self.trait_impl_substitutions(trait_impl, ty)?;
            Some((trait_impl, substitutions))
        })
    }

    /// Whether `method` does for a value of type `ty` what `iter.Iterator`
    /// says it does. A class that declares the method, in its body or in its
    /// implementation of the trait, may give it any meaning, and what a type
    /// parameter or a trait object stands for may be such a class.
    pub(super) fn keeps_default(&self, ty: &Type, method: &str) -> bool {
        let Type::Named(class, _) = ty else {
            return false;
        };
        if class
            .rsplit('.')
            .next()
            .is_some_and(|name| name.starts_with(super::iterator_fast::FRAME_CLASS_PREFIX))
        {
            return true;
        }
        self.resolve_class_info(class)
            .is_none_or(|info| !info.methods.contains_key(method))
            && self.iterator_impl_of(ty).is_some_and(|(trait_impl, _)| {
                !trait_impl
                    .decl
                    .methods
                    .iter()
                    .any(|declared| declared.name == method)
            })
    }

    /// The bounds of the type parameter `name` with their supertraits, so a
    /// bound by a subtrait of `Iterator[T]` or `IntoIterator[T]` iterates too.
    fn type_param_bound_closure(&self, name: &str, ty: &Type) -> Vec<super::TraitBound> {
        self.type_param_bounds
            .get(name)
            .into_iter()
            .flatten()
            .flat_map(|bound| self.trait_bound_closure(bound, ty))
            .collect()
    }

    /// Whether `ty` implements the builtin `iter.IntoIterator[T]`, so a loop
    /// over it iterates `ty.into_iter()`.
    pub(super) fn implements_into_iterator(&self, ty: &Type) -> bool {
        // A builtin collection keeps its own loop, which reads the items in
        // place. `list[T]` implements `IntoIterator[T]` for generic code
        // only, and that implementation consumes the list.
        if matches!(ty, Type::Named(name, _) if BUILTIN_LOOP_SOURCES.contains(&name.as_str())) {
            return false;
        }
        // A type parameter bounded by `IntoIterator[T]` (with its hidden
        // associated `Iter` argument) iterates its `into_iter()`.
        if let Type::TypeParam(name) = ty {
            return self.type_param_bound_closure(name, ty).iter().any(|bound| {
                bound.trait_name.rsplit(['.', ':']).next() == Some(INTO_ITERATOR_TRAIT)
                    && bound.trait_args.len() == 2
            });
        }
        self.trait_impls_in_scope().any(|trait_impl| {
            self.trait_info_for_impl(trait_impl).is_some_and(|info| {
                info.module_name == ITER_MODULE && info.decl.name == INTO_ITERATOR_TRAIT
            }) && self.trait_impl_substitutions(trait_impl, ty).is_some()
        })
    }

    /// Records that the source at `span` is an `IntoIterator` value, so the
    /// rewrite iterates `source.into_iter()`, and stops this check: the
    /// rewritten module is checked again.
    pub(super) fn discover_into_iterator_source(
        &self,
        span: crate::diag::Span,
        ty: &Type,
    ) -> Diagnostic {
        LOOP_STATE.with(|state| {
            if let Some(state) = state.borrow_mut().last_mut() {
                if state.module == self.module_name {
                    state.into_iter.insert(site(span));
                }
            }
        });
        Diagnostic::coded_at(
            "AU2002",
            span,
            format!("`{ty}` is iterated through `into_iter()`"),
        )
    }

    /// Lets the loops the compiler writes call `builder`, a function of
    /// another module, by `name`.
    pub(super) fn bind_builder(&self, name: &str, builder: &super::FunctionInfo) {
        LOOP_STATE.with(|state| {
            if let Some(state) = state.borrow_mut().last_mut() {
                if state.module == self.module_name && !state.builders.contains_key(name) {
                    state.builders.insert(name.to_string(), builder.clone());
                }
            }
        });
    }

    /// Records `expr` when it is an iterator, or a call that reads one to
    /// its end in a way a loop can.
    pub(super) fn note_iterator(
        &self,
        expr: &Expr,
        ty: &Type,
        locals: &HashMap<String, super::LocalBinding>,
    ) {
        let key = |expr: &Expr| (std::ptr::from_ref(expr) as usize, site(expr.span));
        let known = |class: &str| {
            class.starts_with("iter.")
                || class.starts_with(super::iterator_fast::FRAME_CLASS_PREFIX)
                || self
                    .resolve_class_info(class)
                    .is_some_and(|info| info.methods.contains_key(super::iterator_fast::ADVANCE))
        };
        let with = |act: &mut dyn FnMut(&mut LoopState)| {
            LOOP_STATE.with(|state| {
                if let Some(state) = state.borrow_mut().last_mut() {
                    if state.module == self.module_name {
                        act(state);
                    }
                }
            });
        };
        if matches!(ty, Type::Named(class, _) if known(class)) {
            with(&mut |state| {
                state.iterators.insert(key(expr), ty.clone());
            });
            if let Some(plan) = self.held_plan(expr, ty, locals) {
                let site = super::iterator_ends::end_site(expr);
                with(&mut |state| {
                    state.held.insert(site, plan.clone());
                });
            }
        }
        if let Some(receiver) = super::iterator_ends::next_receiver(expr) {
            let mut found = None;
            with(&mut |state| found = state.iterators.get(&key(receiver)).cloned());
            let found = found.and_then(|ty| self.pipeline_of(receiver, &ty, locals).direct());
            if let Some(protocol) = found {
                let site = super::iterator_ends::end_site(expr);
                with(&mut |state| {
                    state.split.insert(site, protocol);
                });
            }
        }
        let Some(receiver) = super::iterator_ends::end_receiver(expr) else {
            return;
        };
        let mut found = None;
        with(&mut |state| found = state.iterators.get(&key(receiver)).cloned());
        let plan = found.and_then(|receiver| self.end_plan(expr, ty, &receiver, locals));
        if let Some(plan) = plan {
            let site = super::iterator_ends::end_site(expr);
            with(&mut |state| {
                state.ends.insert(site, plan.clone());
            });
        }
    }

    /// Checks the header of a `for` loop over a user iterator and records it
    /// for rewriting. Returns the loop target's type.
    pub(super) fn discover_iterator_loop(
        &self,
        for_stmt: &ForStmt,
        iterable_ty: &Type,
        item_ty: Type,
        locals: &mut std::collections::HashMap<String, super::LocalBinding>,
    ) -> Result<Type> {
        match for_stmt.borrow_mode {
            Some(ReceiverKind::Value) => {
                return Err(Diagnostic::coded_at(
                    "AU3004",
                    for_stmt.span,
                    "a `for` loop already consumes an iterator; write `for item in source:` to consume it, or `for item in mut source:` to borrow it",
                ));
            }
            Some(ReceiverKind::Borrow) => {
                return Err(Diagnostic::coded_at(
                    "AU3004",
                    for_stmt.span,
                    "a `for` loop advances its iterator, so it cannot iterate a shared borrow; write `for item in source:` to consume it, or `for item in mut source:` to borrow it",
                ));
            }
            Some(ReceiverKind::BorrowMut)
                if !self.is_mutable_place(&for_stmt.iterable, locals)? =>
            {
                return Err(Diagnostic::coded_at(
                    "AU3002",
                    for_stmt.iterable.span,
                    "`for value in mut ...:` requires a mutable iterator place",
                ));
            }
            Some(ReceiverKind::BorrowMut) | None => {}
        }
        discover(self.module_name, for_stmt.span);
        let mut plan = self.pipeline_of(&for_stmt.iterable, iterable_ty, locals);
        // A borrowed adapter object keeps its counters for a later loop.
        if for_stmt.borrow_mode.is_some() && !plan.is_place() {
            plan = Pipeline::plain();
        }
        if plan.is_fast() {
            LOOP_STATE.with(|state| {
                if let Some(state) = state.borrow_mut().last_mut() {
                    if state.module == self.module_name {
                        state.fast.insert(site(for_stmt.span), plan);
                    }
                }
            });
        }
        Ok(item_ty)
    }
}

/// Rewrites each recorded `IntoIterator` source into `source.into_iter()`.
fn rewrite_into_iter_sources(module: &mut Module, into_iter: &BTreeSet<LoopSite>) -> usize {
    let none = BTreeSet::new();
    rewrite_module_sources(module, &none, &BTreeMap::new(), into_iter, &BTreeMap::new())
}

fn rewrite_module(
    module: &mut Module,
    sites: &BTreeSet<LoopSite>,
    lockstep: &BTreeMap<LoopSite, Vec<Pipeline>>,
    fast: &BTreeMap<LoopSite, Pipeline>,
) -> usize {
    rewrite_module_sources(module, sites, lockstep, &BTreeSet::new(), fast)
}

fn rewrite_module_sources(
    module: &mut Module,
    sites: &BTreeSet<LoopSite>,
    lockstep: &BTreeMap<LoopSite, Vec<Pipeline>>,
    into_iter: &BTreeSet<LoopSite>,
    fast: &BTreeMap<LoopSite, Pipeline>,
) -> usize {
    let none = BTreeMap::new();
    let no_reducers = BTreeMap::new();
    let no_sites = BTreeSet::new();
    let mut rewriter = Rewriter {
        sites,
        lockstep,
        into_iter,
        fast,
        generators: &none,
        reducers: &no_reducers,
        collected: &no_sites,
        count: 0,
    };
    rewriter.module(module);
    rewriter.count
}

fn rewrite_generator_expressions(
    module: &mut Module,
    generators: &BTreeMap<LoopSite, GeneratorSource>,
    reducers: &BTreeMap<LoopSite, String>,
    collected: &BTreeSet<LoopSite>,
) -> usize {
    let none = BTreeSet::new();
    let no_fast = BTreeMap::new();
    let no_lockstep = BTreeMap::new();
    let mut rewriter = Rewriter {
        sites: &none,
        lockstep: &no_lockstep,
        into_iter: &none,
        fast: &no_fast,
        generators,
        reducers,
        collected,
        count: 0,
    };
    rewriter.module(module);
    rewriter.count
}

impl Rewriter<'_> {
    fn module(&mut self, module: &mut Module) {
        let rewriter = self;
        for item in &mut module.items {
            match item {
                Item::Function(function) => rewriter.block(&mut function.body),
                Item::Class(class) => {
                    for method in &mut class.methods {
                        rewriter.block(&mut method.body);
                    }
                }
                Item::Trait(trait_decl) => {
                    for method in &mut trait_decl.methods {
                        rewriter.block(&mut method.body);
                    }
                }
                Item::Impl(impl_decl) => {
                    for method in &mut impl_decl.methods {
                        rewriter.block(&mut method.body);
                    }
                }
                Item::TypeAlias(_)
                | Item::Enum(_)
                | Item::ExternFunction(_)
                | Item::ExternOpaqueClass(_) => {}
            }
        }
        rewriter.block(&mut module.top_level_stmts);
        for constant in &mut module.constants {
            rewriter.expr(&mut constant.value);
        }
    }
}

struct Rewriter<'a> {
    sites: &'a BTreeSet<LoopSite>,
    lockstep: &'a BTreeMap<LoopSite, Vec<Pipeline>>,
    into_iter: &'a BTreeSet<LoopSite>,
    fast: &'a BTreeMap<LoopSite, Pipeline>,
    generators: &'a BTreeMap<LoopSite, GeneratorSource>,
    reducers: &'a BTreeMap<LoopSite, String>,
    collected: &'a BTreeSet<LoopSite>,
    count: usize,
}

impl Rewriter<'_> {
    fn block(&mut self, body: &mut Vec<Stmt>) {
        let mut index = 0;
        while index < body.len() {
            self.stmt_exprs(&mut body[index]);
            self.nested(&mut body[index]);
            if let Stmt::For(for_stmt) = &mut body[index] {
                self.wrap_into_iter_source(&mut for_stmt.iterable);
            }
            let rewrite = match &body[index] {
                Stmt::For(for_stmt) => match self.lockstep.get(&site(for_stmt.span)) {
                    Some(operands) => Some(Some(operands)),
                    None => self.sites.contains(&site(for_stmt.span)).then_some(None),
                },
                _ => None,
            };
            let Some(lockstep) = rewrite else {
                index += 1;
                continue;
            };
            let Stmt::For(for_stmt) = body.remove(index) else {
                unreachable!("the statement was just matched as a `for` loop");
            };
            let replacement = if let Some(operands) = lockstep {
                lower_lockstep_iterator_loop(for_stmt, operands)
            } else if let Some(fast) = self.fast.get(&site(for_stmt.span)) {
                lower_fast_loop(for_stmt, fast)
            } else {
                lower_iterator_loop(for_stmt)
            };
            let added = replacement.len();
            for (offset, stmt) in replacement.into_iter().enumerate() {
                body.insert(index + offset, stmt);
            }
            index += added;
            self.count += 1;
        }
    }

    /// Rewrites the comprehension sources in `expr` that iterate a user
    /// iterator into `source.collect()`. A comprehension builds its whole
    /// result at once, so collecting the source first keeps its meaning.
    fn expr(&mut self, expr: &mut Expr) {
        self.generator(expr);
        if let ExprKind::Call { args, .. } = &mut expr.kind {
            for arg in args {
                if self.collected.contains(&site(arg.value.span)) {
                    let span = arg.value.span;
                    let value = std::mem::replace(
                        &mut arg.value,
                        Expr {
                            kind: ExprKind::Bool(false),
                            span,
                        },
                    );
                    arg.value = method_call(value, ITERATOR_COLLECT, span);
                    self.count += 1;
                }
            }
        }
        if let ExprKind::Comprehension { clauses, .. } = &mut expr.kind {
            for clause in clauses {
                self.wrap_into_iter_source(&mut clause.iterable);
                self.source(&mut clause.iterable);
            }
        }
        expr.for_each_child_mut(&mut |child| self.expr(child));
    }

    /// Rewrites a recorded generator expression into adapter calls.
    fn generator(&mut self, expr: &mut Expr) {
        // `any(genexp)` and `all(genexp)` become the iterator's own method.
        if let ExprKind::Call { callee, args } = &mut expr.kind {
            if matches!(&callee.kind, ExprKind::Name(name) if name == "any" || name == "all")
                && args.len() == 1
                && self.reducers.contains_key(&site(args[0].value.span))
                && self
                    .generators
                    .get(&site(args[0].value.span))
                    .is_some_and(|source| !source.is_eager())
            {
                let mut argument = args.remove(0).value;
                self.generator(&mut argument);
                *expr = argument;
                return;
            }
        }
        // `list(genexp)` is the comprehension itself.
        if let ExprKind::Call { callee, args } = &mut expr.kind {
            if matches!(&callee.kind, ExprKind::Name(name) if name == "list")
                && args.len() == 1
                && matches!(
                    self.generators.get(&site(args[0].value.span)),
                    Some(GeneratorSource::List { .. })
                )
            {
                *expr = args.remove(0).value;
            }
        }
        let ExprKind::Comprehension {
            output: crate::ast::ComprehensionOutput::Generator(_),
            ..
        } = &expr.kind
        else {
            return;
        };
        let Some(source) = self.generators.get(&site(expr.span)) else {
            return;
        };
        let span = expr.span;
        let taken = std::mem::replace(
            expr,
            Expr {
                kind: ExprKind::Bool(false),
                span,
            },
        );
        let ExprKind::Comprehension {
            output: crate::ast::ComprehensionOutput::Generator(element),
            mut clauses,
        } = taken.kind
        else {
            unreachable!("the expression was just matched as a generator expression");
        };
        let clause = clauses.remove(0);
        *expr = super::generator_exprs::lower_generator_expression(
            *element,
            clause,
            source,
            self.reducers.get(&site(span)).map(String::as_str),
            span,
        );
        self.count += 1;
    }

    /// Rewrites a loop or comprehension source, or each operand of an
    /// `enumerate(...)` or `zip(...)` source, that was recorded as an
    /// `IntoIterator` value into `source.into_iter()`.
    fn wrap_into_iter_source(&mut self, iterable: &mut Expr) {
        if let ExprKind::Call { callee, args } = &mut iterable.kind {
            if matches!(&callee.kind, ExprKind::Name(name) if name == "enumerate" || name == "zip")
            {
                for arg in args {
                    self.wrap_into_iter_source(&mut arg.value);
                }
                return;
            }
        }
        if !self.into_iter.contains(&site(iterable.span)) {
            return;
        }
        let span = iterable.span;
        let source = std::mem::replace(
            iterable,
            Expr {
                kind: ExprKind::Bool(false),
                span,
            },
        );
        *iterable = method_call(source, INTO_ITERATOR_METHOD, span);
        self.count += 1;
    }

    /// Rewrites one comprehension source, or each operand of an
    /// `enumerate(...)` or `zip(...)` source, found at a recorded site.
    fn source(&mut self, iterable: &mut Expr) {
        if let ExprKind::Call { callee, args } = &mut iterable.kind {
            if matches!(&callee.kind, ExprKind::Name(name) if name == "enumerate" || name == "zip")
            {
                for arg in args {
                    self.source(&mut arg.value);
                }
                return;
            }
        }
        if !self.sites.contains(&site(iterable.span)) {
            return;
        }
        let span = iterable.span;
        let source = std::mem::replace(
            iterable,
            Expr {
                kind: ExprKind::Bool(false),
                span,
            },
        );
        *iterable = Expr {
            kind: ExprKind::Call {
                callee: Box::new(Expr {
                    kind: ExprKind::Member {
                        object: Box::new(source),
                        field: ITERATOR_COLLECT.to_string(),
                    },
                    span,
                }),
                args: Vec::new(),
            },
            span,
        };
        self.count += 1;
    }

    /// Visits the expressions a statement holds directly.
    fn stmt_exprs(&mut self, stmt: &mut Stmt) {
        match stmt {
            Stmt::Assign(assign) => {
                self.expr(&mut assign.value);
                match &mut assign.target {
                    AssignTarget::Name(_) => {}
                    AssignTarget::Member { object, .. } => self.expr(object),
                    AssignTarget::Index { object, index } => {
                        self.expr(object);
                        self.expr(index);
                    }
                }
            }
            Stmt::View(view) => self.expr(&mut view.source),
            Stmt::Destructure(destructure) => self.expr(&mut destructure.value),
            Stmt::Assert(assert) => {
                self.expr(&mut assert.condition);
                if let Some(message) = &mut assert.message {
                    self.expr(message);
                }
            }
            Stmt::Return(ret) => {
                if let Some(value) = &mut ret.value {
                    self.expr(value);
                }
            }
            Stmt::If(if_stmt) => {
                for branch in &mut if_stmt.branches {
                    self.expr(&mut branch.condition);
                }
            }
            Stmt::Match(match_stmt) => {
                self.expr(&mut match_stmt.scrutinee);
                for arm in &mut match_stmt.arms {
                    if let Some(guard) = &mut arm.guard {
                        self.expr(guard);
                    }
                }
            }
            Stmt::For(for_stmt) => self.expr(&mut for_stmt.iterable),
            Stmt::With(with) => self.expr(&mut with.value),
            Stmt::While(while_stmt) => self.expr(&mut while_stmt.condition),
            Stmt::Expr(expr_stmt) => self.expr(&mut expr_stmt.expr),
            Stmt::Pass(_) | Stmt::Break(_) | Stmt::Continue(_) => {}
        }
    }

    fn nested(&mut self, stmt: &mut Stmt) {
        match stmt {
            Stmt::If(if_stmt) => {
                for branch in &mut if_stmt.branches {
                    self.block(&mut branch.body);
                }
                if let Some(body) = &mut if_stmt.else_body {
                    self.block(body);
                }
            }
            Stmt::Match(match_stmt) => {
                for arm in &mut match_stmt.arms {
                    self.block(&mut arm.body);
                }
            }
            Stmt::For(for_stmt) => self.block(&mut for_stmt.body),
            Stmt::With(with) => self.block(&mut with.body),
            Stmt::While(while_stmt) => self.block(&mut while_stmt.body),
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
}

pub(super) fn target_pattern(target: BindingTarget) -> Pattern {
    match target {
        BindingTarget::Name { name, span } if name == "_" => Pattern::Wildcard(span),
        BindingTarget::Name { name, span } => {
            Pattern::Binding(crate::ast::BindingPattern { name, span })
        }
        BindingTarget::Tuple { elements, span } => Pattern::Tuple(TuplePattern {
            elements: elements.into_iter().map(target_pattern).collect(),
            span,
        }),
        BindingTarget::Rest { name, span } => Pattern::Rest(RestPattern {
            name: (name != "_").then_some(name),
            span,
        }),
    }
}

/// A loop that reads its source as `plan` says (see
/// `iterator_pipelines.rs`).
fn lower_fast_loop(for_stmt: ForStmt, plan: &Pipeline) -> Vec<Stmt> {
    let span = for_stmt.span;
    let mut writer = Writer::new(span);
    let mut stmts = Vec::new();
    let borrowed = for_stmt.borrow_mode == Some(ReceiverKind::BorrowMut);
    let operand = writer.prepare(for_stmt.iterable, plan, borrowed, &mut stmts);
    let body = for_stmt
        .contracts
        .into_iter()
        .map(invariant_check)
        .chain(for_stmt.body)
        .collect();
    let body = writer.items(vec![operand], vec![for_stmt.target], body);
    stmts.push(forever(body, writer.loop_span()));
    stmts
}

/// `while true: body`.
fn forever(body: Vec<Stmt>, span: crate::diag::Span) -> Stmt {
    Stmt::While(WhileStmt {
        condition: Expr {
            kind: ExprKind::Bool(true),
            span,
        },
        contracts: Vec::new(),
        body,
        span,
    })
}

fn lower_iterator_loop(for_stmt: ForStmt) -> Vec<Stmt> {
    let span = for_stmt.span;
    let source_span = for_stmt.iterable.span;
    let mut stmts = Vec::new();
    let receiver = if for_stmt.borrow_mode == Some(ReceiverKind::BorrowMut) {
        for_stmt.iterable
    } else {
        let name = hidden_iterator_name(span);
        stmts.push(Stmt::Assign(AssignStmt {
            member_span: None,
            mutable: true,
            target: AssignTarget::Name(name.clone()),
            annotation: None,
            op: None,
            value: for_stmt.iterable,
            span,
        }));
        Expr {
            kind: ExprKind::Name(name),
            span: source_span,
        }
    };
    let next_call = Expr {
        kind: ExprKind::Call {
            callee: Box::new(Expr {
                kind: ExprKind::Member {
                    object: Box::new(receiver),
                    field: ITERATOR_NEXT.to_string(),
                },
                span: source_span,
            }),
            args: Vec::new(),
        },
        span: source_span,
    };
    let target_span = for_stmt.target.span();
    let item_arm = MatchArm {
        pattern: Pattern::Variant(VariantPattern {
            enum_name: None,
            variant_name: "Item".to_string(),
            subpatterns: vec![target_pattern(for_stmt.target)],
            span: target_span,
        }),
        guard: None,
        body: for_stmt
            .contracts
            .into_iter()
            .map(invariant_check)
            .chain(for_stmt.body)
            .collect(),
        span,
    };
    let end_arm = MatchArm {
        pattern: Pattern::Wildcard(span),
        guard: None,
        body: vec![Stmt::Break(BreakStmt { span })],
        span,
    };
    stmts.push(Stmt::While(WhileStmt {
        condition: Expr {
            kind: ExprKind::Bool(true),
            span,
        },
        contracts: Vec::new(),
        body: vec![Stmt::Match(MatchStmt {
            scrutinee: next_call,
            capability: ReceiverKind::Value,
            arms: vec![item_arm, end_arm],
            span,
        })],
        span,
    }));
    stmts
}

/// The check a `for` loop's `invariant` clause becomes at the start of the
/// rewritten loop's item arm, after the target is bound.
fn invariant_check(clause: crate::ast::ContractClause) -> Stmt {
    Stmt::Assert(AssertStmt {
        condition: clause.condition.clone(),
        message: None,
        span: clause.condition.span,
        clause: Some(Box::new(clause)),
        todo: false,
        by: None,
        proof_only: false,
        reveals: Vec::new(),
    })
}

fn name_expr(name: &str, span: crate::diag::Span) -> Expr {
    Expr {
        kind: ExprKind::Name(name.to_string()),
        span,
    }
}

/// `match <scrutinee>: case <pattern>: body`, with `case _: break` when the
/// scrutinee is a `Step[T]`.
fn match_one(
    scrutinee: Expr,
    pattern: Pattern,
    body: Vec<Stmt>,
    step: bool,
    span: crate::diag::Span,
) -> Stmt {
    let pattern_span = pattern.span();
    let pattern = if step {
        Pattern::Variant(VariantPattern {
            enum_name: None,
            variant_name: "Item".to_string(),
            subpatterns: vec![pattern],
            span: pattern_span,
        })
    } else {
        pattern
    };
    let mut arms = vec![MatchArm {
        pattern,
        guard: None,
        body,
        span,
    }];
    if step {
        arms.push(MatchArm {
            pattern: Pattern::Wildcard(span),
            guard: None,
            body: vec![Stmt::Break(BreakStmt { span })],
            span,
        });
    }
    Stmt::Match(MatchStmt {
        scrutinee,
        capability: ReceiverKind::Value,
        arms,
        span,
    })
}

/// Lowers `for target in enumerate(it[, start]):` and
/// `for target in zip(a, b):` over user iterators lazily:
///
/// ```text
/// mut <index L:C>: int64 = start
/// mut <iterator L:C 0> = a
/// mut <iterator L:C 1> = b
/// while true:
///     match own <iterator L:C 0>.next():
///         case Item(x):
///             match own <iterator L:C 1>.next():
///                 case Item(y):
///                     match <index L:C>:
///                         case i:
///                             <index L:C> += 1
///                             body
///                 case _:
///                     break
///         case _:
///             break
/// ```
///
/// Each target element binds as a pattern, so it shadows an outer name the
/// way a `for` target does. A target that is not a tuple of one element per
/// position binds the whole tuple instead.
fn lower_lockstep_iterator_loop(for_stmt: ForStmt, plans: &[Pipeline]) -> Vec<Stmt> {
    let span = for_stmt.span;
    let source_span = for_stmt.iterable.span;
    let ExprKind::Call { callee, args } = for_stmt.iterable.kind else {
        unreachable!("a lockstep loop iterates an `enumerate` or `zip` call");
    };
    let enumerate = matches!(&callee.kind, ExprKind::Name(name) if name == "enumerate");
    let mut operands: Vec<Expr> = args.into_iter().map(|argument| argument.value).collect();
    let start = (enumerate && operands.len() == 2).then(|| operands.pop().expect("two arguments"));
    let site_name = format!("{}:{}", span.line, span.column);
    let index_name = format!("index {site_name}");
    let mut stmts = Vec::new();
    if enumerate {
        stmts.push(Stmt::Assign(AssignStmt {
            member_span: None,
            mutable: true,
            target: AssignTarget::Name(index_name.clone()),
            annotation: Some(crate::ast::TypeRef {
                kind: crate::ast::TypeRefKind::Named {
                    name: "int64".to_string(),
                    args: Vec::new(),
                },
                indirect: false,
                span: source_span,
            }),
            op: None,
            value: start.unwrap_or(Expr {
                kind: ExprKind::Int(0),
                span: source_span,
            }),
            span,
        }));
    }
    let mut writer = Writer::new(span);
    let operands: Vec<_> = operands
        .into_iter()
        .zip(plans)
        .enumerate()
        .map(|(position, (operand, plan))| {
            // An item a later operand drops must not ask the first one again.
            if position > 0 && plan.retries() {
                writer.prepare(operand, &Pipeline::plain(), false, &mut stmts)
            } else {
                writer.prepare(operand, plan, false, &mut stmts)
            }
        })
        .collect();

    let positions = operands.len() + usize::from(enumerate);
    let target_span = for_stmt.target.span();
    let (index_target, item_targets, whole) = match for_stmt.target {
        BindingTarget::Tuple { elements, .. }
            if elements.len() == positions
                && !elements
                    .iter()
                    .any(|element| matches!(element, BindingTarget::Rest { .. })) =>
        {
            let mut elements = elements.into_iter();
            let index = enumerate.then(|| elements.next().expect("an index element"));
            (index, elements.collect::<Vec<_>>(), None)
        }
        target => {
            let items: Vec<String> = (0..operands.len())
                .map(|position| format!("item {site_name} {position}"))
                .collect();
            let targets = items
                .iter()
                .map(|name| BindingTarget::Name {
                    name: name.clone(),
                    span: target_span,
                })
                .collect();
            (None, targets, Some((target, items)))
        }
    };

    let mut body: Vec<Stmt> = for_stmt
        .contracts
        .into_iter()
        .map(invariant_check)
        .chain(for_stmt.body)
        .collect();
    if let Some((target, items)) = whole {
        let mut elements = Vec::new();
        if enumerate {
            elements.push(name_expr(&index_name, source_span));
        }
        elements.extend(items.iter().map(|name| name_expr(name, target_span)));
        body = vec![match_one(
            Expr {
                kind: ExprKind::Tuple(elements),
                span: source_span,
            },
            target_pattern(target),
            body,
            false,
            span,
        )];
    } else if let Some(target) = index_target {
        body = vec![match_one(
            name_expr(&index_name, source_span),
            target_pattern(target),
            body,
            false,
            span,
        )];
    }
    if enumerate {
        // Advance the index before the body so `continue` keeps counting.
        let increment = Stmt::Assign(AssignStmt {
            member_span: None,
            mutable: false,
            target: AssignTarget::Name(index_name.clone()),
            annotation: None,
            op: Some(crate::ast::BinaryOp::Add),
            value: Expr {
                kind: ExprKind::Int(1),
                span: source_span,
            },
            span,
        });
        let Stmt::Match(index_match) = &mut body[0] else {
            unreachable!("the body was just wrapped in a match");
        };
        index_match.arms[0].body.insert(0, increment);
    }
    let body = writer.items(operands, item_targets, body);
    stmts.push(forever(body, writer.loop_span()));
    stmts
}

/// `receiver.method()`.
fn method_call(receiver: Expr, method: &str, span: crate::diag::Span) -> Expr {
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
