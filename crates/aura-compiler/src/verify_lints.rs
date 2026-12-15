//! Spec-quality lints (ADR-0231): contracts that say too little about the
//! code they describe.
//!
//! A proof is only as good as the contract it proves. These lints flag a
//! public function with no contract, an `ensures` that names nothing the
//! function produces, an `ensures` that holds whatever the body does, and
//! a `requires` that no check of the body needs. Each is a warning at
//! verification level `contracts` and an error at `strict`, and
//! `@allow("name")` above a function turns one off for that function.
//!
//! The first two read the declaration only. The last two ask the solver:
//! the body is replaced by any result its type allows, or one `requires`
//! clause is left out and the function's checks are asked again.

use std::collections::{BTreeMap, BTreeSet};

use super::exec::{Exec, Goal, Val};
use super::{ObligationKind, Status, VerifyContext};
use crate::ast::{ContractClause, ContractKind, FunctionDecl, ParamMode};
use crate::diag::{Diagnostic, DiagnosticSeverity, Span};
use crate::mir::{MirFunction, MirReceiverKind};
use crate::sema::Type;

/// How the spec-quality lints report (ADR-0231). The verification level
/// in `Aura.toml` picks it: `contracts` warns, `strict` makes each lint an
/// error, and `off` runs none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpecLints {
    /// No lint runs.
    Off,
    /// Each lint is a warning, and does not fail the run.
    #[default]
    Warn,
    /// Each lint is an error, and fails the run.
    Error,
}

impl SpecLints {
    fn severity(self) -> DiagnosticSeverity {
        match self {
            SpecLints::Error => DiagnosticSeverity::Error,
            _ => DiagnosticSeverity::Warning,
        }
    }
}

/// One spec-quality lint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LintKind {
    /// A public function with no `requires` or `ensures`.
    MissingContract,
    /// An `ensures` that names neither `result` nor anything the function
    /// may change.
    EnsuresIgnoresResult,
    /// An `ensures` that holds whatever the body does.
    VacuousEnsures,
    /// A `requires` that no check of the body needs.
    UnusedRequires,
}

impl LintKind {
    pub const ALL: [LintKind; 4] = [
        LintKind::MissingContract,
        LintKind::EnsuresIgnoresResult,
        LintKind::VacuousEnsures,
        LintKind::UnusedRequires,
    ];

    pub fn code(self) -> &'static str {
        match self {
            LintKind::MissingContract => "AU5170",
            LintKind::EnsuresIgnoresResult => "AU5171",
            LintKind::VacuousEnsures => "AU5172",
            LintKind::UnusedRequires => "AU5173",
        }
    }

    /// The name `@allow` takes.
    pub fn name(self) -> &'static str {
        crate::ast::SPEC_LINT_NAMES[self as usize]
    }
}

/// A lint a function's contract raised.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lint {
    pub kind: LintKind,
    /// The name the report shows for the function.
    pub function: String,
    pub span: Span,
    pub message: String,
    pub help: String,
}

impl Lint {
    /// The lint as a diagnostic of the severity `level` gives it.
    pub fn diagnostic(&self, level: SpecLints) -> Diagnostic {
        Diagnostic::coded_at(self.kind.code(), self.span, self.message.clone())
            .with_severity(level.severity())
            .with_note(format!(
                "in `{}`; `@allow(\"{}\")` above the function turns this lint off",
                self.function,
                self.kind.name()
            ))
            .with_help(self.help.clone())
    }
}

/// Whether `clause` came from a refinement type on the signature rather
/// than a line of the body: such a clause reports where the parameter or
/// result is declared.
pub(super) fn is_refinement(decl: &FunctionDecl, clause: &ContractClause) -> bool {
    decl.params.iter().any(|param| param.span == clause.span)
        || decl.return_type.span == clause.span
}

/// Whether the lints look at `decl` at all, and whether `kind` is allowed.
pub(super) fn lint_on(decl: &FunctionDecl, kind: LintKind) -> bool {
    !decl.spec && !decl.lemma && !decl.allowed_lints.iter().any(|name| name == kind.name())
}

/// Whether `decl`, a public function, is one no contract is asked of: an
/// entry point, a test, a hook the language calls by name, or a function
/// the compiler made.
fn exempt_from_contract(decl: &FunctionDecl) -> bool {
    decl.name == "main"
        || decl.name.starts_with("test_")
        || decl.name.starts_with("__")
        || decl.name.contains(crate::ast::PROPERTY_SETTER_SUFFIX)
}

