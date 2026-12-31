//! Contract clauses as SMT terms, for the calls that rely on them.
//!
//! A caller proves its callee's `requires` and assumes its `ensures`. The
//! clauses are read from the callee's declaration, with each parameter
//! bound to the symbolic value the call passes, so a call never depends on
//! the callee's body (modular verification). A clause must also be
//! well-defined: an index in range, a divisor that is not zero, and
//! arithmetic inside its type, since the runtime check would stop the
//! program otherwise. A clause outside the modeled subset is an
//! unsupported obligation at the call, and is not assumed after it.

use std::collections::{BTreeMap, BTreeSet};

use aura_core::integer_bits::BitMethod;

use super::exec::{
    array_parts, array_shape, bind_span_views, conjoin, key_sort, lit, not, scalar_val, smt_string,
    span_range_names, structural_eq, Exec, FloatTy, Goal, IntTy, State, Val,
};
use super::proof_steps::with_pattern;
use super::recovery::tensor_parts;
use super::ObligationKind;
use crate::ast::{
    BinaryOp, BindingTarget, CompareOp, ComprehensionOutput, ContractClause, ContractKind, Expr,
    ExprKind, FunctionDecl, LiteralPatternKind, MatchExprArm, Pattern, Stmt, UnaryOp,
};
use crate::const_eval::FrozenValue;
use crate::diag::Span;
use crate::integer::IntegerRepresentation;
use crate::mir::MirModule;
use crate::sema::{Program, Type};

/// How deep symbolic `spec def` calls may unfold inside one clause.
pub(super) const MAX_SPEC_DEPTH: usize = 8;
/// How deep concrete `spec def` calls may fold inside one clause.
const MAX_CONCRETE_SPEC_DEPTH: usize = 24;

type Env = BTreeMap<String, Val>;

