//! Proof steps in the verifier (ADR-0241 to ADR-0243).
//!
//! - **`by` hints.** [`ProofStep::Enter`] saves the state and adds a fresh
//!   `bool` constant, the scope's literal, to the path condition. Every
//!   fact the hints assume is guarded by the path condition, so by the
//!   literal too, and the solver may make the literal false anywhere
//!   else: what the hints show holds only for the check they serve.
//!   [`ProofStep::Exit`] restores the saved state and adds the check's
//!   condition, which the check before it proved.
//! - **Named `spec def` calls.** A call of an `opaque spec def`, or of a
//!   recursive one with a `decreases` measure, is an application of an
//!   uninterpreted function named for it. Each level of a measured
//!   recursion it unfolds adds the fact that the name equals the body
//!   there, so a call past the unfolding limit is still that name, and a
//!   lemma about the name holds of it. An opaque one's body is added only
//!   on the paths after a `reveal`.
//! - **Triggers.** `trigger=` terms become the quantifier's `:pattern`.

use super::exec::{and, structural_eq, Exec, FloatTy, IntTy, State, Store, Val};
use super::spec::MAX_SPEC_DEPTH;
use super::ObligationKind;
use crate::ast::{ComprehensionClause, ContractKind, Expr, ExprKind, FunctionDecl, Stmt};
use crate::mir::ProofStep;
use std::collections::BTreeMap;

type Env = BTreeMap<String, Val>;