/// The lints that read `decl`'s declaration alone: a public function with
/// no contract, and an `ensures` that names nothing the function produces.
/// `inherits` says the function takes its contract from a trait method.
pub(super) fn declaration_lints(decl: &FunctionDecl, public: &str, inherits: bool) -> Vec<Lint> {
    let mut lints = Vec::new();
    let has_contract = decl
        .contracts
        .iter()
        .any(|clause| matches!(clause.kind, ContractKind::Requires | ContractKind::Ensures));
    if decl.public
        && !has_contract
        && !inherits
        && !exempt_from_contract(decl)
        && lint_on(decl, LintKind::MissingContract)
    {
        lints.push(Lint {
            kind: LintKind::MissingContract,
            function: public.to_string(),
            span: decl.span,
            message: format!("public function `{public}` has no contract"),
            help: "state what it needs in `requires` and what it gives in `ensures`, or write `@trusted(\"reason\")` with a contract it is checked against".into(),
        });
    }
    if lint_on(decl, LintKind::EnsuresIgnoresResult) {
        for clause in &decl.contracts {
            if clause.kind == ContractKind::Ensures && ignores_outputs(decl, clause) {
                lints.push(Lint {
                    kind: LintKind::EnsuresIgnoresResult,
                    function: public.to_string(),
                    span: clause.span,
                    message: format!(
                        "`ensures {}` says nothing about what `{public}` returns or changes",
                        clause.text
                    ),
                    help: "name `result`, or a `mut` parameter, in the clause; a fact about the inputs alone belongs in a `requires`".into(),
                });
            }
        }
    }
    lints
}

/// Whether `clause` reads only the function's inputs: none of `result`,
/// a `mut` parameter, or `self` when the method may change it. A clause
/// that reads any other name (a module value, a bound name) is given the
/// benefit of the doubt.
fn ignores_outputs(decl: &FunctionDecl, clause: &ContractClause) -> bool {
    let read = read_names(&clause.condition);
    let mut inputs: BTreeSet<&str> = BTreeSet::new();
    for param in &decl.params {
        if param.mode == ParamMode::BorrowMut {
            if read.contains(&param.name) {
                return false;
            }
        } else {
            inputs.insert(&param.name);
        }
    }
    let changes_self = matches!(
        decl.receiver,
        Some(crate::ast::ReceiverKind::BorrowMut | crate::ast::ReceiverKind::Value)
    );
    if read.contains("result") || (changes_self && read.contains("self")) {
        return false;
    }
    if decl.receiver.is_some() {
        inputs.insert("self");
    }
    let olds: BTreeSet<&str> = clause.olds.iter().map(|old| old.name.as_str()).collect();
    read.iter()
        .all(|name| inputs.contains(name.as_str()) || olds.contains(name.as_str()))
}

/// The names `expr` reads as values: every name but those it calls.
fn read_names(expr: &crate::ast::Expr) -> BTreeSet<String> {
    let text = format!("{:?}", expr.kind);
    let called: BTreeSet<String> = text
        .match_indices("callee: Expr { kind: Name(\"")
        .filter_map(|(at, pattern)| {
            let rest = &text[at + pattern.len()..];
            rest.find('"').map(|end| rest[..end].to_string())
        })
        .collect();
    super::spec::free_names(expr)
        .into_iter()
        .filter(|name| !called.contains(name))
        .collect()
}