impl Exec<'_> {
    /// Proves each `requires` of `callee`, and the class invariant of a
    /// receiver that a public `mut self` method or an invariant check reads.
    pub(super) fn call_requires(
        &mut self,
        state: &State,
        callee: &str,
        pre: &[(String, Val)],
        span: Span,
    ) {
        let Some(decl) = self.contract_override.or_else(|| self.cx.decl(callee)) else {
            return;
        };
        let decl_module = self.cx.decl_module(decl);
        let mut env: Env = pre.iter().cloned().collect();
        bind_span_views(&mut env);
        let display = public_name(callee);
        let checks_invariant = is_invariant_check(callee);
        let root = |module: &str| module.split('.').next().unwrap_or(module).to_string();
        let library = decl_module.is_some_and(|module| {
            crate::builtin_modules::is_builtin_root_module(&root(module))
                && root(module) != root(&self.function.module_name)
        });
        for clause in &decl.contracts {
            self.library_call = library && clause.kind == ContractKind::Requires;
            let kind = match clause.kind {
                ContractKind::Requires => ObligationKind::Requires,
                ContractKind::Invariant if checks_invariant => ObligationKind::ClassInvariant,
                _ => continue,
            };
            let message = match kind {
                ObligationKind::ClassInvariant => {
                    format!("class invariant holds: `{}`", clause.text)
                }
                _ => format!("`requires` of `{display}` holds: `{}`", clause.text),
            };
            self.prove_clause_in(state, kind, span, message, clause, &env, decl_module);
            self.library_call = false;
        }
        if let Some((inv_module, clauses)) = self.guarded_invariant(callee) {
            if let Some((_, receiver)) = pre.first() {
                let env: Env = [("self".to_string(), receiver.clone())].into();
                // No run checks the invariant on entry to a method that
                // only reads `self`; the method's proof assumes it.
                let reads_only = self.reads_only(callee) || self.cx.impl_guard(callee).is_some();
                let erasing = self.erasing;
                self.erasing |= reads_only;
                for clause in clauses {
                    let message = if reads_only {
                        format!(
                            "class invariant holds before `{display}`, which assumes it: `{}`",
                            clause.text
                        )
                    } else {
                        format!(
                            "class invariant holds before `{display}`: `{}`",
                            clause.text
                        )
                    };
                    self.prove_clause_in(
                        state,
                        ObligationKind::ClassInvariant,
                        span,
                        message,
                        &clause,
                        &env,
                        Some(&inv_module),
                    );
                }
                self.erasing = erasing;
            }
        }
        // An object of a class with invariants passed to a function holds
        // them: the function's proof assumes they do.
        for (param, value) in pre.iter().filter(|(param, _)| param != "self") {
            self.prove_value_invariant(
                state,
                value,
                span,
                &format!("`{param}` passed to `{display}`"),
            );
        }
        self.prove_inner_arguments(state, callee, pre, span);
    }

    /// Proves the class invariant of each object of a class with invariants
    /// passed as an argument to an unfollowed call.
    pub(super) fn prove_arg_invariants(&mut self, state: &State, values: &[Val], target: &str) {
        let span = self.span;
        for value in values {
            self.prove_value_invariant(state, value, span, &format!("a value passed to {target}"));
        }
    }

    fn prove_value_invariant(&mut self, state: &State, value: &Val, span: Span, label: &str) {
        let Some((inv_module, clauses)) = self.record_invariant(value) else {
            return;
        };
        let erasing = self.erasing;
        self.erasing = true;
        let env: Env = [("self".to_string(), value.clone())].into();
        for clause in clauses {
            let message = format!("class invariant holds for {label}: `{}`", clause.text);
            self.prove_clause_in(
                state,
                ObligationKind::ClassInvariant,
                span,
                message,
                &clause,
                &env,
                Some(&inv_module),
            );
        }
        self.erasing = erasing;
    }

    /// The invariant clauses of the class of `value`, when it is an object
    /// of a class with invariants.
    fn record_invariant(&self, value: &Val) -> Option<(String, Vec<ContractClause>)> {
        let Val::Record(class, _) = value else {
            return None;
        };
        let (module_name, clauses) = self.cx.class_invariant(class)?;
        (!clauses.is_empty()).then(|| (module_name.to_string(), clauses.to_vec()))
    }

    /// Assumes the invariants of each object of a class with invariants
    /// among `values`.
    pub(super) fn assume_record_invariants<'v>(
        &mut self,
        state: &State,
        values: impl IntoIterator<Item = &'v Val>,
    ) {
        for value in values {
            if let Some((inv_module, clauses)) = self.record_invariant(value) {
                let env: Env = [("self".to_string(), value.clone())].into();
                for clause in clauses {
                    self.assume_clause_in(state, &clause, &env, Some(&inv_module));
                }
            }
        }
    }

    /// At a return, the objects of classes with invariants that leave the
    /// function, its result and its `mut` parameters, hold them: callers
    /// assume they do.
    pub(super) fn prove_return_invariants(&mut self, state: &State, result: &Val) {
        let mut values = vec![("the result".to_string(), result.clone())];
        // No run checks the invariant a `mut self` method of a trait
        // implementation leaves, and its callers assume it.
        if self.function.receiver == Some(crate::mir::MirReceiverKind::BorrowMut)
            && self.cx.impl_guard(&self.function.name).is_some()
        {
            if let Some(value) = state.env.get("self") {
                values.push(("`self`".to_string(), value.clone()));
            }
        }
        for param in &self.function.params {
            if param.passing == crate::mir::MirReceiverKind::BorrowMut {
                if let Some(value) = state.env.get(&param.name) {
                    values.push((format!("`{}`", param.name), value.clone()));
                }
            }
        }
        let erasing = self.erasing;
        self.erasing = true;
        for (label, value) in values {
            let Some((inv_module, clauses)) = self.record_invariant(&value) else {
                continue;
            };
            let env: Env = [("self".to_string(), value)].into();
            for clause in clauses {
                let message = format!(
                    "class invariant holds for {label} on return: `{}`",
                    clause.text
                );
                self.prove_clause_in(
                    state,
                    ObligationKind::ClassInvariant,
                    self.span,
                    message,
                    &clause,
                    &env,
                    Some(&inv_module),
                );
            }
        }
        self.erasing = erasing;
        self.prove_inner_returns(state, result);
    }

    /// Where `try` returns the error of its operand, the function returns
    /// from inside an expression: no `ensures` check and no invariant check
    /// on `self` runs there. Callers assume them on every return, so each
    /// is proved on that path, with `result` the returned `Err`.
    pub(super) fn prove_try_return(&mut self, state: &State, result: &Val) {
        self.prove_return_invariants(state, result);
        let erasing = self.erasing;
        self.erasing = true;
        let name = self.function.name.clone();
        if let Some((inv_module, clauses)) = self.guarded_invariant(&name) {
            if let Some(receiver) = state.env.get("self").cloned() {
                let env: Env = [("self".to_string(), receiver)].into();
                for clause in clauses {
                    let message = format!(
                        "class invariant holds for `self` where `try` returns: `{}`",
                        clause.text
                    );
                    self.prove_clause_in(
                        state,
                        ObligationKind::ClassInvariant,
                        self.span,
                        message,
                        &clause,
                        &env,
                        Some(&inv_module),
                    );
                }
            }
        }
        if let Some(decl) = self.cx.decl(&name) {
            let module_name = self.cx.decl_module(decl);
            let mut env: Env = state.env.clone();
            bind_span_views(&mut env);
            env.insert("result".to_string(), result.clone());
            for clause in decl
                .contracts
                .iter()
                .filter(|clause| clause.kind == ContractKind::Ensures)
            {
                let message = format!(
                    "`ensures` clause holds where `try` returns: `{}`",
                    clause.text
                );
                if clause.olds.is_empty() {
                    self.prove_clause_in(
                        state,
                        ObligationKind::Ensures,
                        self.span,
                        message,
                        clause,
                        &env,
                        module_name,
                    );
                } else {
                    let pc = state.pc.clone();
                    self.oblige(
                        ObligationKind::Ensures,
                        self.span,
                        message,
                        &pc,
                        Goal::Unsupported(
                            "`old` values where `try` returns are not modeled yet".into(),
                        ),
                    );
                }
            }
        }
        self.erasing = erasing;
    }

    /// Whether `callee` is a method that only reads `self`.
    fn reads_only(&self, callee: &str) -> bool {
        self.cx
            .decl(callee)
            .is_some_and(|decl| decl.receiver == Some(crate::ast::ReceiverKind::Borrow))
    }

    /// Assumes each `ensures` of `callee`, with `result` and the values the
    /// call may have changed.
    pub(super) fn call_ensures(
        &mut self,
        state: &State,
        callee: &str,
        pre: &[(String, Val)],
        post: &[(String, Val)],
        result: &Val,
    ) {
        let pc = state.pc.clone();
        for fact in self.call_ensures_terms(callee, pre, post, result) {
            self.assume(&pc, fact);
        }
        self.assume_inner_results(state, callee, pre, post, result);
    }

    /// Collects the SMT terms for each `ensures` and returned class invariant
    /// of `callee` without asserting them into `self.facts`, so callers whose
    /// target may trap or remain incomplete can guard them on normal return.
    pub(super) fn call_ensures_terms(
        &mut self,
        callee: &str,
        pre: &[(String, Val)],
        post: &[(String, Val)],
        result: &Val,
    ) -> Vec<String> {
        let mut facts = Vec::new();
        let Some(decl) = self.contract_override.or_else(|| self.cx.decl(callee)) else {
            return facts;
        };
        let decl_module = self.cx.decl_module(decl);
        let mut pre_env: Env = pre.iter().cloned().collect();
        bind_span_views(&mut pre_env);
        let checks_invariant = is_invariant_check(callee);
        // A generator's `ensures` describes its items, which a caller
        // assumes as `next` hands each one out.
        let generator = crate::sema::is_generator_wrapper(decl);
        for clause in &decl.contracts {
            match clause.kind {
                ContractKind::Ensures if generator => {}
                ContractKind::Ensures => {
                    let mut env: Env = post.iter().cloned().collect();
                    bind_span_views(&mut env);
                    env.insert("result".to_string(), result.clone());
                    let mut olds_ok = true;
                    let prev_proving = self.proving;
                    let prev_module = self.spec_module.clone();
                    self.proving = false;
                    if let Some(module_name) = decl_module {
                        self.spec_module = module_name.to_string();
                    }
                    for old in &clause.olds {
                        let mut wd = Vec::new();
                        match self.spec(&old.expr, &pre_env, &mut wd, 0) {
                            Ok(value) => {
                                env.insert(old.name.clone(), value);
                            }
                            Err(_) => olds_ok = false,
                        }
                    }
                    self.spec_module = prev_module;
                    self.proving = prev_proving;
                    if olds_ok {
                        if let Some(fact) = self.clause_assumption_in(clause, &env, decl_module) {
                            facts.push(fact);
                        }
                    }
                }
                ContractKind::Invariant if checks_invariant => {
                    if let Some(fact) = self.clause_assumption_in(clause, &pre_env, decl_module) {
                        facts.push(fact);
                    }
                }
                _ => {}
            }
        }
        if let Some((inv_module, clauses)) = self.guarded_invariant(callee) {
            if let Some((_, receiver)) = post.first() {
                let env: Env = [("self".to_string(), receiver.clone())].into();
                for clause in clauses {
                    if let Some(fact) = self.clause_assumption_in(&clause, &env, Some(&inv_module))
                    {
                        facts.push(fact);
                    }
                }
            }
        }
        // A function returns objects of classes with invariants that hold
        // them, through its result and its `mut` parameters.
        let returned: Vec<Val> = std::iter::once(result.clone())
            .chain(
                post.iter()
                    .filter(|(param, _)| param != "self")
                    .map(|(_, value)| value.clone()),
            )
            .collect();
        for value in &returned {
            if let Some((inv_module, clauses)) = self.record_invariant(value) {
                let env: Env = [("self".to_string(), value.clone())].into();
                for clause in clauses {
                    if let Some(fact) = self.clause_assumption_in(&clause, &env, Some(&inv_module))
                    {
                        facts.push(fact);
                    }
                }
            }
        }
        facts
    }

    /// A named function passed as a callable alias with a contract meets
    /// it: on any arguments the alias's `requires` allows, the function's
    /// `requires` holds, and its `ensures` gives the alias's.
    pub(super) fn prove_callable_refinement(&mut self, state: &State, function: &str, alias: &str) {
        let span = self.span;
        let pc = state.pc.clone();
        let (Some(decl), Some(info)) = (self.cx.decl(function), self.cx.alias_contract(alias))
        else {
            return;
        };
        let fn_module = self.cx.decl_module(decl);
        let alias_module = Some(info.module_name.as_str());
        let display = public_name(function);
        let goals = (|| -> Result<(String, String), String> {
            if decl.params.len() != info.decl.params.len() {
                return Err(format!("`{display}` takes a different number of arguments"));
            }
            let mut alias_env = Env::new();
            let mut function_env = Env::new();
            for ((alias_param, ty), param) in info
                .decl
                .params
                .iter()
                .zip(&info.signature.params)
                .zip(&decl.params)
            {
                let value = self.fresh(ty, &alias_param.name);
                alias_env.insert(alias_param.name.clone(), value.clone());
                function_env.insert(param.name.clone(), value);
            }
            let result = self.fresh(&info.signature.return_type, "result");
            let terms = |clauses: &[ContractClause],
                         kind: ContractKind,
                         env: &Env,
                         proving: bool,
                         module_name: Option<&str>,
                         exec: &mut Self|
             -> Result<String, String> {
                let prev_proving = exec.proving;
                let prev_module = exec.spec_module.clone();
                exec.proving = proving;
                if let Some(m) = module_name {
                    exec.spec_module = m.to_string();
                }
                let out = (|| {
                    let mut parts = Vec::new();
                    for clause in clauses.iter().filter(|clause| clause.kind == kind) {
                        if !clause.olds.is_empty() {
                            return Err("`old` in a callable contract is not modeled yet".into());
                        }
                        let mut env = env.clone();
                        env.insert("result".to_string(), result.clone());
                        let mut wd = Vec::new();
                        let Val::Bool(term) = exec.spec(&clause.condition, &env, &mut wd, 0)?
                        else {
                            return Err("a clause is not a modeled `bool`".into());
                        };
                        parts.extend(wd);
                        parts.push(term);
                    }
                    Ok(conjoin(&parts))
                })();
                exec.spec_module = prev_module;
                exec.proving = prev_proving;
                out
            };
            let alias_requires = terms(
                &info.decl.contracts,
                ContractKind::Requires,
                &alias_env,
                false,
                alias_module,
                self,
            )?;
            let function_requires = terms(
                &decl.contracts,
                ContractKind::Requires,
                &function_env,
                true,
                fn_module,
                self,
            )?;
            let function_ensures = terms(
                &decl.contracts,
                ContractKind::Ensures,
                &function_env,
                false,
                fn_module,
                self,
            )?;
            let alias_ensures = terms(
                &info.decl.contracts,
                ContractKind::Ensures,
                &alias_env,
                true,
                alias_module,
                self,
            )?;
            Ok((
                format!("(=> {alias_requires} {function_requires})"),
                format!("(=> (and {alias_requires} {function_ensures}) {alias_ensures})"),
            ))
        })();
        let (accepts, keeps) = match goals {
            Ok((accepts, keeps)) => (Goal::Holds(accepts), Goal::Holds(keeps)),
            Err(reason) => (Goal::Unsupported(reason.clone()), Goal::Unsupported(reason)),
        };
        let erasing = self.erasing;
        self.erasing = true;
        self.oblige(
            ObligationKind::Requires,
            span,
            format!("`{display}` accepts every call the contract of `{alias}` allows"),
            &pc,
            accepts,
        );
        self.oblige(
            ObligationKind::Ensures,
            span,
            format!("`{display}` keeps the `ensures` of `{alias}`"),
            &pc,
            keeps,
        );
        self.erasing = erasing;
    }

    /// When an implementation of a trait method states its own `requires`,
    /// a call through the trait proves only the trait's: each of the
    /// implementation's must follow from them.
    pub(super) fn prove_weakened_requires(&mut self, state: &State) {
        let name = self.function.name.clone();
        let (Some(decl), Some(trait_method)) = (self.cx.decl(&name), self.cx.implemented(&name))
        else {
            return;
        };
        let decl_module = self.cx.decl_module(decl);
        let trait_module = self.cx.decl_module(trait_method);
        let own: Vec<&ContractClause> = decl
            .contracts
            .iter()
            .filter(|clause| clause.kind == ContractKind::Requires)
            .collect();
        let inherited: Vec<&ContractClause> = trait_method
            .contracts
            .iter()
            .filter(|clause| clause.kind == ContractKind::Requires)
            .collect();
        let same = own.len() == inherited.len()
            && own.iter().zip(&inherited).all(|(a, b)| a.text == b.text);
        if same || own.is_empty() {
            return;
        }
        let mut env: Env = state.env.clone();
        bind_span_views(&mut env);
        let prev_proving = self.proving;
        let prev_module = self.spec_module.clone();
        self.proving = false;
        if let Some(m) = trait_module {
            self.spec_module = m.to_string();
        }
        let mut assumptions = Vec::new();
        for clause in inherited {
            let mut wd = Vec::new();
            if let Ok(Val::Bool(term)) = self.spec(&clause.condition, &env, &mut wd, 0) {
                wd.push(term);
                assumptions.push(conjoin(&wd));
            }
        }
        self.spec_module = prev_module;
        self.proving = prev_proving;
        let assumed = conjoin(&assumptions);
        let display = public_name(&name);
        for clause in own {
            let message = format!(
                "`requires` of `{display}` follows from the trait method's: `{}`",
                clause.text
            );
            let prev_proving = self.proving;
            let prev_module = self.spec_module.clone();
            self.proving = true;
            if let Some(m) = decl_module {
                self.spec_module = m.to_string();
            }
            let mut wd = Vec::new();
            let goal = match self.spec(&clause.condition, &env, &mut wd, 0) {
                Ok(Val::Bool(term)) => {
                    wd.push(term);
                    let consequent = conjoin(&wd);
                    Goal::Holds(if assumed == "true" {
                        consequent
                    } else {
                        format!("(=> {assumed} {consequent})")
                    })
                }
                Ok(_) => Goal::Unsupported("the clause is not a modeled `bool`".into()),
                Err(reason) => Goal::Unsupported(reason),
            };
            self.spec_module = prev_module;
            self.proving = prev_proving;
            self.oblige(
                ObligationKind::Requires,
                clause.span,
                message,
                &state.pc,
                goal,
            );
        }
    }

    /// On entry, each `requires` that the contract model reads holds and is
    /// well-defined: every call proves it.
    pub(super) fn assume_entry_requires(&mut self, state: &State) {
        let name = self.function.name.clone();
        let Some(decl) = self.cx.entry_decl(&name) else {
            return;
        };
        let decl_module = self.cx.decl_module(decl);
        let mut env: Env = state.env.clone();
        bind_span_views(&mut env);
        for clause in &decl.contracts {
            let skipped = self
                .skipped_requires
                .is_some_and(|(span, _)| span == clause.span);
            if clause.kind == ContractKind::Requires && !skipped {
                self.assume_clause_in(state, clause, &env, decl_module);
            }
        }
    }

    /// On entry to a public method of a class with invariants that takes
    /// `mut self` or `self`, the invariants hold: every caller proves them.
    pub(super) fn assume_entry_invariant(&mut self, state: &State) {
        let name = self.function.name.clone();
        let Some((inv_module, clauses)) = self.guarded_invariant(&name) else {
            return;
        };
        let Some(receiver) = state.env.get("self").cloned() else {
            return;
        };
        let env: Env = [("self".to_string(), receiver)].into();
        for clause in clauses {
            self.assume_clause_in(state, &clause, &env, Some(&inv_module));
        }
    }

    /// On entry, each parameter that is an object of a class with
    /// invariants holds them: every call proves it.
    pub(super) fn assume_entry_parameters(&mut self, state: &State) {
        let values: Vec<Val> = self
            .function
            .params
            .iter()
            .filter_map(|param| state.env.get(&param.name).cloned())
            .collect();
        self.assume_record_invariants(state, &values);
        self.assume_inner_parameters(state);
    }

    /// The invariant clauses that hold on entry to `callee` and on its
    /// return. For a public method of a class with invariants they are
    /// checked when the program runs if it takes `mut self`, and each call
    /// is proved to keep them if it takes `self`. For a method of a trait
    /// implementation no run checks them: each call that names the method
    /// proves them, and a call on a trait object relies on the object
    /// holding them (see `verify_guard`). A call whose implementation is
    /// picked at run time names no class.
    pub(super) fn guarded_invariant(&self, callee: &str) -> Option<(String, Vec<ContractClause>)> {
        if self.dynamic_call {
            return None;
        }
        let class = match self.cx.impl_guard(callee) {
            Some(class) => class,
            None => {
                let decl = self.cx.decl(callee)?;
                if !decl.public
                    || !matches!(
                        decl.receiver,
                        Some(
                            crate::ast::ReceiverKind::BorrowMut | crate::ast::ReceiverKind::Borrow
                        )
                    )
                {
                    return None;
                }
                base_name(callee).rsplit_once('.')?.0
            }
        };
        let (module_name, clauses) = self.cx.class_invariant(class)?;
        (!clauses.is_empty()).then(|| (module_name.to_string(), clauses.to_vec()))
    }

    /// A value that becomes a trait object holds its class invariant when
    /// a trait implementation method of its class assumes it, and so do
    /// the objects inside it: a call on the object proves nothing about
    /// what it holds.
    pub(super) fn prove_held_invariant(&mut self, state: &State, value: &Val) {
        let Val::Record(class, _) = value else {
            return;
        };
        if !self.cx.guards_class(class) {
            return;
        }
        self.prove_held_objects(state, class, value);
        let (inv_module, clauses) = self.record_invariant(value).expect("a guarded class");
        let env: Env = [("self".to_string(), value.clone())].into();
        let erasing = self.erasing;
        self.erasing = true;
        for clause in clauses {
            let message = format!(
                "class invariant holds for the value a trait object takes: `{}`",
                clause.text
            );
            self.prove_clause_in(
                state,
                ObligationKind::ClassInvariant,
                self.span,
                message,
                &clause,
                &env,
                Some(&inv_module),
            );
        }
        self.erasing = erasing;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prove_clause_in(
        &mut self,
        state: &State,
        kind: ObligationKind,
        span: Span,
        message: String,
        clause: &ContractClause,
        env: &Env,
        module_name: Option<&str>,
    ) {
        let prev_proving = self.proving;
        let prev_module = self.spec_module.clone();
        self.proving = true;
        if let Some(m) = module_name {
            self.spec_module = m.to_string();
        }
        let mut wd = Vec::new();
        let goal = match self.spec(&clause.condition, env, &mut wd, 0) {
            Ok(Val::Bool(term)) => {
                wd.push(term);
                Goal::Holds(conjoin(&wd))
            }
            Ok(_) => Goal::Unsupported("the clause is not a modeled `bool`".into()),
            Err(reason) => Goal::Unsupported(reason),
        };
        self.spec_module = prev_module;
        self.proving = prev_proving;
        self.oblige(kind, span, message, &state.pc, goal);
    }

    pub(super) fn clause_assumption_in(
        &mut self,
        clause: &ContractClause,
        env: &Env,
        module_name: Option<&str>,
    ) -> Option<String> {
        let prev_proving = self.proving;
        let prev_module = self.spec_module.clone();
        self.proving = false;
        if let Some(m) = module_name {
            self.spec_module = m.to_string();
        }
        let mut wd = Vec::new();
        let fact = match self.spec(&clause.condition, env, &mut wd, 0) {
            Ok(Val::Bool(term)) => {
                wd.push(term);
                Some(conjoin(&wd))
            }
            _ => None,
        };
        self.spec_module = prev_module;
        self.proving = prev_proving;
        fact
    }

    fn assume_clause_in(
        &mut self,
        state: &State,
        clause: &ContractClause,
        env: &Env,
        module_name: Option<&str>,
    ) {
        if let Some(fact) = self.clause_assumption_in(clause, env, module_name) {
            let pc = state.pc.clone();
            self.assume(&pc, fact);
        }
    }

    /// The value of a specification expression. Each condition the
    /// expression needs to be well-defined is pushed to `wd`.
    pub(super) fn spec(
        &mut self,
        expr: &Expr,
        env: &Env,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<Val, String> {
        match &expr.kind {
            ExprKind::Int(value) => Ok(Val::Int(value.to_string(), IntTy::INT64)),
            ExprKind::Bool(value) => Ok(Val::Bool(value.to_string())),
            ExprKind::Float(value) => Ok(Val::Float(FloatTy::literal(*value), FloatTy::F64)),
            ExprKind::DurationNanos(nanoseconds) => Ok(super::waits::literal(*nanoseconds)),
            ExprKind::String(text) => smt_string(text)
                .map(Val::Str)
                .ok_or("this string literal is not modeled yet".to_string()),
            ExprKind::Name(name) => env
                .get(name)
                .or_else(|| self.cx.constant(&self.spec_module, name))
                .cloned()
                .ok_or(format!("`{name}` is not modeled in contracts yet")),
            ExprKind::Group(inner) => self.spec(inner, env, wd, depth),
            ExprKind::Unary { op, expr: inner } => {
                let value = self.spec(inner, env, wd, depth)?;
                match (op, value) {
                    (UnaryOp::Not, Val::Bool(term)) => Ok(Val::Bool(not(&term))),
                    (UnaryOp::Neg, Val::Float(term, float)) => {
                        Ok(Val::Float(format!("(fp.neg {term})"), float))
                    }
                    (UnaryOp::Neg, Val::Int(term, ty)) => {
                        if let Some(n) = parse_smt_int(&term) {
                            if let Some(neg) = n.checked_neg() {
                                if !ty.contains_literal(neg) {
                                    wd.push("false".to_string());
                                }
                                return Ok(Val::Int(lit(neg), ty));
                            }
                        }
                        let result = format!("(- {term})");
                        wd.push(ty.contains(&result));
                        Ok(Val::Int(result, ty))
                    }
                    (UnaryOp::BitNot, Val::Int(term, ty)) if ty.modeled() => {
                        Ok(Val::Int(self.bitnot(&term, ty), ty))
                    }
                    _ => Err("this unary operator is not modeled in contracts yet".into()),
                }
            }
            ExprKind::Binary { op, left, right } => {
                self.spec_binary(*op, left, right, env, wd, depth)
            }
            ExprKind::Cast { expr: inner, ty } => {
                let value = self.spec(inner, env, wd, depth)?;
                super::integers::spec_cast(value, ty, wd)
            }
            ExprKind::CompareChain { first, links } => {
                let mut previous = self.spec(first, env, wd, depth)?;
                let mut parts = Vec::new();
                for link in links {
                    let next = self.spec(&link.operand, env, wd, depth)?;
                    let op = match link.op {
                        CompareOp::Eq => BinaryOp::Eq,
                        CompareOp::NotEq => BinaryOp::NotEq,
                        CompareOp::Less => BinaryOp::Less,
                        CompareOp::LessEq => BinaryOp::LessEq,
                        CompareOp::Greater => BinaryOp::Greater,
                        CompareOp::GreaterEq => BinaryOp::GreaterEq,
                        CompareOp::In | CompareOp::NotIn => {
                            let held = self.membership(&previous, &next)?;
                            parts.push(if link.op == CompareOp::In {
                                held
                            } else {
                                not(&held)
                            });
                            previous = next;
                            continue;
                        }
                    };
                    parts.push(compare(op, &previous, &next)?);
                    previous = next;
                }
                Ok(Val::Bool(conjoin(&parts)))
            }
            ExprKind::Membership {
                value,
                container,
                negated,
                ..
            } => {
                let item = self.spec(value, env, wd, depth)?;
                let collection = self.spec(container, env, wd, depth)?;
                let held = self.membership(&item, &collection)?;
                Ok(Val::Bool(if *negated { not(&held) } else { held }))
            }
            ExprKind::Conditional {
                then_expr,
                condition,
                else_expr,
            } => {
                let Val::Bool(condition) = self.spec(condition, env, wd, depth)? else {
                    return Err("a condition is not a modeled `bool`".into());
                };
                if condition == "true" {
                    return self.spec(then_expr, env, wd, depth);
                }
                if condition == "false" {
                    return self.spec(else_expr, env, wd, depth);
                }
                let mut then_wd = Vec::new();
                let then_value = self.spec(then_expr, env, &mut then_wd, depth)?;
                let mut else_wd = Vec::new();
                let else_value = self.spec(else_expr, env, &mut else_wd, depth)?;
                if !then_wd.is_empty() {
                    wd.push(format!("(=> {condition} {})", conjoin(&then_wd)));
                }
                if !else_wd.is_empty() {
                    wd.push(format!("(=> {} {})", not(&condition), conjoin(&else_wd)));
                }
                match (then_value, else_value) {
                    (Val::Int(a, aty), Val::Int(b, bty)) => {
                        let ty = select_int_ty(then_expr, aty, bty);
                        Ok(Val::Int(format!("(ite {condition} {a} {b})"), ty))
                    }
                    (Val::Bool(a), Val::Bool(b)) => {
                        Ok(Val::Bool(format!("(ite {condition} {a} {b})")))
                    }
                    (Val::Str(a), Val::Str(b)) => {
                        Ok(Val::Str(format!("(ite {condition} {a} {b})")))
                    }
                    (Val::Float(a, aty), Val::Float(b, bty)) => {
                        let float = wider_of(aty, bty);
                        Ok(Val::Float(
                            format!(
                                "(ite {condition} {} {})",
                                float.convert(&a, aty),
                                float.convert(&b, bty)
                            ),
                            float,
                        ))
                    }
                    _ => Err("a conditional of this type is not modeled yet".into()),
                }
            }
            ExprKind::Match {
                scrutinee, arms, ..
            } => self.spec_match(scrutinee, arms, env, wd, depth),
            ExprKind::Index { object, index } => {
                let object = self.spec(object, env, wd, depth)?;
                match object {
                    Val::List { ref len, .. } => {
                        let Val::Int(index, _) = self.spec(index, env, wd, depth)? else {
                            return Err("a list index is not a modeled integer".into());
                        };
                        wd.push(format!("(and (<= (- {len}) {index}) (< {index} {len}))"));
                        let len = len.clone();
                        // Under a quantifier the index names a bound
                        // variable, which no declared constant may use.
                        if index.contains("!q") {
                            let Val::List {
                                data: Some(data),
                                elem,
                                ..
                            } = &object
                            else {
                                return Err("elements of this type are not modeled yet".into());
                            };
                            let index = format!("(ite (< {index} 0) (+ {index} {len}) {index})");
                            return Ok(self.store_select(data, elem, &index));
                        }
                        let index = self.normalize_index(&len, &index);
                        match self.element(&object, &index, "element") {
                            Val::Opaque => Err("elements of this type are not modeled yet".into()),
                            value => Ok(value),
                        }
                    }
                    Val::Map {
                        keys,
                        values,
                        rows,
                        key: key_type,
                        value,
                        ..
                    } => {
                        let key = match self.spec(index, env, wd, depth)? {
                            Val::Int(term, _) | Val::Str(term) => term,
                            _ => return Err("a dict key is not a modeled value".into()),
                        };
                        wd.push(format!("(select {keys} {key})"));
                        let Some(values) = values else {
                            let Some(rows) = rows else {
                                return Err("values of this type are not modeled yet".into());
                            };
                            let sort = super::exec::key_sort(&key_type)
                                .ok_or("a dict key is not a modeled value")?;
                            let at = self.key_index(sort, &key);
                            let read = self.store_select(&rows, &value, &at);
                            return Ok(if key.contains("!q") {
                                read
                            } else {
                                self.name_scalars(read, "value")
                            });
                        };
                        let read = scalar_val(format!("(select {values} {key})"), &value);
                        // Under a quantifier the key names a bound
                        // variable, which no declared constant may use.
                        Ok(if key.contains("!q") {
                            read
                        } else {
                            self.name_scalars(read, "value")
                        })
                    }
                    Val::Tuple(items) => match &index.kind {
                        ExprKind::Int(position) => items
                            .get(*position as usize)
                            .cloned()
                            .ok_or("tuple index out of range".to_string()),
                        _ => Err("a tuple index must be a literal".into()),
                    },
                    Val::Str(text) => {
                        let index = self.spec(index, env, wd, depth)?;
                        self.spec_text(&text, "char_at", &[index], wd)
                    }
                    _ => Err("indexing this type is not modeled in contracts yet".into()),
                }
            }
            ExprKind::Slice {
                object, start, end, ..
            } => self.spec_slice(object, [start, end], env, wd, depth),
            ExprKind::FString(parts) => self.spec_format(parts, env, wd, depth),
            ExprKind::IsNone { value, negated, .. } => {
                let value = self.spec(value, env, wd, depth)?;
                self.spec_is_none(&value, *negated)
            }
            ExprKind::Member { object, field } => {
                match self.spec_object(object, field, env, wd, depth)? {
                    value @ Val::Enum(..) => Ok(value),
                    Val::Record(_, fields) => fields
                        .iter()
                        .find(|(name, _)| name == field)
                        .map(|(_, value)| value.clone())
                        .ok_or(format!("field `{field}` is not modeled")),
                    _ => Err(format!("`.{field}` on this value is not modeled yet")),
                }
            }
            ExprKind::Call { callee, args } => {
                if let ExprKind::Member { object, field } = &callee.kind {
                    if let Some(module_path) = self.spec_module_path(object, env) {
                        if args.iter().any(|arg| arg.name.is_some()) {
                            return Err("keyword arguments in contracts are not modeled yet".into());
                        }
                        if module_path == "math"
                            && matches!(field.as_str(), "is_nan" | "is_inf" | "is_finite")
                        {
                            let arg = self.spec(&args[0].value, env, wd, depth)?;
                            return self
                                .math_value(field, &[arg])
                                .map(|(value, _)| value)
                                .ok_or_else(|| {
                                    format!("the argument of `math.{field}` is not modeled")
                                });
                        }
                        let Some(spec) = self.cx.spec_def(&format!("{module_path}::{field}"))
                        else {
                            return Err(format!(
                                "`{module_path}.{field}` is not modeled in contracts yet"
                            ));
                        };
                        let mut values = Vec::new();
                        for arg in args {
                            values.push(self.spec(&arg.value, env, wd, depth)?);
                        }
                        return self.spec_call(spec, values, wd, depth);
                    }
                    // A `spec def` method of the receiver's class.
                    let receiver = self.spec(object, env, wd, depth)?;
                    if let (Val::Int(value, ty), Some(method)) = (&receiver, BitMethod::of(field)) {
                        let count = if let [arg] = args.as_slice() {
                            let Val::Int(count, _) = self.spec(&arg.value, env, wd, depth)? else {
                                return Err("the rotation count is not a modeled integer".into());
                            };
                            wd.push(format!("(>= {count} 0)"));
                            Some(count)
                        } else {
                            None
                        };
                        return Ok(self
                            .bit_terms
                            .evaluate(method, value, *ty, count.as_deref()));
                    }
                    if let ([], Some(value)) =
                        (args.as_slice(), super::tensor::read(&receiver, field))
                    {
                        return Ok(value);
                    }
                    let parts = array_parts(&receiver).or_else(|| tensor_parts(&receiver));
                    if let Some((len, rank, dims)) = parts {
                        return match field.as_str() {
                            "len" => Ok(Val::Int(len, IntTy::INT64)),
                            "shape" => Ok(array_shape(rank, dims)),
                            _ => Err(format!("`Array.{field}` is not modeled in contracts yet")),
                        };
                    }
                    // `.len()` of a list, dict or set is its length, as
                    // `len(...)` is.
                    if let (
                        Val::List { len, .. } | Val::Map { len, .. } | Val::Set { len, .. },
                        "len",
                        [],
                    ) = (&receiver, field.as_str(), args.as_slice())
                    {
                        return Ok(Val::Int(len.clone(), IntTy::INT64));
                    }
                    // `is_ok()` and `is_err()` of a `Result` test its
                    // variant.
                    if let (Val::Enum(name, tag, _), "is_ok" | "is_err", []) =
                        (&receiver, field.as_str(), args.as_slice())
                    {
                        let variant = if field == "is_ok" { "Ok" } else { "Err" };
                        if let Some(index) = self.cx.variant_index(name, variant) {
                            return Ok(Val::Bool(format!("(= {tag} {index})")));
                        }
                    }
                    if let (Val::List { .. }, "contains", [arg]) =
                        (&receiver, field.as_str(), args.as_slice())
                    {
                        let item = self.spec(&arg.value, env, wd, depth)?;
                        return self.membership(&item, &receiver).map(Val::Bool);
                    }
                    if let Val::Str(text) = &receiver {
                        let mut values = Vec::new();
                        for arg in args {
                            values.push(self.spec(&arg.value, env, wd, depth)?);
                        }
                        return self.spec_text(text, field, &values, wd);
                    }
                    let Val::Record(class, _) = &receiver else {
                        return Err(format!(
                            "`.{field}(...)` on this value is not modeled in contracts yet"
                        ));
                    };
                    let Some(spec) = self.cx.spec_def(&format!("{class}.{field}")) else {
                        return Err(format!(
                            "`{class}.{field}` is not a `spec def`; it is not modeled in contracts"
                        ));
                    };
                    if args.iter().any(|arg| arg.name.is_some()) {
                        return Err("keyword arguments in contracts are not modeled yet".into());
                    }
                    let mut values = vec![receiver];
                    for arg in args {
                        values.push(self.spec(&arg.value, env, wd, depth)?);
                    }
                    return self.spec_call(spec, values, wd, depth);
                }
                let ExprKind::Name(name) = &callee.kind else {
                    return Err("only `len`, `abs`, `min`, `max`, and `spec def` calls are modeled in contracts yet".into());
                };
                if args.iter().any(|arg| arg.name.is_some()) {
                    return Err("keyword arguments in contracts are not modeled yet".into());
                }
                if let ("all" | "any", [arg]) = (name.as_str(), args.as_slice()) {
                    return self.quantifier(name == "all", &arg.value, env, wd, depth);
                }
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.spec(&arg.value, env, wd, depth)?);
                }
                if let ("len", [value]) = (name.as_str(), values.as_slice()) {
                    if let Some((len, ..)) = array_parts(value) {
                        return Ok(Val::Int(len, IntTy::INT64));
                    }
                }
                match (name.as_str(), values.as_slice()) {
                    (
                        "len",
                        [Val::List { len, .. } | Val::Map { len, .. } | Val::Set { len, .. }],
                    ) => Ok(Val::Int(len.clone(), IntTy::INT64)),
                    ("len", [Val::Str(text)]) => {
                        Ok(Val::Int(format!("(str.len {text})"), IntTy::INT64))
                    }
                    ("str", [value]) => self.spec_display(value),
                    ("abs", [Val::Float(term, float)]) => {
                        Ok(Val::Float(format!("(fp.abs {term})"), *float))
                    }
                    ("abs", [Val::Int(term, ty)]) => {
                        if let Some(n) = parse_smt_int(term) {
                            if let Some(abs_n) = n.checked_abs() {
                                if !ty.contains_literal(abs_n) {
                                    wd.push("false".to_string());
                                }
                                return Ok(Val::Int(lit(abs_n), *ty));
                            }
                        }
                        let result = format!("(ite (< {term} 0) (- {term}) {term})");
                        wd.push(ty.contains(&result));
                        Ok(Val::Int(result, *ty))
                    }
                    ("sqrt", [Val::Float(x, ty)]) => Ok(Val::Float(
                        self.defined_or(format!("(fp.sqrt RNE {x})")),
                        *ty,
                    )),
                    ("min" | "max", [Val::Float(a, aty), Val::Float(b, bty)]) => {
                        let ty = wider_of(*aty, *bty);
                        let term = super::float::extremum(
                            name == "min",
                            &ty.convert(a, *aty),
                            &ty.convert(b, *bty),
                        );
                        Ok(Val::Float(self.defined_or(term), ty))
                    }
                    ("min" | "max", [Val::Int(a, aty), Val::Int(b, bty)]) => {
                        let ty = match args.first() {
                            Some(first) => select_int_ty(&first.value, *aty, *bty),
                            None => *aty,
                        };
                        if let (Some(lhs_n), Some(rhs_n)) = (parse_smt_int(a), parse_smt_int(b)) {
                            let picked = if name == "min" {
                                lhs_n.min(rhs_n)
                            } else {
                                lhs_n.max(rhs_n)
                            };
                            return Ok(Val::Int(lit(picked), ty));
                        }
                        let op = if name == "min" { "<=" } else { ">=" };
                        Ok(Val::Int(format!("(ite ({op} {a} {b}) {a} {b})"), ty))
                    }
                    _ => {
                        let Some(spec) = self.cx.spec_def_in(&self.spec_module, name) else {
                            return Err(format!("`{name}` is not modeled in contracts yet"));
                        };
                        self.spec_call(spec, values, wd, depth)
                    }
                }
            }
            _ => Err("this expression is not modeled in contracts yet".into()),
        }
    }

    fn spec_module_path(&self, expr: &Expr, env: &Env) -> Option<String> {
        let dotted = dotted_expr_path(expr)?;
        let root = dotted.split('.').next().unwrap_or(&dotted);
        if env.contains_key(root) {
            return None;
        }
        self.cx.resolve_module_path(&self.spec_module, &dotted)
    }

    /// A `match` expression in a contract: each arm is taken where its
    /// pattern and guard hold and no earlier arm's do, so the value is a
    /// chain of `ite` terms. A pattern binds the payloads it names.
    fn spec_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchExprArm],
        env: &Env,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<Val, String> {
        let value = self.spec(scrutinee, env, wd, depth)?;
        let mut taken = Vec::new();
        let mut earlier: Vec<String> = Vec::new();
        for arm in arms {
            let mut bound = env.clone();
            let mut test = self.pattern_test(&arm.pattern, &value, &mut bound)?;
            let mut arm_wd = Vec::new();
            if let Some(guard) = &arm.guard {
                let Val::Bool(guard) = self.spec(guard, &bound, &mut arm_wd, depth)? else {
                    return Err("a `match` guard is not a modeled `bool`".into());
                };
                test = super::exec::and(&test, &guard);
            }
            let result = self.spec(&arm.value, &bound, &mut arm_wd, depth)?;
            let reached = conjoin(
                &earlier
                    .iter()
                    .map(|test| not(test))
                    .chain(std::iter::once(test.clone()))
                    .collect::<Vec<_>>(),
            );
            if !arm_wd.is_empty() {
                wd.push(format!("(=> {reached} {})", conjoin(&arm_wd)));
            }
            earlier.push(test.clone());
            taken.push((test, result, &arm.value));
        }
        // The arms cover every value, as the checker requires, so the last
        // one is taken where no other is.
        let Some((_, last, _)) = taken.pop() else {
            return Err("a `match` without arms is not modeled".into());
        };
        let mut value = last;
        while let Some((test, result, expr)) = taken.pop() {
            value = ite_val(&test, result, value, expr)?;
        }
        Ok(value)
    }

    /// The condition under which `pattern` matches `value`, with the names
    /// it binds added to `bound`.
    fn pattern_test(
        &mut self,
        pattern: &Pattern,
        value: &Val,
        bound: &mut Env,
    ) -> Result<String, String> {
        match (pattern, value) {
            (Pattern::Wildcard(_), _) => Ok("true".into()),
            (Pattern::Binding(binding), _) => {
                bound.insert(binding.name.clone(), value.clone());
                Ok("true".into())
            }
            (Pattern::Variant(variant), Val::Enum(name, tag, payloads)) => {
                let index = self
                    .cx
                    .variant_index(name, &variant.variant_name)
                    .ok_or("this variant is not modeled in contracts yet")?;
                let items = payloads
                    .get(index)
                    .ok_or("this variant is not modeled in contracts yet")?;
                if items.len() != variant.subpatterns.len() {
                    return Err("this variant pattern is not modeled in contracts yet".into());
                }
                let mut parts = vec![format!("(= {tag} {index})")];
                for (sub, item) in variant.subpatterns.iter().zip(items) {
                    parts.push(self.pattern_test(sub, item, bound)?);
                }
                Ok(conjoin(&parts))
            }
            (Pattern::Tuple(tuple), Val::Tuple(items)) if tuple.elements.len() == items.len() => {
                let mut parts = Vec::new();
                for (sub, item) in tuple.elements.iter().zip(items) {
                    parts.push(self.pattern_test(sub, item, bound)?);
                }
                Ok(conjoin(&parts))
            }
            (Pattern::Literal(literal), _) => {
                let expected = match (&literal.kind, value) {
                    (LiteralPatternKind::Int(number), Val::Int(..)) => lit(number
                        .to_string()
                        .parse::<i128>()
                        .map_err(|_| "this literal is not modeled in contracts yet")?),
                    (LiteralPatternKind::Bool(flag), Val::Bool(_)) => flag.to_string(),
                    (LiteralPatternKind::String(text), Val::Str(_)) => {
                        smt_string(text).ok_or("this literal is not modeled in contracts yet")?
                    }
                    _ => return Err("this literal pattern is not modeled in contracts yet".into()),
                };
                let (Val::Int(term, _) | Val::Bool(term) | Val::Str(term)) = value else {
                    return Err("this literal pattern is not modeled in contracts yet".into());
                };
                Ok(format!("(= {term} {expected})"))
            }
            (Pattern::Or(or), _) => {
                let mut parts = Vec::new();
                for alternative in &or.alternatives {
                    let mut inner = bound.clone();
                    parts.push(self.pattern_test(alternative, value, &mut inner)?);
                    if inner.len() != bound.len() {
                        return Err(
                            "an alternative that binds a name is not modeled in contracts yet"
                                .into(),
                        );
                    }
                }
                Ok(format!("(or {})", parts.join(" ")))
            }
            _ => Err("this pattern is not modeled in contracts yet".into()),
        }
    }

    /// Whether `item` is in `collection`: a key of a `dict`, an element of
    /// a `set` or a list, or a part of a `str`.
    fn membership(&mut self, item: &Val, collection: &Val) -> Result<String, String> {
        match (item, collection) {
            (Val::Int(key, _) | Val::Str(key), Val::Map { keys, key: ty, .. })
                if key_sort(ty).is_some() =>
            {
                Ok(format!("(select {keys} {key})"))
            }
            (Val::Int(key, _) | Val::Str(key), Val::Set { members, .. }) => {
                Ok(format!("(select {members} {key})"))
            }
            (Val::Str(part), Val::Str(text)) => Ok(format!("(str.contains {text} {part})")),
            (
                _,
                Val::List {
                    len,
                    data: Some(data),
                    elem,
                },
            ) => {
                let k = self.bound_name();
                let element = self.store_select(data, elem, &k);
                let equal = structural_eq(item, &element)
                    .ok_or("membership of this value is not modeled yet".to_string())?;
                Ok(format!(
                    "(exists (({k} Int)) (and (<= 0 {k}) (< {k} {len}) {equal}))"
                ))
            }
            _ => Err("membership in this collection is not modeled in contracts yet".into()),
        }
    }

    pub(super) fn spec_call(
        &mut self,
        spec: &FunctionDecl,
        values: Vec<Val>,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<Val, String> {
        let all_concrete = !values.is_empty() && values.iter().all(is_concrete_val);
        // An opaque spec hides its body from concrete calls too.
        if !all_concrete || spec.opaque {
            if let Some(named) = self.spec_call_by_name(spec, &values, wd, depth)? {
                return Ok(named);
            }
        }
        let limit = if all_concrete {
            MAX_CONCRETE_SPEC_DEPTH
        } else {
            MAX_SPEC_DEPTH
        };
        let call_key = (
            std::ptr::from_ref(spec) as usize,
            values
                .iter()
                .map(|val| format!("{val:?}"))
                .collect::<Vec<_>>(),
        );
        if depth >= limit || self.active_specs.contains(&call_key) {
            // A recursive `spec def` with a measure has a name the solver
            // knows (ADR-0242): past the limit, the call is that name.
            if self.spec_terminates_by_measure(spec) {
                if let Some(named) = self.spec_application(spec, &values) {
                    return Ok(named);
                }
            }
            if self.proving {
                wd.push(self.spec_cutoff(&spec.name, limit));
                self.spec_limit_hit = Some(limit);
            }
            return match self.cx.spec_return_type(spec) {
                Some(Type::Unit) => Ok(Val::Unit),
                Some(ty) if !self.bound_vars.is_empty() => {
                    self.fresh_under_binders(ty, &spec.name).ok_or_else(|| {
                        format!("`spec def {}` unfolds more than {limit} levels", spec.name)
                    })
                }
                Some(ty) => {
                    let what = super::shapes::spec_cutoff_name(&spec.name, limit);
                    let fresh = self.unmodeled(what, |exec| exec.fresh(ty, &spec.name));
                    if matches!(fresh, Val::Opaque) {
                        Err(format!(
                            "`spec def {}` unfolds more than {limit} levels",
                            spec.name
                        ))
                    } else {
                        Ok(fresh)
                    }
                }
                None => Err(format!(
                    "`spec def {}` unfolds more than {limit} levels",
                    spec.name
                )),
            };
        }
        self.unfold_spec(spec, values, call_key, wd, depth)
            .map(|(result, _)| result)
    }

    /// The value of `spec`'s body at `values`, with each `requires` it
    /// states pushed to `wd` and returned as well.
    pub(super) fn unfold_spec(
        &mut self,
        spec: &FunctionDecl,
        values: Vec<Val>,
        call_key: (usize, Vec<String>),
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<(Val, Vec<String>), String> {
        let names: Vec<String> = spec
            .receiver
            .map(|_| "self".to_string())
            .into_iter()
            .chain(spec.params.iter().map(|param| param.name.clone()))
            .collect();
        if values.len() != names.len() {
            return Err(format!("`spec def {}` takes default arguments", spec.name));
        }
        let env: Env = names.into_iter().zip(values).collect();
        let prev_module = self.spec_module.clone();
        if let Some(module_name) = self.cx.decl_module(spec) {
            self.spec_module = module_name.to_string();
        }
        self.active_specs.push(call_key);
        let mut requires = Vec::new();
        let result = (|| {
            // Each `requires` must hold where the `spec def` is used.
            for clause in &spec.contracts {
                if clause.kind != ContractKind::Requires {
                    continue;
                }
                match self.spec(&clause.condition, &env, wd, depth + 1)? {
                    Val::Bool(term) => {
                        wd.push(term.clone());
                        requires.push(term);
                    }
                    _ => return Err("a `spec def` `requires` is not a modeled `bool`".into()),
                }
            }
            let body = spec
                .body
                .iter()
                .find_map(|stmt| match stmt {
                    Stmt::Return(ret) => ret.value.as_ref(),
                    _ => None,
                })
                .expect("a checked `spec def` body is one `return`");
            let result = self.spec(body, &env, wd, depth + 1)?;
            if let (Val::Int(term, _), Some(ret_int)) =
                (&result, self.cx.spec_return_type(spec).and_then(IntTy::of))
            {
                return Ok(Val::Int(term.clone(), ret_int));
            }
            Ok(result)
        })();
        self.active_specs.pop();
        self.spec_module = prev_module;
        result.map(|value| (value, requires))
    }

    fn spec_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        env: &Env,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<Val, String> {
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            let Val::Bool(a) = self.spec(left, env, wd, depth)? else {
                return Err("a logical operand is not a modeled `bool`".into());
            };
            if op == BinaryOp::And && a == "false" {
                return Ok(Val::Bool("false".to_string()));
            }
            if op == BinaryOp::Or && a == "true" {
                return Ok(Val::Bool("true".to_string()));
            }
            if (op == BinaryOp::And && a == "true") || (op == BinaryOp::Or && a == "false") {
                return self.spec(right, env, wd, depth);
            }
            let mut right_wd = Vec::new();
            let Val::Bool(b) = self.spec(right, env, &mut right_wd, depth)? else {
                return Err("a logical operand is not a modeled `bool`".into());
            };
            let guard = if op == BinaryOp::And {
                a.clone()
            } else {
                not(&a)
            };
            if !right_wd.is_empty() {
                wd.push(format!("(=> {guard} {})", conjoin(&right_wd)));
            }
            let symbol = if op == BinaryOp::And { "and" } else { "or" };
            return Ok(Val::Bool(format!("({symbol} {a} {b})")));
        }
        let lhs = self.spec(left, env, wd, depth)?;
        let rhs = self.spec(right, env, wd, depth)?;
        // Any operator but `==` reads a union as the member it holds.
        let (lhs, rhs) = if matches!(op, BinaryOp::Eq | BinaryOp::NotEq) {
            (lhs, rhs)
        } else {
            (self.spec_member(lhs, wd), self.spec_member(rhs, wd))
        };
        if let Some(value) = super::waits::spec_arithmetic(op, &lhs, &rhs, wd) {
            return Ok(value);
        }
        match op {
            BinaryOp::Eq
            | BinaryOp::NotEq
            | BinaryOp::Less
            | BinaryOp::LessEq
            | BinaryOp::Greater
            | BinaryOp::GreaterEq => compare(op, &lhs, &rhs).map(Val::Bool),
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div
                if matches!((&lhs, &rhs), (Val::Float(..), Val::Float(..))) =>
            {
                let (Val::Float(a, aty), Val::Float(b, bty)) = (&lhs, &rhs) else {
                    unreachable!("matched above")
                };
                let float = wider_of(*aty, *bty);
                let (a, b) = (float.convert(a, *aty), float.convert(b, *bty));
                let symbol = match op {
                    BinaryOp::Add => "fp.add",
                    BinaryOp::Sub => "fp.sub",
                    BinaryOp::Mul => "fp.mul",
                    _ => {
                        // A contract expression has no MIR instruction of its own.
                        // Use the same divisor check as a division in the body.
                        use crate::mir::checks::{binary_trap, NumericKind};
                        let kind = match float {
                            FloatTy::F32 => NumericKind::Float32,
                            FloatTy::F64 => NumericKind::Float64,
                        };
                        if binary_trap(op, kind, kind).checks_divisor() {
                            wd.push(format!("(not (fp.isZero {b}))"));
                        }
                        "fp.div"
                    }
                };
                Ok(Val::Float(
                    self.defined_or(format!("({symbol} RNE {a} {b})")),
                    float,
                ))
            }
            BinaryOp::Add if matches!((&lhs, &rhs), (Val::Str(_), Val::Str(_))) => {
                let (Val::Str(a), Val::Str(b)) = (&lhs, &rhs) else {
                    unreachable!("matched above")
                };
                Ok(Val::Str(format!("(str.++ {a} {b})")))
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::FloorDiv | BinaryOp::Mod => {
                let (Val::Int(a, aty), Val::Int(b, bty)) = (&lhs, &rhs) else {
                    return Err("arithmetic on these operands is not modeled yet".into());
                };
                let ty = select_int_ty(left, *aty, *bty);
                if matches!(op, BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul) {
                    if let (Some(lhs_n), Some(rhs_n)) = (parse_smt_int(a), parse_smt_int(b)) {
                        let folded = match op {
                            BinaryOp::Add => lhs_n.checked_add(rhs_n),
                            BinaryOp::Sub => lhs_n.checked_sub(rhs_n),
                            BinaryOp::Mul => lhs_n.checked_mul(rhs_n),
                            _ => None,
                        };
                        match folded {
                            Some(res) => {
                                if !ty.contains_literal(res) {
                                    wd.push("false".to_string());
                                }
                                return Ok(Val::Int(lit(res), ty));
                            }
                            None => {
                                wd.push("false".to_string());
                            }
                        }
                    }
                }
                let term = match op {
                    BinaryOp::Add => format!("(+ {a} {b})"),
                    BinaryOp::Sub => format!("(- {a} {b})"),
                    BinaryOp::Mul => format!("(* {a} {b})"),
                    _ => {
                        wd.push(format!("(not (= {b} 0))"));
                        division_term(op, a, b)
                    }
                };
                wd.push(ty.contains(&term));
                Ok(Val::Int(term, ty))
            }
            BinaryOp::Pow => {
                let literal_left = matches!(left.kind, ExprKind::Int(_));
                self.spec_pow(&lhs, &rhs, literal_left, wd)
            }
            BinaryOp::BitAnd
            | BinaryOp::BitOr
            | BinaryOp::BitXor
            | BinaryOp::Shl
            | BinaryOp::Shr => {
                let literal_left = matches!(left.kind, ExprKind::Int(_));
                self.spec_bits(op, &lhs, &rhs, literal_left, wd)
            }
            _ => Err(format!("`{op:?}` is not modeled in contracts yet")),
        }
    }
}

impl Exec<'_> {
    /// `all(...)` or `any(...)` of a list comprehension with one `for`
    /// clause over a list of scalars or a `range`, as a quantifier over the
    /// positions: `forall(x in xs, c)` and `exists(x in xs, c)` are written
    /// this way.
    fn quantifier(
        &mut self,
        universal: bool,
        arg: &Expr,
        env: &Env,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<Val, String> {
        let ExprKind::Comprehension {
            output: ComprehensionOutput::List(body),
            clauses,
        } = &arg.kind
        else {
            return Err("`all` and `any` are modeled over a list comprehension".into());
        };
        // Each `for` clause binds one more variable, over positions that may
        // depend on the variables before it.
        let saved_bound = self.bound_vars.len();
        let result = (|| {
            let mut ks: Vec<String> = Vec::new();
            let mut hypotheses: Vec<String> = Vec::new();
            let mut inner = env.clone();
            for clause in clauses {
                let k = self.bound_name();
                let mut iterable_wd = Vec::new();
                let (range, value, sort) =
                    self.quantified_values(&clause.iterable, &k, &inner, &mut iterable_wd, depth)?;
                push_quantified_wd(wd, &ks, &hypotheses, &iterable_wd);
                ks.push(format!("({k} {sort})"));
                self.bound_vars.push((k, sort));
                // An element of a list of integers lies in its type's range.
                hypotheses.push(range);
                int_ranges(&value, &mut hypotheses);
                bind_target(&clause.target, value, &mut inner)?;
                // Each filter, then the condition, is evaluated only where the
                // filters before it hold, so each is well-defined there.
                for filter in &clause.filters {
                    let mut filter_wd = Vec::new();
                    let Val::Bool(term) = self.spec(filter, &inner, &mut filter_wd, depth)? else {
                        return Err("a comprehension filter is not a modeled `bool`".into());
                    };
                    push_quantified_wd(wd, &ks, &hypotheses, &filter_wd);
                    hypotheses.push(term);
                }
            }
            let mut body_wd = Vec::new();
            let Val::Bool(condition) = self.spec(body, &inner, &mut body_wd, depth)? else {
                return Err("a quantified condition is not a modeled `bool`".into());
            };
            push_quantified_wd(wd, &ks, &hypotheses, &body_wd);
            let pattern = self.trigger_pattern(clauses, &inner, &ks, depth)?;
            let binders = binders(&ks);
            let hypotheses = conjoin(&hypotheses);
            Ok(Val::Bool(if universal {
                with_pattern(format!("(=> {hypotheses} {condition})"), &pattern).map_or_else(
                    || format!("(forall ({binders}) (=> {hypotheses} {condition}))"),
                    |body| format!("(forall ({binders}) {body})"),
                )
            } else {
                with_pattern(format!("(and {hypotheses} {condition})"), &pattern).map_or_else(
                    || format!("(exists ({binders}) (and {hypotheses} {condition}))"),
                    |body| format!("(exists ({binders}) {body})"),
                )
            }))
        })();
        self.bound_vars.truncate(saved_bound);
        result
    }

    /// The positions a quantifier's `for` clause ranges over, as a condition
    /// on the bound variable `k`, and the value its target takes at `k`:
    /// `range(...)`, a modeled list, or `enumerate` of one.
    fn quantified_values(
        &mut self,
        iterable: &Expr,
        k: &str,
        env: &Env,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<(String, Val, &'static str), String> {
        if let ExprKind::Call { callee, args } = &iterable.kind {
            if let ExprKind::Member { object, field } = &callee.kind {
                // `for k in d.keys()` ranges over the keys, as `for k in d`.
                if field == "keys" && args.is_empty() {
                    return self.quantified_list(object, k, env, wd, depth);
                }
            }
            let ExprKind::Name(callee) = &callee.kind else {
                return self.quantified_list(iterable, k, env, wd, depth);
            };
            if callee == "range"
                && (1..=2).contains(&args.len())
                && args.iter().all(|arg| arg.name.is_none())
            {
                let mut bounds = Vec::new();
                for arg in args {
                    let Val::Int(term, _) = self.spec(&arg.value, env, wd, depth)? else {
                        return Err("a `range` bound is not a modeled integer".into());
                    };
                    bounds.push(term);
                }
                let (low, high) = match bounds.as_slice() {
                    [high] => ("0".to_string(), high.clone()),
                    [low, high] => (low.clone(), high.clone()),
                    _ => unreachable!("one or two bounds"),
                };
                return Ok((
                    format!("(and (<= {low} {k}) (< {k} {high}))"),
                    Val::Int(k.to_string(), IntTy::INT64),
                    "Int",
                ));
            }
            if callee == "zip" && args.len() >= 2 && args.iter().all(|arg| arg.name.is_none()) {
                let mut ranges = Vec::new();
                let mut values = Vec::new();
                for arg in args {
                    let (range, value, sort) =
                        self.quantified_list(&arg.value, k, env, wd, depth)?;
                    if sort != "Int" {
                        return Err("`zip` over a `dict` or a `set` is not modeled yet".into());
                    }
                    ranges.push(range);
                    values.push(value);
                }
                return Ok((conjoin(&ranges), Val::Tuple(values), "Int"));
            }
            if callee == "enumerate" && (1..=2).contains(&args.len()) && args[0].name.is_none() {
                let start = match args.get(1) {
                    Some(arg) if matches!(arg.name.as_deref(), None | Some("start")) => {
                        let Val::Int(term, _) = self.spec(&arg.value, env, wd, depth)? else {
                            return Err("an `enumerate` start is not a modeled integer".into());
                        };
                        term
                    }
                    Some(_) => return Err("this `enumerate` call is not modeled yet".into()),
                    None => "0".to_string(),
                };
                let (range, value, sort) =
                    self.quantified_list(&args[0].value, k, env, wd, depth)?;
                if sort != "Int" {
                    return Err("`enumerate` over a `dict` or a `set` is not modeled yet".into());
                }
                let position = if start == "0" {
                    k.to_string()
                } else {
                    // Each position the run counts must be an `int64`.
                    let position = format!("(+ {start} {k})");
                    wd.push(format!(
                        "(forall (({k} Int)) (=> {range} {}))",
                        IntTy::INT64.contains(&position)
                    ));
                    position
                };
                return Ok((
                    range,
                    Val::Tuple(vec![Val::Int(position, IntTy::INT64), value]),
                    "Int",
                ));
            }
        }
        self.quantified_list(iterable, k, env, wd, depth)
    }

    fn quantified_list(
        &mut self,
        iterable: &Expr,
        k: &str,
        env: &Env,
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<(String, Val, &'static str), String> {
        match self.spec(iterable, env, wd, depth)? {
            Val::List {
                len,
                data: Some(data),
                elem,
            } => {
                let value = self.store_select(&data, &elem, k);
                Ok((format!("(and (<= 0 {k}) (< {k} {len}))"), value, "Int"))
            }
            // A `for` over a `dict` takes its keys, and over a `set` its
            // elements: the bound variable ranges over what it holds.
            Val::Map { keys, key: ty, .. }
            | Val::Set {
                members: keys,
                elem: ty,
                ..
            } => {
                let sort = key_sort(&ty).expect("a modeled collection has a modeled key");
                Ok((
                    format!("(select {keys} {k})"),
                    scalar_val(k.to_string(), &ty),
                    sort,
                ))
            }
            _ => Err("quantifiers over this collection are not modeled yet".into()),
        }
    }
}

/// Binds a quantifier's `for` target to `value`, item by item for a tuple
/// target.
fn bind_target(target: &BindingTarget, value: Val, env: &mut Env) -> Result<(), String> {
    match (target, value) {
        (BindingTarget::Name { name, .. }, value) => {
            if name != "_" {
                env.insert(name.clone(), value);
            }
            Ok(())
        }
        (BindingTarget::Tuple { elements, .. }, Val::Tuple(items))
            if elements.len() == items.len() =>
        {
            for (element, item) in elements.iter().zip(items) {
                bind_target(element, item, env)?;
            }
            Ok(())
        }
        _ => Err("this quantifier target is not modeled yet".into()),
    }
}

/// The SMT binder list of the bound variables `ks`.
fn binders(ks: &[String]) -> String {
    ks.join(" ")
}

/// Records that `terms` hold at every position `ks` where `hypotheses` do.
fn push_quantified_wd(
    wd: &mut Vec<String>,
    ks: &[String],
    hypotheses: &[String],
    terms: &[String],
) {
    if terms.is_empty() {
        return;
    }
    if ks.is_empty() {
        wd.extend(terms.iter().cloned());
        return;
    }
    wd.push(format!(
        "(forall ({}) (=> {} {}))",
        binders(ks),
        conjoin(hypotheses),
        conjoin(terms)
    ));
}

/// The SMT term of an integer `//` or `%` with a non-zero divisor: `//`
/// floors, and `%` takes the divisor's sign. Integers have no `/`.
pub(super) fn division_term(op: BinaryOp, a: &str, b: &str) -> String {
    let floor = format!("(ite (> {b} 0) (div {a} {b}) (div (- {a}) (- {b})))");
    if op == BinaryOp::FloorDiv {
        floor
    } else {
        format!("(- {a} (* {b} {floor}))")
    }
}

/// The SMT term of the comparison `lhs op rhs`.
fn compare(op: BinaryOp, lhs: &Val, rhs: &Val) -> Result<String, String> {
    if let (Val::Int(a, _), Val::Int(b, _)) = (lhs, rhs) {
        if let (Some(lhs_n), Some(rhs_n)) = (parse_smt_int(a), parse_smt_int(b)) {
            let holds = match op {
                BinaryOp::Less => lhs_n < rhs_n,
                BinaryOp::LessEq => lhs_n <= rhs_n,
                BinaryOp::Greater => lhs_n > rhs_n,
                BinaryOp::GreaterEq => lhs_n >= rhs_n,
                BinaryOp::NotEq => lhs_n != rhs_n,
                _ => lhs_n == rhs_n,
            };
            return Ok(holds.to_string());
        }
    }
    if let (Val::Bool(a), Val::Bool(b)) = (lhs, rhs) {
        if (a == "true" || a == "false")
            && (b == "true" || b == "false")
            && matches!(op, BinaryOp::Eq | BinaryOp::NotEq)
        {
            let equal = a == b;
            return Ok((if op == BinaryOp::NotEq { !equal } else { equal }).to_string());
        }
    }
    let symbol = match op {
        BinaryOp::Less => "<",
        BinaryOp::LessEq => "<=",
        BinaryOp::Greater => ">",
        BinaryOp::GreaterEq => ">=",
        _ => "=",
    };
    let term = match (lhs, rhs) {
        (Val::Int(a, _), Val::Int(b, _)) | (Val::Duration(a), Val::Duration(b)) => {
            format!("({symbol} {a} {b})")
        }
        (Val::Bool(a), Val::Bool(b)) if symbol == "=" => format!("(= {a} {b})"),
        (Val::Float(a, aty), Val::Float(b, bty)) => {
            let float = wider_of(*aty, *bty);
            let (a, b) = (float.convert(a, *aty), float.convert(b, *bty));
            let symbol = match op {
                BinaryOp::Less => "fp.lt",
                BinaryOp::LessEq => "fp.leq",
                BinaryOp::Greater => "fp.gt",
                BinaryOp::GreaterEq => "fp.geq",
                _ => "fp.eq",
            };
            format!("({symbol} {a} {b})")
        }
        (Val::Str(a), Val::Str(b)) => match op {
            BinaryOp::Less => format!("(str.< {a} {b})"),
            BinaryOp::LessEq => format!("(str.<= {a} {b})"),
            BinaryOp::Greater => format!("(str.< {b} {a})"),
            BinaryOp::GreaterEq => format!("(str.<= {b} {a})"),
            _ => format!("(= {a} {b})"),
        },
        (Val::Map { .. } | Val::Set { .. } | Val::Union(..) | Val::Enum(..), _)
        | (_, Val::Union(..))
            if symbol == "=" =>
        {
            structural_eq(lhs, rhs)
                .ok_or("comparing these values is not modeled in contracts yet".to_string())?
        }
        _ => return Err("comparing these values is not modeled in contracts yet".into()),
    };
    Ok(if op == BinaryOp::NotEq {
        not(&term)
    } else {
        term
    })
}

fn is_int_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Int(_) => true,
        ExprKind::Group(inner) => is_int_literal(inner),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr: inner,
        } => is_int_literal(inner),
        _ => false,
    }
}