impl Exec<'_> {
    /// Runs one proof step on `state`.
    pub(super) fn proof_step(&mut self, state: &mut State, step: &ProofStep) {
        match step {
            ProofStep::Enter { scope } => {
                self.proof_scopes.insert(*scope, state.clone());
                let literal = self.fresh_const("Bool", "by");
                state.pc = and(&state.pc, &literal);
            }
            ProofStep::Exit { scope, condition } => {
                let Some(outer) = self.proof_scopes.get(scope).cloned() else {
                    return;
                };
                let value = self.operand(state, condition, None);
                let mut after = outer;
                if let Val::Bool(term) = value {
                    after.pc = and(&after.pc, &term);
                }
                *state = after;
            }
            ProofStep::Reveal { function } => {
                let spec = self.cx.decl(function).or_else(|| {
                    function
                        .rsplit_once("::")
                        .and_then(|(_, name)| self.cx.decl(name))
                });
                match spec {
                    Some(spec) if spec.spec && spec.opaque => {
                        if !self.spec_terminates(spec) {
                            let pc = state.pc.clone();
                            self.oblige(
                                ObligationKind::Assert,
                                self.span,
                                format!(
                                    "`reveal {}`: a recursive `opaque spec def` needs a `decreases` measure before its body can be shown",
                                    spec.name
                                ),
                                &pc,
                                super::exec::Goal::Unsupported(
                                    "a recursive `spec def` without a measure".into(),
                                ),
                            );
                            return;
                        }
                        self.revealed
                            .push((std::ptr::from_ref(spec) as usize, state.pc.clone()));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether `spec` recurses only into itself, states a `decreases`
    /// measure, and is a module-level function: such a `spec def` is named
    /// (ADR-0242), once the measure is shown to end its recursion.
    pub(super) fn spec_terminates_by_measure(&self, spec: &FunctionDecl) -> bool {
        let recursion = self.spec_recursion(spec);
        has_measure(spec)
            && recursion.direct
            && !recursion.mutual
            && spec.receiver.is_none()
            && self.cx.spec_param_types(spec).is_some()
    }

    /// Whether every call chain from `spec`'s body ends, as far as the
    /// verifier can show: it does not recurse, or it is named by measure.
    fn spec_terminates(&self, spec: &FunctionDecl) -> bool {
        let recursion = self.spec_recursion(spec);
        !(recursion.direct || recursion.mutual) || self.spec_terminates_by_measure(spec)
    }

    /// How `spec`'s body reaches a call of `spec`: directly, or through
    /// other `spec def`s. A method call that may name a `spec def` method
    /// of the same name counts as a direct call.
    fn spec_recursion(&self, spec: &FunctionDecl) -> Recursion {
        let target = std::ptr::from_ref(spec) as usize;
        let mut recursion = Recursion::default();
        for callee in self.spec_callees(spec, &mut recursion.direct) {
            if std::ptr::from_ref(callee) as usize == target {
                recursion.direct = true;
            } else if self.spec_reaches(callee, target) {
                recursion.mutual = true;
            }
        }
        recursion
    }

    /// Whether `from`'s body reaches the `spec def` `target`.
    fn spec_reaches(&self, from: &FunctionDecl, target: usize) -> bool {
        let mut seen = vec![std::ptr::from_ref(from) as usize];
        let mut stack = vec![from];
        while let Some(current) = stack.pop() {
            let mut method = false;
            for callee in self.spec_callees(current, &mut method) {
                let key = std::ptr::from_ref(callee) as usize;
                if key == target {
                    return true;
                }
                if !seen.contains(&key) {
                    seen.push(key);
                    stack.push(callee);
                }
            }
        }
        false
    }

    /// The `spec def`s `spec`'s body names. Sets `same_method` when it
    /// makes a method call of `spec`'s own name.
    fn spec_callees(&self, spec: &FunctionDecl, same_method: &mut bool) -> Vec<&FunctionDecl> {
        let module = self.cx.decl_module(spec).unwrap_or_default().to_string();
        let mut calls = Vec::new();
        for expr in spec_exprs(spec) {
            collect_calls(expr, &mut calls);
        }
        let mut found = Vec::new();
        for call in calls {
            let callee = match &call {
                Callee::Name(name) => self.cx.spec_def_in(&module, name),
                Callee::Module(path, name) => self.cx.spec_def(&format!("{path}::{name}")),
                Callee::Method(name) => {
                    *same_method |= *name == spec.name && spec.receiver.is_some();
                    None
                }
            };
            found.extend(callee);
        }
        found
    }

    /// Shows, once in each function, that `spec`'s measure ends its
    /// recursion: for parameters its `requires` and its body's other
    /// conditions allow, the measure is at least 0 and the measure of each
    /// recursive call's arguments is smaller. Until this is proved, no
    /// check may be removed from a build.
    fn prove_spec_measure(&mut self, spec: &FunctionDecl) {
        let key = std::ptr::from_ref(spec) as usize;
        if !self.measured.insert(key) {
            return;
        }
        let Some(types) = self.cx.spec_param_types(spec) else {
            return;
        };
        let values: Vec<Val> = spec
            .params
            .iter()
            .zip(types)
            .map(|(param, ty)| self.fresh(ty, &param.name))
            .collect();
        let env: Env = spec
            .params
            .iter()
            .map(|param| param.name.clone())
            .zip(values)
            .collect();
        let result = (|| -> Result<String, String> {
            let measure = self.spec_measure(spec, &env)?;
            let mut hypotheses = Vec::new();
            for clause in spec
                .contracts
                .iter()
                .filter(|clause| clause.kind == ContractKind::Requires)
            {
                let mut clause_wd = Vec::new();
                let Val::Bool(term) = self.spec(&clause.condition, &env, &mut clause_wd, 1)? else {
                    return Err("a `requires` is not a modeled `bool`".into());
                };
                hypotheses.extend(clause_wd);
                hypotheses.push(term);
            }
            let body = spec_exprs(spec)
                .last()
                .copied()
                .ok_or_else(|| "a `spec def` body is one `return`".to_string())?;
            let prev_module = self.spec_module.clone();
            if let Some(module) = self.cx.decl_module(spec) {
                self.spec_module = module.to_string();
            }
            self.measuring.push((key, measure, Vec::new()));
            let mut wd = Vec::new();
            let evaluated = self.spec(body, &env, &mut wd, 1);
            let (_, _, goals) = self.measuring.pop().expect("pushed above");
            self.spec_module = prev_module;
            evaluated?;
            let conditions = super::exec::conjoin(&wd);
            let mut assumed = conditions.clone();
            let mut proved = conditions;
            for (marker, goal) in &goals {
                assumed = replace_symbol(&assumed, marker, "true");
                proved = replace_symbol(&proved, marker, goal);
            }
            hypotheses.push(assumed);
            Ok(format!(
                "(=> {} {proved})",
                super::exec::conjoin(&hypotheses)
            ))
        })();
        let message = format!(
            "`decreases` measure of `spec def {}` stays at least 0 and gets smaller at each recursive call",
            spec.name
        );
        let erasing = std::mem::replace(&mut self.erasing, true);
        let goal = match result {
            Ok(term) => super::exec::Goal::Holds(term),
            Err(reason) => super::exec::Goal::Unsupported(reason),
        };
        self.oblige(ObligationKind::Decreases, self.span, message, "true", goal);
        self.erasing = erasing;
    }

    /// `spec`'s `decreases` measure where its parameters are `env`.
    fn spec_measure(&mut self, spec: &FunctionDecl, env: &Env) -> Result<String, String> {
        let clause = spec
            .contracts
            .iter()
            .find(|clause| clause.kind == ContractKind::Decreases)
            .ok_or_else(|| "no `decreases` measure".to_string())?;
        let mut measure_wd = Vec::new();
        match self.spec(&clause.condition, env, &mut measure_wd, 1)? {
            Val::Int(term, _) => Ok(term),
            _ => Err("a `decreases` measure is not a modeled integer".into()),
        }
    }

    /// A symbolic call of an `opaque spec def`, or of a recursive one with
    /// a measure, as the application of its name: `None` for any other
    /// `spec def`, or when the arguments or the result are not values the
    /// name can take.
    pub(super) fn spec_call_by_name(
        &mut self,
        spec: &FunctionDecl,
        values: &[Val],
        wd: &mut Vec<String>,
        depth: usize,
    ) -> Result<Option<Val>, String> {
        let measured = self.spec_terminates_by_measure(spec);
        if !spec.opaque && !measured {
            return Ok(None);
        }
        let Some(named) = self.spec_application(spec, values) else {
            return Ok(None);
        };
        let key = (
            std::ptr::from_ref(spec) as usize,
            values
                .iter()
                .map(|val| format!("{val:?}"))
                .collect::<Vec<_>>(),
        );
        // While the measure itself is shown, a recursive call is only a
        // place where it must get smaller.
        if self
            .measuring
            .last()
            .is_some_and(|(spec_key, ..)| *spec_key == key.0)
        {
            let names: Vec<String> = spec.params.iter().map(|param| param.name.clone()).collect();
            let env: Env = names.into_iter().zip(values.iter().cloned()).collect();
            let smaller = self.spec_measure(spec, &env)?;
            let (_, entry, goals) = self.measuring.last_mut().expect("checked above");
            let goal = format!("(and (<= 0 {entry}) (< {smaller} {entry}))");
            let marker = format!("measure!{}!{}", key.0, goals.len());
            goals.push((marker.clone(), goal));
            wd.push(marker);
            return Ok(Some(named));
        }
        let recursive = {
            let recursion = self.spec_recursion(spec);
            recursion.direct || recursion.mutual
        };
        let cut = depth >= MAX_SPEC_DEPTH || self.active_specs.contains(&key);
        // An opaque recursion with no measure keeps its body hidden.
        let hidden = recursive && !measured;
        let guard = if spec.opaque {
            let pcs: Vec<String> = self
                .revealed
                .iter()
                .filter(|(revealed, _)| *revealed == key.0)
                .map(|(_, pc)| pc.clone())
                .collect();
            match pcs.as_slice() {
                [] => None,
                [pc] => Some(pc.clone()),
                _ => Some(format!("(or {})", pcs.join(" "))),
            }
        } else {
            Some("true".to_string())
        };
        let Some(guard) = guard.filter(|_| !cut && !hidden) else {
            // The call's own `requires` must still hold here.
            wd.extend(self.spec_call_requires(spec, values, depth)?);
            return Ok(Some(named));
        };
        if recursive {
            self.prove_spec_measure(spec);
        }
        if !self.bound_vars.is_empty() {
            // Under a quantifier the arguments name bound variables, so no
            // fact can say what the name is there: read the body instead.
            if spec.opaque {
                let (body, _) = self.unfold_spec(spec, values.to_vec(), key, wd, depth)?;
                return Ok(Some(body));
            }
            return Ok(None);
        }
        let level_start = wd.len();
        let (body, requires) = self.unfold_spec(spec, values.to_vec(), key, wd, depth)?;
        // The body is the name's value where it is defined: where its
        // `requires` and the conditions of its steps hold. Those
        // conditions guard the fact; the caller proves only the
        // `requires` of this call.
        let defined = super::exec::conjoin(&wd.split_off(level_start));
        wd.extend(requires);
        if let Some(equal) = structural_eq(&named, &body) {
            let fact = if defined == "true" {
                equal
            } else {
                format!("(=> {defined} {equal})")
            };
            if guard == "true" {
                self.fact(fact);
            } else {
                self.fact(format!("(=> {guard} {fact})"));
            }
        }
        Ok(Some(named))
    }

    /// The `requires` of `spec` at a call with `values`.
    fn spec_call_requires(
        &mut self,
        spec: &FunctionDecl,
        values: &[Val],
        depth: usize,
    ) -> Result<Vec<String>, String> {
        let env: Env = spec
            .params
            .iter()
            .map(|param| param.name.clone())
            .zip(values.iter().cloned())
            .collect();
        let prev_module = self.spec_module.clone();
        if let Some(module) = self.cx.decl_module(spec) {
            self.spec_module = module.to_string();
        }
        let mut terms = Vec::new();
        let result = (|| {
            for clause in spec
                .contracts
                .iter()
                .filter(|clause| clause.kind == ContractKind::Requires)
            {
                match self.spec(&clause.condition, &env, &mut terms, depth + 1)? {
                    Val::Bool(term) => terms.push(term),
                    _ => return Err("a `spec def` `requires` is not a modeled `bool`".to_string()),
                }
            }
            Ok(())
        })();
        self.spec_module = prev_module;
        result.map(|()| terms)
    }

    /// `spec`'s name applied to `values`, declaring the name the first
    /// time: `None` when an argument or the result is not a scalar or a
    /// list of scalars.
    pub(super) fn spec_application(&mut self, spec: &FunctionDecl, values: &[Val]) -> Option<Val> {
        let mut args = Vec::new();
        let mut sorts = Vec::new();
        for value in values {
            flatten(value, &mut args, &mut sorts)?;
        }
        let ty = self.cx.spec_return_type(spec)?;
        let int = IntTy::of(ty);
        let float = FloatTy::of(ty);
        let sort = if int.is_some() {
            "Int".to_string()
        } else if super::exec::is_bool_type(ty) {
            "Bool".to_string()
        } else if super::exec::is_str(ty) {
            "String".to_string()
        } else {
            float?.sort().to_string()
        };
        let key = std::ptr::from_ref(spec) as usize;
        let name = match self.spec_names.get(&key) {
            Some((name, declared)) if *declared == sorts => name.clone(),
            Some(_) => return None,
            None => {
                let clean: String = spec
                    .name
                    .chars()
                    .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
                    .take(24)
                    .collect();
                self.counter += 1;
                let name = format!("spec!{clean}!{}", self.counter);
                self.decls
                    .push(format!("(declare-fun {name} ({}) {sort})", sorts.join(" ")));
                self.spec_names.insert(key, (name.clone(), sorts.clone()));
                name
            }
        };
        let term = if args.is_empty() {
            name
        } else {
            format!("({name} {})", args.join(" "))
        };
        if let Some(int) = int {
            // The result is a value of its type: the body's range check
            // shows it wherever the body is defined.
            if self.bound_vars.is_empty() {
                self.fact(int.contains(&term));
            }
            return Some(Val::Int(term, int));
        }
        if let Some(float) = float {
            return Some(Val::Float(term, float));
        }
        Some(if sort == "Bool" {
            Val::Bool(term)
        } else {
            Val::Str(term)
        })
    }

    /// Whether `symbol` is a name `spec_application` declared. It is looked
    /// up and not read off its spelling, since a variable can be named `spec`.
    pub(super) fn is_spec_name(&self, symbol: &str) -> bool {
        self.spec_names.values().any(|(name, _)| name == symbol)
    }

    /// The `:pattern` the `trigger=` terms of `clauses` give, evaluated in
    /// `inner` where the clauses' targets are bound: `None` when there are
    /// none.
    pub(super) fn trigger_pattern(
        &mut self,
        clauses: &[ComprehensionClause],
        inner: &Env,
        ks: &[String],
        depth: usize,
    ) -> Result<Option<String>, String> {
        let triggers: Vec<&Expr> = clauses.iter().flat_map(|clause| &clause.triggers).collect();
        if triggers.is_empty() {
            return Ok(None);
        }
        let bound: Vec<&str> = ks
            .iter()
            .filter_map(|binder| binder.trim_start_matches('(').split(' ').next())
            .collect();
        let mut terms = Vec::new();
        for trigger in triggers {
            let mut trigger_wd = Vec::new();
            let term = match self.spec(trigger, inner, &mut trigger_wd, depth)? {
                Val::Int(term, _) | Val::Bool(term) | Val::Str(term) | Val::Float(term, _) => term,
                _ => return Err("a `trigger` term must be a scalar value".into()),
            };
            if !term.starts_with('(') || head(&term).is_some_and(is_logical) {
                return Err(format!(
                    "the `trigger` term is `{term}` in the solver, which cannot match terms; use a call or an index of a bound name"
                ));
            }
            terms.push(term);
        }
        for name in &bound {
            if !terms
                .iter()
                .any(|term| words(term).any(|word| word == *name))
            {
                return Err(
                    "a `trigger` term must keep every bound name; this one loses it in the solver"
                        .into(),
                );
            }
        }
        Ok(Some(terms.join(" ")))
    }
}

/// `body` with `pattern` attached, for a quantifier with triggers.
pub(super) fn with_pattern(body: String, pattern: &Option<String>) -> Option<String> {
    pattern
        .as_ref()
        .map(|pattern| format!("(! {body} :pattern ({pattern}))"))
}

/// How a `spec def` reaches itself.
#[derive(Default)]
struct Recursion {
    direct: bool,
    mutual: bool,
}

/// `term` with each whole occurrence of the symbol `name` replaced.
fn replace_symbol(term: &str, name: &str, with: &str) -> String {
    let mut out = String::with_capacity(term.len());
    let mut rest = term;
    while let Some(at) = rest.find(name) {
        let before = rest[..at].chars().last();
        let after = rest[at + name.len()..].chars().next();
        let bounded =
            |ch: Option<char>| ch.is_none_or(|ch| ch == '(' || ch == ')' || ch.is_whitespace());
        out.push_str(&rest[..at]);
        if bounded(before) && bounded(after) {
            out.push_str(with);
        } else {
            out.push_str(name);
        }
        rest = &rest[at + name.len()..];
    }
    out.push_str(rest);
    out
}

/// Whether `spec` states a `decreases` measure.
fn has_measure(spec: &FunctionDecl) -> bool {
    spec.contracts
        .iter()
        .any(|clause| clause.kind == ContractKind::Decreases)
}

/// The SMT terms and sorts a value passes to a named `spec def`.
fn flatten(value: &Val, args: &mut Vec<String>, sorts: &mut Vec<String>) -> Option<()> {
    match value {
        Val::Int(term, _) => {
            args.push(term.clone());
            sorts.push("Int".into());
        }
        Val::Bool(term) => {
            args.push(term.clone());
            sorts.push("Bool".into());
        }
        Val::Str(term) => {
            args.push(term.clone());
            sorts.push("String".into());
        }
        Val::Float(term, float) => {
            args.push(term.clone());
            sorts.push(float.sort().into());
        }
        Val::List {
            len,
            data: Some(Store::Leaf(store, sort)),
            ..
        } => {
            args.push(len.clone());
            sorts.push("Int".into());
            args.push(store.clone());
            sorts.push(format!("(Array Int {sort})"));
        }
        Val::Tuple(items) => {
            for item in items {
                flatten(item, args, sorts)?;
            }
        }
        _ => return None,
    }
    Some(())
}

/// The expressions of a `spec def`: its `requires` and its body's result.
fn spec_exprs(spec: &FunctionDecl) -> Vec<&Expr> {
    let mut exprs: Vec<&Expr> = spec
        .contracts
        .iter()
        .filter(|clause| clause.kind == ContractKind::Requires)
        .map(|clause| &clause.condition)
        .collect();
    exprs.extend(spec.body.iter().filter_map(|stmt| match stmt {
        Stmt::Return(ret) => ret.value.as_ref(),
        _ => None,
    }));
    exprs
}

/// A call a `spec def` body makes.
enum Callee {
    Name(String),
    Module(String, String),
    Method(String),
}

fn collect_calls(expr: &Expr, calls: &mut Vec<Callee>) {
    fn visit(expr: &mut Expr, calls: &mut Vec<Callee>) {
        if let ExprKind::Call { callee, .. } = &expr.kind {
            match &callee.kind {
                ExprKind::Name(name) => calls.push(Callee::Name(name.clone())),
                ExprKind::Member { object, field } => match module_path(object) {
                    Some(path) => {
                        calls.push(Callee::Module(path, field.clone()));
                        calls.push(Callee::Method(field.clone()));
                    }
                    None => calls.push(Callee::Method(field.clone())),
                },
                _ => {}
            }
        }
        expr.for_each_child_mut(&mut |child| visit(child, calls));
    }
    visit(&mut expr.clone(), calls);
}

/// The dotted path `object` spells, when it is names joined by dots.
fn module_path(object: &Expr) -> Option<String> {
    match &object.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Member { object, field } => Some(format!("{}.{field}", module_path(object)?)),
        _ => None,
    }
}

/// The head symbol of an SMT application.
fn head(term: &str) -> Option<&str> {
    term.strip_prefix('(')?.split([' ', ')', '(']).next()
}

/// Whether `symbol` is a logical connective or comparison, which a
/// pattern cannot hold.
fn is_logical(symbol: &str) -> bool {
    matches!(
        symbol,
        "=" | "and"
            | "or"
            | "not"
            | "=>"
            | "ite"
            | "forall"
            | "exists"
            | "let"
            | "<"
            | "<="
            | ">"
            | ">="
            | "distinct"
            | "!"
    )
}

/// The symbols of an SMT term, outside string literals.
fn words(term: &str) -> impl Iterator<Item = &str> {
    term.split(|ch: char| ch == '(' || ch == ')' || ch.is_whitespace())
        .filter(|word| !word.is_empty() && !word.starts_with('"'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_symbol_replaces_whole_symbols_only() {
        assert_eq!(
            replace_symbol("(and m!1 m!10 (f m!1))", "m!1", "true"),
            "(and true m!10 (f true))"
        );
        assert_eq!(replace_symbol("m!1", "m!1", "x"), "x");
    }

    #[test]
    fn heads_words_and_patterns() {
        assert_eq!(head("(select a k)"), Some("select"));
        assert_eq!(head("k"), None);
        assert!(is_logical("=>"));
        assert!(!is_logical("select"));
        assert_eq!(
            words("(f (+ k!q1 1))").collect::<Vec<_>>(),
            ["f", "+", "k!q1", "1"]
        );
        assert_eq!(with_pattern("b".into(), &None), None);
        assert_eq!(
            with_pattern("b".into(), &Some("(f k)".into())).as_deref(),
            Some("(! b :pattern ((f k)))")
        );
    }

    #[test]
    fn flatten_takes_scalars_and_lists_of_scalars() {
        let mut args = Vec::new();
        let mut sorts = Vec::new();
        let list = Val::List {
            len: "n".into(),
            data: Some(Store::Leaf("a".into(), "Int")),
            elem: crate::sema::Type::named("int64"),
        };
        let tuple = Val::Tuple(vec![Val::Bool("b".into()), Val::Str("s".into())]);
        assert!(flatten(&list, &mut args, &mut sorts).is_some());
        assert!(flatten(&tuple, &mut args, &mut sorts).is_some());
        assert_eq!(args, ["n", "a", "b", "s"]);
        assert_eq!(sorts, ["Int", "(Array Int Int)", "Bool", "String"]);
        assert!(flatten(&Val::Unit, &mut args, &mut sorts).is_none());
    }
}