impl Exec<'_> {
    /// For the erased-body lint: on entry the contract holds; then the
    /// body is replaced by any result of its type and any new value of
    /// each `mut` parameter, and each `ensures` is asked as a check. One
    /// that is proved holds whatever the body does. Gives the position of
    /// each such check among the obligations, with the clause it asks.
    pub(super) fn erased_body_ensures(
        &mut self,
        decl: &'_ FunctionDecl,
    ) -> Vec<(usize, ContractClause)> {
        let entry = self.entry_state();
        self.assume_entry_requires(&entry);
        self.assume_entry_invariant(&entry);
        self.assume_entry_parameters(&entry);
        let function: &MirFunction = self.function;
        let mut post: BTreeMap<String, Val> = BTreeMap::new();
        for (name, value) in &entry.env {
            let changed = if name == "self" {
                function.receiver == Some(MirReceiverKind::BorrowMut)
            } else {
                function
                    .params
                    .iter()
                    .any(|param| &param.name == name && param.passing == MirReceiverKind::BorrowMut)
            };
            let value = match (changed, self.local_types.get(name).cloned()) {
                (true, Some(ty)) => self.fresh(&ty, name),
                _ => value.clone(),
            };
            post.insert(name.clone(), value);
        }
        let result = match &function.return_type {
            Type::Unit => Val::Unit,
            ty => self.fresh(ty, "result"),
        };
        // What the result's and the changed values' types promise holds.
        let returned: Vec<Val> = std::iter::once(result.clone())
            .chain(post.values().cloned())
            .collect();
        self.assume_record_invariants(&entry, returned.iter());
        let decl_module = self.cx.decl_module(decl);
        let mut asked = Vec::new();
        for clause in &decl.contracts {
            if clause.kind != ContractKind::Ensures || is_refinement(decl, clause) {
                continue;
            }
            let mut env = post.clone();
            env.insert("result".to_string(), result.clone());
            let prev_proving = self.proving;
            let prev_module = self.spec_module.clone();
            self.proving = false;
            if let Some(module_name) = decl_module {
                self.spec_module = module_name.to_string();
            }
            let mut olds_ok = true;
            for old in &clause.olds {
                let mut wd = Vec::new();
                match self.spec(&old.expr, &entry.env, &mut wd, 0) {
                    Ok(value) => {
                        env.insert(old.name.clone(), value);
                    }
                    Err(_) => olds_ok = false,
                }
            }
            self.spec_module = prev_module;
            self.proving = prev_proving;
            if !olds_ok {
                continue;
            }
            let position = self.obligations.len();
            self.prove_clause_in(
                &entry,
                ObligationKind::Ensures,
                clause.span,
                format!("`ensures {}` with the body erased", clause.text),
                clause,
                &env,
                decl_module,
            );
            // A named `spec def` the clause reads may first add the check
            // of its measure: the clause's own check is the `ensures` one.
            let own = self.obligations[position..]
                .iter()
                .position(|obligation| obligation.kind == ObligationKind::Ensures)
                .map(|offset| position + offset);
            if let Some(own) =
                own.filter(|own| matches!(self.obligations[*own].goal, Goal::Holds(_)))
            {
                asked.push((own, clause.clone()));
            }
        }
        asked
    }
}

/// The lint for each `ensures` the erased-body run proved.
pub(super) fn vacuous_lints(
    public: &str,
    asked: &[(usize, ContractClause)],
    statuses: &[Status],
) -> Vec<Lint> {
    asked
        .iter()
        .filter(|(position, _)| statuses.get(*position) == Some(&Status::Proved))
        .map(|(_, clause)| Lint {
            kind: LintKind::VacuousEnsures,
            function: public.to_string(),
            span: clause.span,
            message: format!(
                "`ensures {}` holds whatever the body of `{public}` does",
                clause.text
            ),
            help: "it follows from the `requires` and the types alone, so it proves nothing about the code; say what the body computes".into(),
        })
        .collect()
}

/// The written `requires` clauses of `decl` the unused-requires lint asks
/// about, when the lint is on for it.
pub(super) fn requires_to_try(decl: &FunctionDecl) -> Vec<&ContractClause> {
    // A generator's checks are in its body, which runs after the call
    // the lint would erase the clause from.
    if !lint_on(decl, LintKind::UnusedRequires)
        || decl.proof.as_ref().is_some_and(|m| m.is_trusted())
        || crate::sema::is_generator_wrapper(decl)
    {
        return Vec::new();
    }
    decl.contracts
        .iter()
        .filter(|clause| clause.kind == ContractKind::Requires && !is_refinement(decl, clause))
        .collect()
}

/// The unused-requires lint for `clause`, when every check of the run
/// without it (but the contract's own satisfiability) is still proved.
pub(super) fn unused_requires_lint(
    public: &str,
    clause: &ContractClause,
    exec: &Exec<'_>,
    statuses: &[Status],
) -> Option<Lint> {
    let all_proved = exec
        .obligations
        .iter()
        .zip(statuses)
        .filter(|(obligation, _)| obligation.kind != ObligationKind::Satisfiable)
        .all(|(_, status)| *status == Status::Proved);
    (all_proved && exec.unsupported.is_none()).then(|| Lint {
        kind: LintKind::UnusedRequires,
        function: public.to_string(),
        span: clause.span,
        message: format!(
            "no check of `{public}` needs `requires {}`",
            clause.text
        ),
        help: "every check of the body is proved without it; drop it, or keep it with `@allow(\"unused-requires\")` when it states a domain the callers must respect".into(),
    })
}

/// Whether function `name` of `cx` implements a trait method with a
/// contract, which it keeps.
pub(super) fn inherits_contract(cx: &VerifyContext<'_>, name: &str) -> bool {
    cx.implemented(name).is_some_and(|method| {
        method
            .contracts
            .iter()
            .any(|clause| matches!(clause.kind, ContractKind::Requires | ContractKind::Ensures))
    })
}