fn select_int_ty(left_expr: &Expr, left_ty: IntTy, right_ty: IntTy) -> IntTy {
    if is_int_literal(left_expr) {
        right_ty
    } else {
        left_ty
    }
}

/// The type two float operands meet at: a `float64` literal beside a
/// `float32` rounds to it.
fn wider_of(a: FloatTy, b: FloatTy) -> FloatTy {
    if a == FloatTy::F32 || b == FloatTy::F32 {
        FloatTy::F32
    } else {
        FloatTy::F64
    }
}

/// A MIR function name without the type arguments of a specialized copy.
pub(super) fn base_name(name: &str) -> &str {
    let Some(without_close) = name.strip_suffix(']') else {
        return name;
    };
    let mut depth = 1usize;
    for (idx, ch) in without_close.char_indices().rev() {
        match ch {
            ']' => depth += 1,
            '[' => {
                depth -= 1;
                if depth == 0 {
                    return &name[..idx];
                }
            }
            _ => {}
        }
    }
    name
}

fn public_name(name: &str) -> String {
    crate::mir::public_function_name(name)
}

fn is_invariant_check(callee: &str) -> bool {
    base_name(callee).ends_with(&format!(".{}", crate::ast::CLASS_INVARIANT_METHOD))
}

impl<'a> Exec<'a> {
    /// A `Branch` into the failure block `fail` of an `assert`, `ensures`,
    /// or loop `invariant`, read from the clause as written. The lowered
    /// condition of a quantified clause is a loop the walk only
    /// approximates, so when the contract model reads the clause, the check
    /// is proved from it directly and the walk continues at `pass` with the
    /// clause known. `None` leaves the branch to the lowered code.
    pub(super) fn clause_branch(
        &mut self,
        state: &State,
        fail: usize,
        pass: usize,
    ) -> Option<Vec<(usize, State)>> {
        let crate::mir::Terminator::AssertFail {
            message,
            span,
            kind,
            ..
        } = &self.function.blocks[fail].terminator
        else {
            return None;
        };
        if super::exec::is_todo(*kind, message.as_ref()) {
            return None;
        }
        let obligation = match kind {
            crate::mir::AssertKind::Assert => ObligationKind::Assert,
            crate::mir::AssertKind::Ensures => ObligationKind::Ensures,
            crate::mir::AssertKind::Invariant => ObligationKind::LoopInvariant,
            _ => return None,
        };
        let decl = self.cx.decl(&self.function.name)?;
        let decl_module = self.cx.decl_module(decl);
        let condition = find_condition(&decl.contracts, &decl.body, *span)?;
        let mut state = state.clone();
        let env = self.clause_env(&mut state, fail, condition);
        let proving_check = !self.assumed_fails.contains(&fail);
        let prev_proving = self.proving;
        let prev_module = self.spec_module.clone();
        self.proving = proving_check;
        if let Some(m) = decl_module {
            self.spec_module = m.to_string();
        }
        let mut wd = Vec::new();
        let evaluated = self.spec(condition, &env, &mut wd, 0);
        self.spec_module = prev_module;
        self.proving = prev_proving;
        let Ok(Val::Bool(term)) = evaluated else {
            return None;
        };
        if proving_check {
            let text = super::exec::check_message(*kind, message.as_ref());
            wd.push(term.clone());
            let goal = conjoin(&wd);
            let pc = state.pc.clone();
            self.oblige(obligation, *span, text, &pc, Goal::Holds(goal));
            if self.prove_sites {
                self.copy_as_site((fail, super::exec::CHECK_FAILURE_SITE));
            }
        }
        let pc = state.pc.clone();
        self.assume(&pc, term);
        Some(vec![(pass, state)])
    }

    /// The value of each name `condition` reads, from `state`. The failure
    /// block `fail` names the local behind each renamed source name in
    /// scope; any other name is its own local.
    fn clause_env(&mut self, state: &mut State, fail: usize, condition: &Expr) -> Env {
        let renamed: BTreeMap<&str, &str> = self.function.blocks[fail]
            .instructions
            .iter()
            .filter_map(|instruction| match instruction {
                crate::mir::Instruction::SourceName { local, name } => {
                    Some((name.as_str(), local.as_str()))
                }
                _ => None,
            })
            .collect();
        let mut env = Env::new();
        for name in free_names(condition) {
            let local = renamed
                .get(name.as_str())
                .map_or(name.as_str(), |local| local)
                .to_string();
            if self.place_type(&local).is_none() {
                // A name the clause binds itself, or a function.
                continue;
            }
            if state.is_view(&local) {
                // A view is left to the lowered code: the local of a span
                // made here names its whole base list, not its range.
                continue;
            }
            let value = self.read_place(state, &local);
            // A span parameter is read with its range.
            for hidden in span_range_names(&local) {
                if self.place_type(&hidden).is_some() {
                    let value = self.read_place(state, &hidden);
                    env.insert(hidden, value);
                }
            }
            env.insert(name, value);
        }
        bind_span_views(&mut env);
        env
    }
}

/// The names `expr` reads, as its debug form spells them.
pub(super) fn free_names(expr: &Expr) -> std::collections::BTreeSet<String> {
    let text = format!("{:?}", expr.kind);
    let mut names = std::collections::BTreeSet::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find("Name(\"") {
        rest = &rest[start + 6..];
        if let Some(end) = rest.find('"') {
            names.insert(rest[..end].to_string());
            rest = &rest[end..];
        }
    }
    names
}

/// The condition of the `assert` or clause whose check reports at `span`.
fn find_condition<'a>(
    contracts: &'a [ContractClause],
    body: &'a [Stmt],
    span: Span,
) -> Option<&'a Expr> {
    let clause = |clause: &'a ContractClause| {
        (clause.condition.span == span || clause.span == span).then_some(&clause.condition)
    };
    if let Some(found) = contracts.iter().find_map(clause) {
        return Some(found);
    }
    body.iter().find_map(|stmt| match stmt {
        Stmt::Assert(assert) => match &assert.clause {
            Some(inner) => clause(inner),
            None => {
                (assert.condition.span == span || assert.span == span).then_some(&assert.condition)
            }
        },
        Stmt::If(stmt) => stmt
            .branches
            .iter()
            .find_map(|branch| find_condition(&[], &branch.body, span))
            .or_else(|| {
                stmt.else_body
                    .as_deref()
                    .and_then(|body| find_condition(&[], body, span))
            }),
        Stmt::Match(stmt) => stmt
            .arms
            .iter()
            .find_map(|arm| find_condition(&[], &arm.body, span)),
        Stmt::For(stmt) => find_condition(&stmt.contracts, &stmt.body, span),
        Stmt::While(stmt) => find_condition(&stmt.contracts, &stmt.body, span),
        Stmt::With(stmt) => find_condition(&[], &stmt.body, span),
        _ => None,
    })
}

/// The range facts of each integer a value holds.
pub(super) fn int_ranges(value: &Val, facts: &mut Vec<String>) {
    match value {
        Val::Int(term, int) => facts.push(int.contains(term)),
        Val::Tuple(items) => items.iter().for_each(|item| int_ranges(item, facts)),
        Val::Record(_, fields) => fields
            .iter()
            .for_each(|(_, value)| int_ranges(value, facts)),
        _ => {}
    }
}

/// The integer a constant holds, unless it is another kind of value or one
/// past `i128`.
pub(super) fn frozen_int(value: &FrozenValue) -> Option<i128> {
    let FrozenValue::Int(value) = value else {
        return None;
    };
    match value.representation() {
        IntegerRepresentation::Signed(value) => Some(value),
        IntegerRepresentation::Unsigned(value) => i128::try_from(value).ok(),
    }
}

/// The scalar module constants a contract can read by name: each integer or
/// `bool` whose value is known before the program runs, under every module
/// that sees it. A name that is also a parameter or a local somewhere in the
/// program is left out, so a value the verifier does not model is never read
/// as the constant its name hides.
pub(super) fn scalar_constants<'d>(
    program: &Program,
    module: &MirModule,
    decls: impl Iterator<Item = &'d FunctionDecl>,
) -> BTreeMap<(String, String), Val> {
    let hidden: BTreeSet<&str> = decls
        .flat_map(|decl| &decl.params)
        .map(|param| param.name.as_str())
        .chain(["self", "result"])
        .chain(
            module
                .functions
                .iter()
                .flat_map(|function| &function.params)
                .map(|param| param.name.as_str()),
        )
        .chain(module.functions.iter().flat_map(|function| {
            // A rebound local carries a suffix no source name can hold.
            let other = |c: char| c != '_' && !c.is_alphanumeric();
            function
                .local_types
                .iter()
                .filter_map(move |local| local.name.split(other).next())
        }))
        .collect();
    let mut found = BTreeMap::new();
    let mut add = |module: &str, constants: &BTreeMap<String, crate::sema::ConstantInfo>| {
        for (name, constant) in constants {
            if constant.decl.mutable || hidden.contains(name.as_str()) {
                continue;
            }
            let key = format!("{}::{}", constant.module_name, constant.decl.name);
            let value = match (program.frozen_constants.get(&key), IntTy::of(&constant.ty)) {
                (Some(value @ FrozenValue::Int(_)), Some(ty)) if ty.modeled() => {
                    let Some(value) = frozen_int(value) else {
                        continue;
                    };
                    Val::Int(lit(value), ty)
                }
                (Some(FrozenValue::Bool(value)), _) => Val::Bool(value.to_string()),
                _ => continue,
            };
            found.insert((module.to_string(), name.clone()), value);
        }
    };
    add(&program.module_name, &program.constants);
    let mut seen = BTreeSet::new();
    let mut pending: Vec<_> = program.module_registry.values().collect();
    while let Some(namespace) = pending.pop() {
        if seen.insert(namespace.path.as_str()) {
            add(&namespace.path, &namespace.all_constants);
            add(&namespace.path, &namespace.imported_constants);
            pending.extend(namespace.modules.values());
        }
    }
    found
}

fn parse_smt_int(term: &str) -> Option<i128> {
    if let Some(rest) = term.strip_prefix("(- ").and_then(|s| s.strip_suffix(')')) {
        rest.trim().parse::<i128>().ok()?.checked_neg()
    } else {
        term.parse::<i128>().ok()
    }
}

fn is_concrete_val(val: &Val) -> bool {
    match val {
        Val::Int(term, _) => parse_smt_int(term).is_some(),
        Val::Bool(term) => term == "true" || term == "false",
        Val::Str(term) => term.starts_with('"'),
        Val::Unit => true,
        Val::Tuple(items) => items.iter().all(is_concrete_val),
        Val::Record(_, fields) => fields.iter().all(|(_, v)| is_concrete_val(v)),
        _ => false,
    }
}

fn dotted_expr_path(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Member { object, field } => {
            let prefix = dotted_expr_path(object)?;
            Some(format!("{prefix}.{field}"))
        }
        ExprKind::Group(inner) => dotted_expr_path(inner),
        _ => None,
    }
}

/// `(ite condition then otherwise)` of two values of one scalar type.
/// `then_expr` is the expression `then` came from, for an integer type.
fn ite_val(condition: &str, then: Val, otherwise: Val, then_expr: &Expr) -> Result<Val, String> {
    match (then, otherwise) {
        (Val::Int(a, aty), Val::Int(b, bty)) => {
            let ty = select_int_ty(then_expr, aty, bty);
            Ok(Val::Int(format!("(ite {condition} {a} {b})"), ty))
        }
        (Val::Bool(a), Val::Bool(b)) => Ok(Val::Bool(format!("(ite {condition} {a} {b})"))),
        (Val::Str(a), Val::Str(b)) => Ok(Val::Str(format!("(ite {condition} {a} {b})"))),
        (Val::Duration(a), Val::Duration(b)) => {
            Ok(Val::Duration(format!("(ite {condition} {a} {b})")))
        }
        (Val::Float(a, aty), Val::Float(b, bty)) => {
            let float = wider_of(aty, bty);
            Ok(Val::Float(
                format!(
                    "(ite {condition} {} {})",
                    float.convert(&a, aty),
                    float.convert(&b, bty)
                ),
                float,
            ))
        }
        _ => Err("a `match` of this type is not modeled in contracts yet".into()),
    }
}
