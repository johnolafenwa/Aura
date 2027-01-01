//! `aura verify`: static proof that a program's checks cannot fail
//! (verification checkpoint stage V2).
//!
//! The verifier lowers the checked program to MIR, names every trap
//! (`mir::checks`), and stops before the ownership pass, since retains and
//! releases carry no logical meaning. Each function is then executed
//! symbolically ([`exec`]) into SMT-LIB obligations, which an external
//! solver ([`smt`]) proves or refutes one at a time. A function is proved
//! modularly: a call relies only on its callee's contract ([`spec`]).
//!
//! Every obligation is reported as proved, failed with a counterexample,
//! unknown (the solver gave up), or unsupported (the step is outside the
//! subset the encoding models). Only proved obligations count as proof.

#[path = "verify_arrays.rs"]
mod arrays;
#[path = "verify_bits.rs"]
mod bits;
#[path = "verify_cache.rs"]
mod cache;
#[path = "verify_closures.rs"]
mod closures;
#[path = "verify_collections.rs"]
mod collections;
#[path = "verify_exec.rs"]
mod exec;
pub(crate) use exec::CHECK_FAILURE_SITE;
#[path = "verify_float.rs"]
mod float;
#[path = "verify_frame.rs"]
mod frame;
#[path = "verify_generators.rs"]
mod generators;
#[path = "verify_guard.rs"]
mod guard;
#[path = "verify_integers.rs"]
mod integers;
#[path = "verify_level.rs"]
mod level;
pub use level::{stopped, Level, Setting};
#[path = "verify_lints.rs"]
mod lints;
pub use lints::{Lint, LintKind, SpecLints};
#[path = "verify_members.rs"]
mod members;
#[path = "verify_notices.rs"]
mod notices;
#[path = "verify_private.rs"]
mod private;
#[path = "verify_proof_steps.rs"]
mod proof_steps;
#[path = "verify_random.rs"]
mod random;
#[path = "verify_raw_memory.rs"]
mod raw_memory;
#[path = "verify_recovery.rs"]
mod recovery;
#[path = "verify_shapes.rs"]
mod shapes;
#[path = "verify_simd.rs"]
mod simd;
#[path = "verify_smt.rs"]
pub mod smt;
#[path = "verify_spec.rs"]
mod spec;
#[path = "verify_stability.rs"]
mod stability;
#[path = "verify_tensor.rs"]
mod tensor;
#[path = "verify_text.rs"]
mod text;
#[path = "verify_totals.rs"]
mod totals;
#[path = "verify_waits.rs"]
mod waits;
#[path = "verify_workflow.rs"]
mod workflow;
pub use workflow::{
    package_source_root, verify_files, Deny, FileReport, MustVerify, PackageReport, Totals,
    MODULE_BODY,
};

use std::collections::{BTreeMap, BTreeSet};

use crate::ast::{ContractClause, ContractKind, FunctionDecl};
use crate::diag::{Diagnostic, Span};
use crate::mir::{MirClass, MirEnum, MirFunction, MirModule};
use crate::sema::{Program, Type};

/// What `aura verify` proves about one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObligationKind {
    /// An integer result fits its type.
    Overflow,
    /// A divisor is not zero.
    DivisionByZero,
    /// A list index selects an element.
    IndexInRange,
    /// An `assert` statement holds.
    Assert,
    /// A callee's `requires` clause holds at a call.
    Requires,
    /// An `ensures` clause holds on return.
    Ensures,
    /// A loop `invariant` holds on entry and after every iteration.
    LoopInvariant,
    /// A `decreases` measure stays at least 0 and gets smaller.
    Decreases,
    /// A class invariant holds where it is checked.
    ClassInvariant,
    /// A `dict` key read with brackets, or a `set` element removed, is
    /// there.
    KeyPresent,
    /// The `requires` clauses and class invariants a function assumes on
    /// entry can hold together.
    Satisfiable,
    /// The whole body, when it takes a step the verifier cannot reason
    /// about at all (raw memory effects, for example).
    Body,
    /// A `todo` stub: the body is not written yet, and a run that reaches
    /// it stops.
    Todo,
    /// A check a builtin or a pattern makes: `min` or `max` has an element
    /// to return, and an owned pattern takes the payload it selected.
    Builtin,
    /// An `example` clause agrees with its function's contract: some
    /// result the contract allows gives the example (ADR-0232).
    Example,
}

impl ObligationKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Overflow => "overflow",
            Self::DivisionByZero => "division by zero",
            Self::IndexInRange => "index in range",
            Self::Assert => "assert",
            Self::Requires => "requires",
            Self::Ensures => "ensures",
            Self::LoopInvariant => "loop invariant",
            Self::Decreases => "decreases",
            Self::ClassInvariant => "class invariant",
            Self::KeyPresent => "key present",
            Self::Satisfiable => "satisfiable contract",
            Self::Body => "function body",
            Self::Todo => "todo",
            Self::Builtin => "built-in",
            Self::Example => "example",
        }
    }

    /// Whether the check states something the program wrote: an `assert`,
    /// a contract clause, or a class invariant. Implicit checks (overflow,
    /// division, indexes, keys, built-in checks) and the outcomes of a whole body are not.
    /// A written check that is not proved makes its function failed.
    pub fn is_written(self) -> bool {
        matches!(
            self,
            Self::Assert
                | Self::Requires
                | Self::Ensures
                | Self::LoopInvariant
                | Self::Decreases
                | Self::ClassInvariant
                | Self::Satisfiable
                | Self::Example
        )
    }
}

/// What `aura verify` says about one function as a whole (ADR-0221).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FunctionStatus {
    /// Every check and contract clause is proved.
    Proved,
    /// Some implicit check (overflow, index, key, division) is not proved,
    /// or depends on a step the verifier does not model, or the body is a
    /// `todo` stub. Those checks stay in the program and stop a run that
    /// breaks them.
    RuntimeChecked,
    /// Marked `@trusted("reason")`: the body is not proved, and callers
    /// rely on its contract, which is checked at run time.
    Trusted,
    /// A written contract clause, `assert`, or class invariant is not
    /// proved, the contract can never hold, or a `@verified` function has a
    /// check that is not proved.
    Failed,
}

impl FunctionStatus {
    pub const ALL: [FunctionStatus; 4] = [
        FunctionStatus::Proved,
        FunctionStatus::RuntimeChecked,
        FunctionStatus::Trusted,
        FunctionStatus::Failed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::RuntimeChecked => "runtime-checked",
            Self::Trusted => "trusted",
            Self::Failed => "failed",
        }
    }
}

/// One function of a report and its status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionReport {
    /// The name the report shows for the function.
    pub name: String,
    pub span: Span,
    pub status: FunctionStatus,
    /// The `@verified` or `@trusted` marker the function carries.
    pub marker: Option<crate::ast::ProofMarker>,
    /// How many of its checks the report holds, and how many are proved.
    /// A trusted function's body is not checked, so it has none.
    pub checks: usize,
    pub proved: usize,
}

/// A branch on the path of a failing run: its line, and whether its
/// condition held there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PathStep {
    pub line: usize,
    pub taken: bool,
}

/// The outcome of one obligation.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Status {
    Proved,
    /// The solver found inputs that break the check.
    Failed {
        counterexample: Vec<(String, String)>,
        /// Which way each branch on the failing run's path went.
        #[serde(default)]
        path: Vec<PathStep>,
    },
    /// The solver gave up or ran out of time.
    Unknown,
    /// The check depends on a step the encoding does not model.
    Unsupported(String),
}

impl Status {
    fn rank(&self) -> u8 {
        match self {
            Status::Proved => 0,
            Status::Unsupported(_) => 1,
            Status::Unknown => 2,
            Status::Failed { .. } => 3,
        }
    }
}

/// One source check and what the verifier showed about it. A check that
/// several paths or copies of a generic function reach is proved only when
/// every one of them is.
#[derive(Clone, Debug)]
pub struct ObligationReport {
    pub kind: ObligationKind,
    pub function: String,
    pub span: Span,
    pub message: String,
    pub status: Status,
    /// What most likely closes the check when it is not proved.
    pub fix: Fix,
    /// An identifier that stays the same while the function, the kind and
    /// message of the check, and its place among the function's checks of
    /// that kind and message do: lines moving above it do not change it.
    pub id: String,
    /// A `requires` of a standard library function at a call from outside
    /// its module. Unproved, it is a run-time check of the library, not a
    /// broken contract of the caller (ADR-0238). Also a class invariant of
    /// an object that a function value or a trait object hands on: unproved,
    /// it keeps every check of the program.
    pub library: bool,
}

/// What most likely closes a check that is not proved (ADR-0222). It is a
/// guide for a reader or an agent, read off the kind of the check and the
/// values its goal depends on, not a proof that the change suffices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fix {
    /// The check is proved.
    #[default]
    None,
    /// The inputs the counterexample names reach the failure: add a
    /// `requires` that rules them out, or the code has a bug.
    StrengthenRequires,
    /// The check reads a value a loop changes: state what the loop keeps
    /// true in an `invariant`, or strengthen the one it has.
    AddLoopInvariant,
    /// The check reads what a call returns or writes: the callee's
    /// `ensures` says too little about it.
    StrengthenCalleeEnsures(String),
    /// A callee's `requires` is not met at the call: establish it before
    /// the call, or require it of this function's callers.
    EstablishCalleeRequires,
    /// The `requires` clauses and invariants can never hold together.
    FixContract,
    /// The check depends on a step the verifier does not model: restate
    /// the code, or keep the runtime check.
    NotModeled,
    /// The solver could not decide in time: add an `assert` that splits
    /// the case, or a fact that narrows it.
    SplitOrNarrow,
    /// A `todo` stub: write the body.
    WriteBody,
    /// An `example` no result the contract allows can give: fix the
    /// example or the contract.
    FixExample,
}

impl Fix {
    /// The fix category as one word for JSON.
    pub fn category(&self) -> &'static str {
        match self {
            Fix::None => "none",
            Fix::StrengthenRequires => "strengthen-requires",
            Fix::AddLoopInvariant => "add-loop-invariant",
            Fix::StrengthenCalleeEnsures(_) => "strengthen-callee-ensures",
            Fix::EstablishCalleeRequires => "establish-callee-requires",
            Fix::FixContract => "fix-contract",
            Fix::NotModeled => "not-modeled",
            Fix::SplitOrNarrow => "split-or-narrow",
            Fix::WriteBody => "write-body",
            Fix::FixExample => "fix-example",
        }
    }

    /// One sentence on what to do.
    pub fn hint(&self) -> String {
        match self {
            Fix::None => "nothing: the check is proved".to_string(),
            Fix::StrengthenRequires => "add a `requires` that rules out the counterexample's inputs, or fix the code if those inputs are valid".to_string(),
            Fix::AddLoopInvariant => "state what the loop keeps true in an `invariant`, or strengthen the one it has".to_string(),
            Fix::StrengthenCalleeEnsures(callee) => format!("strengthen the `ensures` of `{callee}`, whose result or writes the check reads"),
            Fix::EstablishCalleeRequires => "establish the callee's `requires` before the call, or require it of this function's callers".to_string(),
            Fix::FixContract => "fix the `requires` clauses or invariants that contradict each other".to_string(),
            Fix::NotModeled => "restate the code with steps the verifier models, or keep the runtime check (or mark the function `@trusted`)".to_string(),
            Fix::SplitOrNarrow => "add an `assert` that splits the case, a `requires` that narrows it, or raise `--timeout`".to_string(),
            Fix::WriteBody => "write the body of the `todo` stub".to_string(),
            Fix::FixExample => "fix the example, or the `ensures` that rules it out".to_string(),
        }
    }
}

/// The fix for `obligation` of `exec` with `status`.
fn fix_for(exec: &exec::Exec<'_>, obligation: &exec::Obligation, status: &Status) -> Fix {
    match status {
        Status::Proved => return Fix::None,
        Status::Unknown => return Fix::SplitOrNarrow,
        Status::Unsupported(_) if obligation.kind == ObligationKind::Todo => return Fix::WriteBody,
        Status::Unsupported(_) => return Fix::NotModeled,
        Status::Failed { .. } => {}
    }
    match obligation.kind {
        ObligationKind::Satisfiable => return Fix::FixContract,
        ObligationKind::Example => return Fix::FixExample,
        ObligationKind::LoopInvariant | ObligationKind::Decreases => return Fix::AddLoopInvariant,
        _ => {}
    }
    let origins = exec.origins_of(obligation);
    if origins.contains(&&exec::Origin::Loop) {
        return Fix::AddLoopInvariant;
    }
    if let Some(exec::Origin::Call(callee)) = origins
        .iter()
        .find(|origin| matches!(origin, exec::Origin::Call(_)))
    {
        return Fix::StrengthenCalleeEnsures(callee.clone());
    }
    if obligation.kind == ObligationKind::Requires {
        return Fix::EstablishCalleeRequires;
    }
    Fix::StrengthenRequires
}

/// The stable identifier of the `nth` check of `function` with `kind` and
/// `message` in a module.
fn obligation_id(function: &str, kind: ObligationKind, message: &str, nth: usize) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in [function, kind.name(), message, &nth.to_string()] {
        hasher.update(part.len().to_le_bytes());
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let hex: String = digest[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("AV{hex}")
}

/// The result of `aura verify`.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub solver: String,
    pub functions: usize,
    /// How many functions the proof cache answered.
    pub cached: usize,
    /// With [`Options::prove_sites`], the element accesses proved to need
    /// no bounds check, by MIR function name, block, and position.
    pub proved_sites: BTreeSet<(String, usize, usize)>,
    pub obligations: Vec<ObligationReport>,
    /// Each function [`Options::must_verify`] names, and how many of its
    /// checks are not proved.
    pub must_verify: Vec<MustVerify>,
    /// The imported modules whose functions this run did not verify.
    pub unchecked_modules: Vec<String>,
    /// With [`Options::cross_check`], the checks the two solvers disagree
    /// about, and with [`EngineMode::Check`] the checks the built-in
    /// engine proved and the solver refuted. Each is undecided in
    /// `obligations`.
    pub disputes: Vec<Dispute>,
    /// How many checks the built-in proof engine proved without asking
    /// the solver, counted per path and copy of a function, in the
    /// functions this run solved (not those the cache answered).
    pub engine_proved: usize,
    /// Every function the report covers and its status, in source order.
    pub function_reports: Vec<FunctionReport>,
    /// With [`Options::engine_without_solver`], no solver was found: only
    /// the built-in engine answered, and every other check is undecided.
    pub solver_missing: bool,
    /// The spec-quality lints the contracts raised (ADR-0231), in source
    /// order, and how they report.
    pub lints: Vec<Lint>,
    pub spec_lints: SpecLints,
    /// With [`Options::stability`], the checks the solver proved and then
    /// did not prove when asked again another way (ADR-0244).
    pub unstable: Vec<Unstable>,
}

/// A proved check whose proof depends on solver luck: asked again with
/// another random seed or a smaller limit, the solver did not prove it.
#[derive(Clone, Debug)]
pub struct Unstable {
    /// The check's position in [`Report::obligations`].
    pub obligation: usize,
    /// The ways of asking that did not prove it, such as `seed 2`.
    pub variants: Vec<String>,
}

/// A check the first solver proved and the second solver of a cross-check
/// found inputs to break.
#[derive(Clone, Debug)]
pub struct Dispute {
    /// The check's position in [`Report::obligations`].
    pub obligation: usize,
    /// The second solver's program.
    pub second: String,
    /// Whether the check was proved by the built-in engine, and the
    /// solver (`second`) is what refuted it.
    pub engine: bool,
}

impl Report {
    pub fn proved(&self) -> usize {
        self.obligations
            .iter()
            .filter(|obligation| obligation.status == Status::Proved)
            .count()
    }

    /// How many checks failed: the solver found inputs that break them,
    /// or their function's contract can never hold.
    pub fn failed(&self) -> usize {
        self.count(|status| matches!(status, Status::Failed { .. }))
    }

    /// The second solver that found inputs breaking obligation `index`,
    /// which the first solver proved.
    pub fn disputed_by(&self, index: usize) -> Option<&str> {
        self.disputes
            .iter()
            .find(|dispute| dispute.obligation == index)
            .map(|dispute| dispute.second.as_str())
    }

    /// How many checks depend on a step the verifier does not model.
    pub fn not_modeled(&self) -> usize {
        self.obligations
            .iter()
            .filter(|obligation| {
                obligation.kind != ObligationKind::Todo
                    && matches!(obligation.status, Status::Unsupported(_))
            })
            .count()
    }

    /// How many `todo` stubs the report holds.
    pub fn todos(&self) -> usize {
        self.obligations
            .iter()
            .filter(|obligation| obligation.kind == ObligationKind::Todo)
            .count()
    }

    /// How many checks the solver could not decide in time.
    pub fn undecided(&self) -> usize {
        self.count(|status| *status == Status::Unknown)
    }

    fn count(&self, is: impl Fn(&Status) -> bool) -> usize {
        self.obligations
            .iter()
            .filter(|obligation| is(&obligation.status))
            .count()
    }

    /// Whether every obligation was proved.
    pub fn is_proved(&self) -> bool {
        self.proved() == self.obligations.len()
    }

    /// How many lints are errors: all of them at level `strict`.
    pub fn lint_errors(&self) -> usize {
        match self.spec_lints {
            SpecLints::Error => self.lints.len(),
            _ => 0,
        }
    }

    /// A diagnostic for every obligation that was not proved, in source
    /// order.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.obligations
            .iter()
            .enumerate()
            .filter_map(|(index, obligation)| {
                let what = &obligation.message;
                if let Some(dispute) = self.disputes.iter().find(|d| d.obligation == index) {
                    let second = &dispute.second;
                    let first = if dispute.engine {
                        "the built-in proof engine".to_string()
                    } else {
                        self.solver.clone()
                    };
                    return Some(
                        Diagnostic::coded_at(
                            "AU5123",
                            obligation.span,
                            format!("solvers disagree about {what}"),
                        )
                        .with_note(format!(
                            "in `{}` ({} check): {first} proved it, and `{second}` found inputs that break it",
                            obligation.function,
                            obligation.kind.name(),
                        ))
                        .with_help("one of the solvers is wrong here, so the check counts as undecided"),
                    );
                }
                let diagnostic = match &obligation.status {
                    Status::Proved => return None,
                    _ if obligation.kind == ObligationKind::Todo => Diagnostic::coded_at(
                        "AU5150",
                        obligation.span,
                        format!("`{}` is a `todo` stub", obligation.function),
                    )
                    .with_note("a run that reaches it stops; callers are verified against the contract alone")
                    .with_help("write the body, then `aura verify` proves it against the contract"),
                    Status::Failed { .. } if obligation.kind == ObligationKind::Example => {
                        Diagnostic::coded_at(
                            "AU5174",
                            obligation.span,
                            format!("{what} contradicts the contract"),
                        )
                        .with_note(format!(
                            "in `{}`: no result the `ensures` allows gives this example, so the example or the contract is wrong",
                            obligation.function
                        ))
                        .with_help("fix the example, or the `ensures` that rules it out")
                    }
                    Status::Failed { .. } if obligation.kind == ObligationKind::Satisfiable => {
                        Diagnostic::coded_at(
                            "AU5120",
                            obligation.span,
                            format!("{what} can never hold"),
                        )
                        .with_note(format!(
                            "in `{}`: no call can meet this, so its checks pass for nothing and it does not count as proved",
                            obligation.function
                        ))
                    }
                    Status::Failed { counterexample, .. } => {
                        let mut diagnostic = Diagnostic::coded_at(
                            "AU5101",
                            obligation.span,
                            format!("cannot prove {what}"),
                        )
                        .with_note(format!("in `{}` ({} check)", obligation.function, obligation.kind.name()));
                        if !counterexample.is_empty() {
                            let values = counterexample
                                .iter()
                                .map(|(name, value)| format!("{name} = {value}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            diagnostic =
                                diagnostic.with_note(format!("counterexample: {values}"));
                        }
                        diagnostic
                    }
                    Status::Unknown => Diagnostic::coded_at(
                        "AU5102",
                        obligation.span,
                        format!("the solver could not decide {what}"),
                    )
                    .with_note(format!("in `{}` ({} check)", obligation.function, obligation.kind.name()))
                    .with_help("raise the limit with `--timeout <ms>`, or add a `requires`, `invariant`, or `assert` that narrows the case"),
                    Status::Unsupported(reason) => Diagnostic::coded_at(
                        "AU5104",
                        obligation.span,
                        format!("cannot check {what}: {reason}"),
                    )
                    .with_note(format!("in `{}` ({} check)", obligation.function, obligation.kind.name())),
                };
                Some(diagnostic)
            })
            .chain(self.unverified().map(MustVerify::diagnostic))
            .chain(self.lints.iter().map(|lint| lint.diagnostic(self.spec_lints)))
            .chain(self.unstable.iter().map(|unstable| self.unstable_diagnostic(unstable)))
            .collect()
    }

    /// The warning for a proof that depends on solver luck (`AU5165`).
    fn unstable_diagnostic(&self, unstable: &Unstable) -> Diagnostic {
        let obligation = &self.obligations[unstable.obligation];
        Diagnostic::coded_at(
            "AU5165",
            obligation.span,
            format!("the proof of {} depends on solver luck", obligation.message),
        )
        .with_severity(crate::diag::DiagnosticSeverity::Warning)
        .with_note(format!(
            "in `{}` ({} check): proved, but not proved again with {}",
            obligation.function,
            obligation.kind.name(),
            unstable.variants.join(", ")
        ))
        .with_help("make the proof plain with an `assert ... by`, a `calc` chain, a lemma call, or a quantifier `trigger`")
    }
}

thread_local! {
    /// The standard library module `aura verify --std` is checking on
    /// this thread, if any.
    static STD_MODULE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Runs `body` while module `name` of the standard library is the one
/// being verified, so its own members get the models callers get.
pub(crate) fn with_std_module<R>(name: &str, body: impl FnOnce() -> R) -> R {
    let previous = STD_MODULE.with(|module| module.replace(Some(name.to_string())));
    let result = body();
    STD_MODULE.with(|module| *module.borrow_mut() = previous);
    result
}

/// Whether `aura verify --std` is checking module `name` on this thread.
pub(crate) fn verifying_std_module(name: &str) -> bool {
    STD_MODULE.with(|module| module.borrow().as_deref() == Some(name))
}

/// How to run the verifier.
#[derive(Clone, Debug)]
pub struct Options {
    /// The solver program; `AURA_SMT_SOLVER` or `PATH` when `None`.
    pub solver: Option<String>,
    /// The limit for each query, in milliseconds.
    pub timeout_ms: u64,
    /// Only functions whose name contains this text.
    pub function_filter: Option<String>,
    /// Say on standard error which function is being proved when one takes
    /// long (see `verify_notices`).
    pub notices: bool,
    /// Print each query's SMT text to standard error. The default is
    /// whether `AURA_VERIFY_TRACE` is set.
    pub trace: bool,
    /// The proof cache directory; `None` solves every query.
    pub cache_dir: Option<std::path::PathBuf>,
    /// Also prove which element accesses can skip their bounds check, for
    /// a build that removes proved checks.
    pub prove_sites: bool,
    /// With [`Options::prove_sites`], prove only what decides which checks
    /// a build leaves out: the report holds `proved_sites` and not the
    /// checks `aura verify` lists.
    pub sites_only: bool,
    /// With [`Options::sites_only`], how many checks of one function the
    /// solver may leave undecided. After that many, only the built-in
    /// engine answers for the function. `None` asks about every check.
    pub undecided_limit: Option<usize>,
    /// Ask a second solver about every check the first one proves.
    pub cross_check: bool,
    /// The second solver of a cross-check; the other one of Z3 and cvc5
    /// when `None`.
    pub cross_solver: Option<String>,
    /// Whether the built-in proof engine answers checks before the
    /// solver. The default is `AURA_PROOF_ENGINE` (`on`, `off` or
    /// `check`), or on.
    pub engine: EngineMode,
    /// Solve only the checks the program wrote (contract clauses, `assert`,
    /// class invariants), as a build at level `contracts` does. The others
    /// are left out of the report.
    pub written_only: bool,
    /// When no solver is found, prove what the built-in engine can and
    /// leave the rest undecided, rather than stop with `AU5103`.
    pub engine_without_solver: bool,
    /// Also keep an undecided answer in the proof cache. Z3's resource
    /// limit makes it repeatable, so a build does not wait for the same
    /// limit on every run. `aura verify` solves such a check again.
    pub cache_undecided: bool,
    /// How the spec-quality lints report, or `Off` (ADR-0231).
    pub spec_lints: SpecLints,
    /// Whether the lints that ask the solver run: an `ensures` that holds
    /// with the body erased, and a `requires` no check needs.
    pub solver_lints: bool,
    /// Check contracts without bodies (`aura spec`, ADR-0233): each
    /// contract can hold, each example agrees with it, and the lints that
    /// read no body.
    pub spec_only: bool,
    /// Ask the solver again about each check it proved, with other random
    /// seeds and half the limit, and report the checks whose answer
    /// changes (`aura verify --stability`, ADR-0244).
    pub stability: bool,
}

/// How the built-in proof engine (the `aura-proof` crate) takes part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineMode {
    /// A check the engine proves is proved, and the solver is not asked.
    On,
    /// Every check goes to the solver.
    Off,
    /// The engine answers first, and the solver is asked about every
    /// check too. One the engine proves and the solver refutes is
    /// undecided and reported as `AU5123`: the engine was wrong.
    Check,
}

impl EngineMode {
    /// The mode `text` names: `on`, `off` or `check`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            "check" => Some(Self::Check),
            _ => None,
        }
    }

    fn from_env() -> Self {
        std::env::var("AURA_PROOF_ENGINE")
            .ok()
            .and_then(|text| Self::parse(&text))
            .unwrap_or(Self::On)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            solver: None,
            timeout_ms: 10_000,
            function_filter: None,
            notices: false,
            trace: std::env::var_os("AURA_VERIFY_TRACE").is_some(),
            cache_dir: None,
            prove_sites: false,
            sites_only: false,
            undecided_limit: None,
            cross_check: false,
            cross_solver: None,
            engine: EngineMode::from_env(),
            written_only: false,
            engine_without_solver: false,
            cache_undecided: false,
            spec_lints: SpecLints::default(),
            solver_lints: true,
            spec_only: false,
            stability: false,
        }
    }
}

/// What the executor reads about the program: MIR functions, classes and
/// enums by name, and the declarations that hold contracts.
pub(crate) struct VerifyContext<'a> {
    functions: BTreeMap<&'a str, &'a MirFunction>,
    classes: BTreeMap<&'a str, &'a MirClass>,
    enums: BTreeMap<&'a str, &'a MirEnum>,
    decls: BTreeMap<String, &'a FunctionDecl>,
    extern_decls: BTreeMap<(String, String), &'a FunctionDecl>,
    spec_defs: BTreeMap<String, &'a FunctionDecl>,
    /// The scalar module constants contracts can name, by the module that
    /// names them and the name.
    constants: BTreeMap<(String, String), exec::Val>,
    /// The build-time value of each module constant that has one, by key.
    frozen: BTreeMap<&'a str, &'a crate::const_eval::FrozenValue>,
    decl_modules_by_ptr: BTreeMap<usize, &'a str>,
    spec_return_by_ptr: BTreeMap<usize, &'a Type>,
    /// The parameter types of each module-level `spec def`.
    spec_params_by_ptr: BTreeMap<usize, &'a [Type]>,
    class_invariants: BTreeMap<String, (&'a str, Vec<ContractClause>)>,
    module_paths: BTreeSet<String>,
    module_aliases: BTreeMap<(String, String), String>,
    /// Each trait method's declaration, by `Trait.method`.
    trait_methods: BTreeMap<String, &'a FunctionDecl>,
    /// The trait method each implementation method implements, by MIR
    /// function name.
    implemented: BTreeMap<String, &'a FunctionDecl>,
    /// The module that wrote each `impl Trait for Type` method, by MIR base
    /// function name. Inherited default methods lower in the trait's module
    /// so their body resolves names there, while ownership belongs to the
    /// implementation's module.
    impl_owners: BTreeMap<String, &'a str>,
    /// The contract of each callable alias that states one, by name.
    callable_contracts: BTreeMap<String, &'a crate::sema::FunctionInfo>,
    /// The callable alias with a contract that each class field declared
    /// as one has, by class and field.
    field_contracts: BTreeMap<(String, String), String>,
    /// What each function may write of its `mut` parameters, found when a
    /// call first asks.
    frames: std::cell::OnceCell<frame::Frames<'a>>,
    /// The trait implementation methods that assume their class invariant.
    guards: guard::Guards,
    /// The private methods that assume the invariants of objects in fields.
    field_invariants: private::FieldInvariants,
    /// The contract of each local function that states one, as a
    /// declaration, by its module and the position of its `def`.
    local_decls: BTreeMap<(String, usize, usize), Box<FunctionDecl>>,
}

impl<'a> VerifyContext<'a> {
    fn new(program: &'a Program, module: &'a MirModule) -> Self {
        let mut decls = BTreeMap::new();
        let mut extern_decls = BTreeMap::new();
        let mut spec_defs = BTreeMap::new();
        let mut decl_modules_by_ptr = BTreeMap::new();
        let mut spec_return_by_ptr = BTreeMap::new();
        let mut spec_params_by_ptr = BTreeMap::new();
        let mut callable_contracts = BTreeMap::new();
        let mut class_invariants = BTreeMap::new();
        let mut field_contracts = BTreeMap::new();
        let mut trait_methods = BTreeMap::new();
        let mut impl_methods = BTreeMap::new();
        let mut impl_methods_by_name = BTreeMap::new();
        let mut impl_owners = BTreeMap::new();
        let mut module_paths = BTreeSet::new();
        let mut module_aliases = BTreeMap::new();

        for (alias, ns) in &program.imported_modules {
            module_aliases.insert(
                (program.module_name.clone(), alias.clone()),
                ns.path.clone(),
            );
        }

        for function in program.extern_functions.values() {
            if let Some(decl) = &function.contract_decl {
                decl_modules_by_ptr.insert(
                    std::ptr::from_ref(decl) as usize,
                    function.module_name.as_str(),
                );
                decls.entry(function.decl.name.clone()).or_insert(decl);
                if function.module_name != program.module_name {
                    decls
                        .entry(format!("{}::{}", function.module_name, function.decl.name))
                        .or_insert(decl);
                }
                extern_decls
                    .entry((function.module_name.clone(), function.decl.name.clone()))
                    .or_insert(decl);
            }
        }
        for (name, function) in &program.functions {
            decl_modules_by_ptr.insert(
                std::ptr::from_ref(&function.decl) as usize,
                function.module_name.as_str(),
            );
            decls.insert(name.clone(), &function.decl);
            if function.module_name != program.module_name {
                decls.insert(
                    format!("{}::{}", function.module_name, function.decl.name),
                    &function.decl,
                );
            }
            if function.decl.spec {
                spec_return_by_ptr.insert(
                    std::ptr::from_ref(&function.decl) as usize,
                    &function.signature.return_type,
                );
                spec_params_by_ptr.insert(
                    std::ptr::from_ref(&function.decl) as usize,
                    function.signature.params.as_slice(),
                );
                spec_defs.insert(name.clone(), &function.decl);
                spec_defs.insert(format!("{}::{name}", program.module_name), &function.decl);
                if function.module_name != program.module_name {
                    spec_defs.insert(
                        format!("{}::{}", function.module_name, function.decl.name),
                        &function.decl,
                    );
                }
            }
        }
        for (name, alias) in program.aliases_in_scope() {
            if let Some(info) = &alias.contract {
                decl_modules_by_ptr.insert(
                    std::ptr::from_ref(&info.decl) as usize,
                    info.module_name.as_str(),
                );
                callable_contracts.insert(name.clone(), info);
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn register_class<'a>(
            root_module_name: &str,
            class: &'a crate::sema::ClassInfo,
            decls: &mut BTreeMap<String, &'a FunctionDecl>,
            spec_defs: &mut BTreeMap<String, &'a FunctionDecl>,
            decl_modules_by_ptr: &mut BTreeMap<usize, &'a str>,
            spec_return_by_ptr: &mut BTreeMap<usize, &'a Type>,
            class_invariants: &mut BTreeMap<String, (&'a str, Vec<ContractClause>)>,
            field_contracts: &mut BTreeMap<(String, String), String>,
            callable_contracts: &BTreeMap<String, &'a crate::sema::FunctionInfo>,
        ) {
            let class_key = if class.module_name == root_module_name {
                class.decl.name.clone()
            } else {
                format!("{}.{}", class.module_name, class.decl.name)
            };
            let mir_prefix = if class.module_name == root_module_name {
                class.decl.name.clone()
            } else {
                format!("{}::{}", class.module_name, class.decl.name)
            };
            for field in &class.decl.fields {
                if let crate::ast::TypeRefKind::Named { name, args } = &field.ty.kind {
                    let qualified_alias = format!("{}::{name}", class.module_name);
                    let resolved_alias = if callable_contracts.contains_key(&qualified_alias) {
                        Some(qualified_alias)
                    } else if callable_contracts.contains_key(name) {
                        Some(name.clone())
                    } else {
                        None
                    };
                    if args.is_empty() {
                        if let Some(alias_key) = resolved_alias {
                            field_contracts
                                .entry((class_key.clone(), field.name.clone()))
                                .or_insert_with(|| alias_key.clone());
                            field_contracts
                                .entry((class.decl.name.clone(), field.name.clone()))
                                .or_insert(alias_key);
                        }
                    }
                }
            }
            for (name, method) in &class.methods {
                decl_modules_by_ptr.insert(
                    std::ptr::from_ref(&method.decl) as usize,
                    class.module_name.as_str(),
                );
                decls
                    .entry(format!("{mir_prefix}.{name}"))
                    .or_insert(&method.decl);
                if class.module_name == root_module_name {
                    decls.insert(format!("{}.{name}", class.decl.name), &method.decl);
                }
                if method.decl.spec {
                    spec_return_by_ptr.insert(
                        std::ptr::from_ref(&method.decl) as usize,
                        &method.signature.return_type,
                    );
                    spec_defs
                        .entry(format!("{class_key}.{name}"))
                        .or_insert(&method.decl);
                    spec_defs
                        .entry(format!("{mir_prefix}.{name}"))
                        .or_insert(&method.decl);
                }
                if name == crate::ast::CLASS_INVARIANT_METHOD {
                    let clauses: Vec<ContractClause> = method
                        .decl
                        .contracts
                        .iter()
                        .filter(|clause| clause.kind == ContractKind::Invariant)
                        .cloned()
                        .collect();
                    class_invariants
                        .entry(class_key.clone())
                        .or_insert((class.module_name.as_str(), clauses));
                }
            }
        }

        for class in program.classes.values() {
            register_class(
                &program.module_name,
                class,
                &mut decls,
                &mut spec_defs,
                &mut decl_modules_by_ptr,
                &mut spec_return_by_ptr,
                &mut class_invariants,
                &mut field_contracts,
                &callable_contracts,
            );
        }
        // A method of a trait implementation has the contract of its
        // declaration, found by its span: the implementation's own method,
        // or the trait's default.
        for (trait_name, info) in &program.traits {
            for (method, method_info) in &info.methods {
                decl_modules_by_ptr.insert(
                    std::ptr::from_ref(&method_info.decl) as usize,
                    info.module_name.as_str(),
                );
                trait_methods.insert(format!("{trait_name}.{method}"), &method_info.decl);
            }
        }
        fn resolve_trait_info<'a>(
            program: &'a Program,
            ns: Option<&'a crate::sema::ModuleNamespace>,
            trait_name: &str,
        ) -> Option<&'a crate::sema::TraitInfo> {
            let short_trait = trait_name.rsplit('.').next().unwrap_or(trait_name);
            if let Some(ns) = ns {
                if let Some(info) = [
                    ns.all_traits.get(trait_name),
                    ns.traits.get(trait_name),
                    ns.all_traits.get(short_trait),
                    ns.traits.get(short_trait),
                ]
                .into_iter()
                .flatten()
                .next()
                {
                    return Some(info);
                }
            }
            if let Some(info) = program.traits.get(trait_name) {
                return Some(info);
            }
            if let Some((module_path, item)) = trait_name.rsplit_once('.') {
                if let Some(target_ns) = program.module_registry.get(module_path) {
                    return target_ns
                        .all_traits
                        .get(item)
                        .or_else(|| target_ns.traits.get(item));
                }
            }
            None
        }

        for trait_impl in &program.trait_impls {
            let trait_info = resolve_trait_info(program, None, &trait_impl.trait_name);
            for (method_name, method) in &trait_impl.methods {
                let inherited = !trait_impl
                    .decl
                    .methods
                    .iter()
                    .any(|written| written.name == method.decl.name);
                let trait_method = trait_info
                    .and_then(|info| info.methods.get(method_name))
                    .map(|info| &info.decl);
                let decl_module = match trait_info {
                    Some(info) if inherited => info.module_name.as_str(),
                    _ => trait_impl.module_name.as_str(),
                };
                decl_modules_by_ptr.insert(std::ptr::from_ref(&method.decl) as usize, decl_module);
                let qualified_name = crate::mir::trait_impl_method_name(trait_impl, method_name);
                impl_owners.insert(qualified_name.clone(), trait_impl.module_name.as_str());
                impl_methods_by_name.insert(qualified_name, (&method.decl, trait_method));
                impl_methods.insert(
                    (decl_module, method.decl.span.line, method.decl.span.column),
                    (&method.decl, trait_method),
                );
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn visit_namespace<'a>(
            program: &'a Program,
            ns: &'a crate::sema::ModuleNamespace,
            visited: &mut BTreeSet<(String, usize)>,
            module_paths: &mut BTreeSet<String>,
            module_aliases: &mut BTreeMap<(String, String), String>,
            decls: &mut BTreeMap<String, &'a FunctionDecl>,
            extern_decls: &mut BTreeMap<(String, String), &'a FunctionDecl>,
            spec_defs: &mut BTreeMap<String, &'a FunctionDecl>,
            decl_modules_by_ptr: &mut BTreeMap<usize, &'a str>,
            spec_return_by_ptr: &mut BTreeMap<usize, &'a Type>,
            callable_contracts: &mut BTreeMap<String, &'a crate::sema::FunctionInfo>,
            class_invariants: &mut BTreeMap<String, (&'a str, Vec<ContractClause>)>,
            field_contracts: &mut BTreeMap<(String, String), String>,
            trait_methods: &mut BTreeMap<String, &'a FunctionDecl>,
            impl_methods: &mut BTreeMap<
                (&'a str, usize, usize),
                (&'a FunctionDecl, Option<&'a FunctionDecl>),
            >,
            impl_methods_by_name: &mut BTreeMap<
                String,
                (&'a FunctionDecl, Option<&'a FunctionDecl>),
            >,
            impl_owners: &mut BTreeMap<String, &'a str>,
        ) {
            if !visited.insert((ns.path.clone(), std::ptr::from_ref(ns) as usize)) {
                return;
            }
            module_paths.insert(ns.path.clone());
            for (alias, child) in ns.imported_modules.iter().chain(&ns.modules) {
                module_aliases.insert((ns.path.clone(), alias.clone()), child.path.clone());
            }
            for (name, alias) in ns.all_aliases.iter().chain(&ns.aliases) {
                if let Some(info) = &alias.contract {
                    decl_modules_by_ptr.insert(
                        std::ptr::from_ref(&info.decl) as usize,
                        info.module_name.as_str(),
                    );
                    callable_contracts
                        .entry(format!("{}::{name}", ns.path))
                        .or_insert(info);
                    callable_contracts.entry(name.clone()).or_insert(info);
                }
            }
            for extern_fn in ns
                .extern_functions
                .values()
                .chain(ns.all_extern_functions.values())
            {
                if let Some(decl) = &extern_fn.contract_decl {
                    decl_modules_by_ptr.insert(
                        std::ptr::from_ref(decl) as usize,
                        extern_fn.module_name.as_str(),
                    );
                    decls
                        .entry(format!(
                            "{}::{}",
                            extern_fn.module_name, extern_fn.decl.name
                        ))
                        .or_insert(decl);
                    extern_decls
                        .entry((extern_fn.module_name.clone(), extern_fn.decl.name.clone()))
                        .or_insert(decl);
                }
            }
            for (local_name, function) in ns.all_functions.iter().chain(&ns.functions) {
                decl_modules_by_ptr.insert(
                    std::ptr::from_ref(&function.decl) as usize,
                    function.module_name.as_str(),
                );
                decls
                    .entry(format!("{}::{}", function.module_name, function.decl.name))
                    .or_insert(&function.decl);
                if function.decl.spec {
                    spec_return_by_ptr.insert(
                        std::ptr::from_ref(&function.decl) as usize,
                        &function.signature.return_type,
                    );
                    spec_defs
                        .entry(format!("{}::{}", function.module_name, function.decl.name))
                        .or_insert(&function.decl);
                    spec_defs
                        .entry(format!("{}::{local_name}", ns.path))
                        .or_insert(&function.decl);
                }
            }
            for class in ns.all_classes.values().chain(ns.classes.values()) {
                register_class(
                    &program.module_name,
                    class,
                    decls,
                    spec_defs,
                    decl_modules_by_ptr,
                    spec_return_by_ptr,
                    class_invariants,
                    field_contracts,
                    callable_contracts,
                );
            }
            for (trait_name, info) in ns.all_traits.iter().chain(&ns.traits) {
                for (method, method_info) in &info.methods {
                    decl_modules_by_ptr.insert(
                        std::ptr::from_ref(&method_info.decl) as usize,
                        info.module_name.as_str(),
                    );
                    trait_methods
                        .entry(format!("{trait_name}.{method}"))
                        .or_insert(&method_info.decl);
                    trait_methods
                        .entry(format!("{}.{}.{method}", info.module_name, info.decl.name))
                        .or_insert(&method_info.decl);
                }
            }
            for trait_impl in &ns.trait_impls {
                let trait_info = resolve_trait_info(program, Some(ns), &trait_impl.trait_name);
                for (method_name, method) in &trait_impl.methods {
                    let inherited = !trait_impl
                        .decl
                        .methods
                        .iter()
                        .any(|written| written.name == method.decl.name);
                    let trait_method = trait_info
                        .and_then(|info| info.methods.get(method_name))
                        .map(|info| &info.decl);
                    let decl_module = match trait_info {
                        Some(info) if inherited => info.module_name.as_str(),
                        _ => trait_impl.module_name.as_str(),
                    };
                    decl_modules_by_ptr
                        .insert(std::ptr::from_ref(&method.decl) as usize, decl_module);
                    let qualified_name =
                        crate::mir::trait_impl_method_name(trait_impl, method_name);
                    impl_owners
                        .entry(qualified_name.clone())
                        .or_insert(trait_impl.module_name.as_str());
                    impl_methods_by_name
                        .entry(qualified_name)
                        .or_insert((&method.decl, trait_method));
                    impl_methods
                        .entry((decl_module, method.decl.span.line, method.decl.span.column))
                        .or_insert((&method.decl, trait_method));
                }
            }
            for child in ns.modules.values().chain(ns.imported_modules.values()) {
                visit_namespace(
                    program,
                    child,
                    visited,
                    module_paths,
                    module_aliases,
                    decls,
                    extern_decls,
                    spec_defs,
                    decl_modules_by_ptr,
                    spec_return_by_ptr,
                    callable_contracts,
                    class_invariants,
                    field_contracts,
                    trait_methods,
                    impl_methods,
                    impl_methods_by_name,
                    impl_owners,
                );
            }
        }

        let mut visited = BTreeSet::new();
        for ns in program
            .module_registry
            .values()
            .chain(program.imported_modules.values())
        {
            visit_namespace(
                program,
                ns,
                &mut visited,
                &mut module_paths,
                &mut module_aliases,
                &mut decls,
                &mut extern_decls,
                &mut spec_defs,
                &mut decl_modules_by_ptr,
                &mut spec_return_by_ptr,
                &mut callable_contracts,
                &mut class_invariants,
                &mut field_contracts,
                &mut trait_methods,
                &mut impl_methods,
                &mut impl_methods_by_name,
                &mut impl_owners,
            );
        }

        let mut implemented = BTreeMap::new();
        for function in &module.functions {
            let name = spec::base_name(&function.name);
            if name.contains(" for ") {
                let matched = impl_methods_by_name.get(name).copied().or_else(|| {
                    impl_methods
                        .get(&(
                            function.module_name.as_str(),
                            function.span.line,
                            function.span.column,
                        ))
                        .copied()
                });
                if let Some((decl, trait_method)) = matched {
                    decls.entry(name.to_string()).or_insert(decl);
                    if let Some(trait_method) = trait_method {
                        implemented.insert(name.to_string(), trait_method);
                    }
                }
            }
        }
        // Each local function with a contract gets a declaration of its
        // own: the enclosing one's, with the local function's clauses.
        let mut local_decls = BTreeMap::new();
        let mut seen_decls = BTreeSet::new();
        for decl in decls.values() {
            let at = std::ptr::from_ref(*decl) as usize;
            let Some(module_name) = decl_modules_by_ptr.get(&at).copied() else {
                continue;
            };
            if !seen_decls.insert(at) {
                continue;
            }
            let mut found = Vec::new();
            closures::local_defs(&decl.body, &mut found);
            for (span, name, contracts) in found {
                let mut local = (*decl).clone();
                local.name = name.to_string();
                local.body = Vec::new();
                local.contracts = contracts.to_vec();
                local_decls.insert(
                    (module_name.to_string(), span.line, span.column),
                    (module_name, Box::new(local)),
                );
            }
        }
        for (module_name, local) in local_decls.values() {
            decl_modules_by_ptr.insert(std::ptr::from_ref(local.as_ref()) as usize, *module_name);
        }
        let local_decls = local_decls
            .into_iter()
            .map(|(key, (_, local))| (key, local))
            .collect();
        let constants = spec::scalar_constants(program, module, decls.values().copied());
        let mut cx = Self {
            constants,
            frozen: module
                .constants
                .iter()
                .filter_map(|constant| Some((constant.key.as_str(), constant.frozen.as_ref()?)))
                .collect(),
            local_decls,
            functions: module
                .functions
                .iter()
                .map(|function| (function.name.as_str(), function))
                .collect(),
            classes: module
                .classes
                .iter()
                .map(|class| (class.name.as_str(), class))
                .collect(),
            enums: module
                .enums
                .iter()
                .map(|item| (item.name.as_str(), item))
                .collect(),
            decls,
            extern_decls,
            spec_defs,
            decl_modules_by_ptr,
            spec_return_by_ptr,
            spec_params_by_ptr,
            class_invariants,
            module_paths,
            module_aliases,
            trait_methods,
            implemented,
            impl_owners,
            callable_contracts,
            field_contracts,
            frames: std::cell::OnceCell::new(),
            guards: guard::Guards::default(),
            field_invariants: private::FieldInvariants::default(),
        };
        cx.guards = cx.find_guards(program, module);
        let top_level = module.top_level.as_ref();
        let (field_invariants, charged) = cx.find_field_invariants(
            &cx.functions_with_top_level(module),
            &program.module_name,
            top_level.map(|function| function.name.as_str()),
        );
        cx.field_invariants = field_invariants;
        cx.guards.charged.extend(charged);
        cx
    }

    /// Finds the trait implementation methods of classes with invariants
    /// that every caller is proved to reach with the invariant holding.
    fn find_guards(&self, program: &Program, module: &'a MirModule) -> guard::Guards {
        let candidates: BTreeSet<&str> = module
            .functions
            .iter()
            .filter(|function| {
                matches!(
                    function.receiver,
                    Some(
                        crate::mir::MirReceiverKind::Borrow
                            | crate::mir::MirReceiverKind::BorrowMut
                    )
                )
            })
            .map(|function| function.name.as_str())
            .filter(|name| {
                guard::impl_method_parts(name).is_some_and(|(_, class)| {
                    self.class_invariant(class)
                        .is_some_and(|(_, clauses)| !clauses.is_empty())
                })
            })
            .collect();
        // Most programs have none, and then nothing is read.
        if candidates.is_empty() {
            return guard::Guards::default();
        }
        let top_level = module.top_level.as_ref();
        guard::guards(
            &self.functions_with_top_level(module),
            &candidates,
            &program.module_name,
            top_level.map(|function| function.name.as_str()),
            |function| self.owner_module(function),
        )
    }

    /// The functions by name, with the module-level code as one of them.
    fn functions_with_top_level(
        &self,
        module: &'a MirModule,
    ) -> BTreeMap<&'a str, &'a MirFunction> {
        let mut functions = self.functions.clone();
        let top_level = module.top_level.as_ref();
        functions.extend(top_level.map(|function| (function.name.as_str(), function)));
        functions
    }

    /// The classes whose objects in fields of its receiver the private
    /// method `name` assumes to hold their invariants.
    pub(crate) fn field_invariants(&self, name: &str) -> Option<&BTreeSet<String>> {
        self.field_invariants.get(name)
    }

    pub(crate) fn impl_owner(&self, name: &str) -> Option<&'a str> {
        self.impl_owners.get(spec::base_name(name)).copied()
    }

    pub(crate) fn owner_module<'b>(&self, function: &'b MirFunction) -> &'b str
    where
        'a: 'b,
    {
        self.impl_owner(&function.name)
            .unwrap_or(function.module_name.as_str())
    }

    /// The class whose invariant the trait implementation method `name`
    /// assumes on entry, because every call is proved to establish it.
    pub(crate) fn impl_guard(&self, name: &str) -> Option<&str> {
        let (_, class) = guard::impl_method_parts(self.guards.guarded.get(name)?)?;
        Some(class)
    }

    /// Whether a trait implementation method of `class` assumes the class
    /// invariant, so a trait object made from a `class` value must hold it.
    pub(crate) fn guards_class(&self, class: &str) -> bool {
        let invariant = |class: &str| {
            self.class_invariant(class)
                .map(|(_, clauses)| clauses.as_ptr())
        };
        let wanted = invariant(class);
        wanted.is_some()
            && self
                .guards
                .guarded
                .iter()
                .any(|name| self.impl_guard(name).and_then(invariant) == wanted)
    }

    /// The guarded method of another module that `function` reaches in a
    /// way that proves nothing about its receiver.
    pub(crate) fn charged(&self, function: &str) -> Option<&str> {
        self.guards.charged.get(function).map(String::as_str)
    }

    /// The field paths of its `mut` parameter `param` that `function` may
    /// write, or `None` when it may write any part.
    pub(crate) fn written(&self, function: &str, param: &str) -> Option<&BTreeSet<String>> {
        self.frames
            .get_or_init(|| frame::frames(&self.functions))
            .get(function)?
            .get(param)?
            .as_ref()
    }

    /// The callable alias with a contract that field `field` of class
    /// `class` is declared as.
    pub(crate) fn field_contract(&self, class: &str, field: &str) -> Option<String> {
        let normalized = class.replace("::", ".");
        if let Some(found) = self
            .field_contracts
            .get(&(normalized, field.to_string()))
            .cloned()
        {
            return Some(found);
        }
        let class = class.rsplit("::").next().unwrap_or(class);
        self.field_contracts
            .get(&(class.to_string(), field.to_string()))
            .cloned()
    }

    /// The callable alias with a contract that function `name` is declared
    /// to return.
    pub(crate) fn return_contract(&self, name: &str) -> Option<String> {
        self.decl(name)
            .and_then(|decl| self.callable_contract(&decl.return_type))
            .map(|(alias, _)| alias)
    }

    /// The declaration of trait method `method` of `trait_name`.
    pub(crate) fn trait_method(&self, trait_name: &str, method: &str) -> Option<&'a FunctionDecl> {
        let normalized = trait_name.replace("::", ".");
        if let Some(decl) = self.trait_methods.get(&format!("{normalized}.{method}")) {
            return Some(*decl);
        }
        let short = trait_name.rsplit("::").next().unwrap_or(trait_name);
        self.trait_methods
            .get(&format!("{short}.{method}"))
            .copied()
    }

    /// The trait method the implementation method `name` implements.
    pub(crate) fn implemented(&self, name: &str) -> Option<&'a FunctionDecl> {
        self.implemented.get(spec::base_name(name)).copied()
    }

    pub(crate) fn function(&self, name: &str) -> Option<&'a MirFunction> {
        self.functions.get(name).copied()
    }

    /// The declaration whose contract a call of MIR function `name` uses.
    pub(crate) fn decl(&self, name: &str) -> Option<&'a FunctionDecl> {
        self.decls.get(spec::base_name(name)).copied()
    }

    /// The generator function whose body MIR function `name` holds: its
    /// MIR name and its declaration. The checker gives the body function
    /// the generator's own span, which no function a program declares
    /// under such a name can share.
    pub(crate) fn generator_of_body(&self, name: &str) -> Option<(String, &'a FunctionDecl)> {
        let name = spec::base_name(name);
        let at = name.rfind("::").map_or(0, |at| at + 2);
        let generator = name[at..].strip_prefix(crate::diag::GENERATOR_BODY_PREFIX)?;
        let generator = format!("{}{generator}", &name[..at]);
        let decl = self.decl(&generator)?;
        (self.decl(name)?.span == decl.span).then_some((generator, decl))
    }

    /// The declaration whose `requires` hold on entry to MIR function
    /// `name`: its own, or the generator function's for a generator's body.
    /// Each call of the generator proves them, and the body runs later on
    /// the same argument values: a generator takes no `mut` parameter, its
    /// closure owns the others, and no clause can read shared state.
    pub(crate) fn entry_decl(&self, name: &str) -> Option<&'a FunctionDecl> {
        match self.generator_of_body(name) {
            Some((_, decl)) => Some(decl),
            None => self.decl(name),
        }
    }

    /// The contract declaration of an `extern` function by its qualified Aura
    /// declaration identity `(module_name, name)`.
    pub(crate) fn extern_decl(&self, module_name: &str, name: &str) -> Option<&'a FunctionDecl> {
        self.extern_decls
            .get(&(module_name.to_string(), name.to_string()))
            .copied()
    }

    /// The module where `decl` was written, when recorded.
    /// The contract of the local function whose body is MIR function
    /// `name`, when it states one.
    pub(crate) fn local_decl(&self, name: &str) -> Option<&FunctionDecl> {
        let function = self.function(name)?;
        let (_, position) = spec::base_name(name).rsplit_once("::__lambda_")?;
        let (line, column) = position.split_once('_')?;
        let key = (
            function.module_name.clone(),
            line.parse().ok()?,
            column.parse().ok()?,
        );
        self.local_decls.get(&key).map(Box::as_ref)
    }

    pub(crate) fn decl_module(&self, decl: &FunctionDecl) -> Option<&'a str> {
        self.decl_modules_by_ptr
            .get(&(std::ptr::from_ref(decl) as usize))
            .copied()
    }

    /// The return type of `spec`, when `spec` is a `spec def`.
    pub(crate) fn spec_return_type(&self, spec: &FunctionDecl) -> Option<&'a Type> {
        self.spec_return_by_ptr
            .get(&(std::ptr::from_ref(spec) as usize))
            .copied()
    }

    /// The parameter types of `spec`, when it is a module-level `spec def`.
    pub(crate) fn spec_param_types(&self, spec: &FunctionDecl) -> Option<&'a [Type]> {
        self.spec_params_by_ptr
            .get(&(std::ptr::from_ref(spec) as usize))
            .copied()
    }

    /// Resolves `dotted` as an imported module path inside `current_module`.
    pub(crate) fn resolve_module_path(&self, current_module: &str, dotted: &str) -> Option<String> {
        if let Some(path) = self
            .module_aliases
            .get(&(current_module.to_string(), dotted.to_string()))
        {
            return Some(path.clone());
        }
        if let Some((head, tail)) = dotted.split_once('.') {
            if let Some(prefix) = self
                .module_aliases
                .get(&(current_module.to_string(), head.to_string()))
            {
                let candidate = format!("{prefix}.{tail}");
                if self.module_paths.contains(&candidate) {
                    return Some(candidate);
                }
            }
        }
        if self.module_paths.contains(dotted) {
            Some(dotted.to_string())
        } else {
            None
        }
    }

    /// The alias and its contract, when `ty` names a callable alias that
    /// states one.
    pub(crate) fn callable_contract(
        &self,
        ty: &crate::ast::TypeRef,
    ) -> Option<(String, &'a crate::sema::FunctionInfo)> {
        let crate::ast::TypeRefKind::Named { name, args } = &ty.kind else {
            return None;
        };
        if !args.is_empty() {
            return None;
        }
        self.callable_contracts
            .get(name)
            .map(|info| (name.clone(), *info))
    }

    /// The contract of the callable alias `name`.
    pub(crate) fn alias_contract(&self, name: &str) -> Option<&'a crate::sema::FunctionInfo> {
        self.callable_contracts.get(name).copied()
    }

    pub(crate) fn has_erased_contracts(&self) -> bool {
        !self.callable_contracts.is_empty() || !self.class_invariants.is_empty()
    }

    pub(crate) fn spec_def(&self, name: &str) -> Option<&'a FunctionDecl> {
        self.spec_defs.get(spec::base_name(name)).copied()
    }

    pub(crate) fn spec_def_in(&self, module_name: &str, name: &str) -> Option<&'a FunctionDecl> {
        let base = spec::base_name(name);
        self.spec_defs
            .get(&format!("{module_name}::{base}"))
            .copied()
            .or_else(|| self.spec_defs.get(base).copied())
    }

    /// The value of the scalar constant `name` in `module_name`.
    fn constant(&self, module_name: &str, name: &str) -> Option<&exec::Val> {
        self.constants
            .get(&(module_name.to_string(), name.to_string()))
    }

    pub(crate) fn class_invariant(&self, class: &str) -> Option<(&'a str, &[ContractClause])> {
        let normalized = class.replace("::", ".");
        self.class_invariants
            .get(&normalized)
            .or_else(|| self.class_invariants.get(class))
            .map(|(module_name, clauses)| (*module_name, clauses.as_slice()))
    }

    /// Each field of class `name` and its type for `args`.
    pub(crate) fn class_fields(&self, name: &str, args: &[Type]) -> Option<Vec<(String, Type)>> {
        let class = self.classes.get(name)?;
        if class.type_params.len() != args.len() {
            return None;
        }
        let substitutions: BTreeMap<&str, &Type> = class
            .type_params
            .iter()
            .map(String::as_str)
            .zip(args)
            .collect();
        Some(
            class
                .fields
                .iter()
                .map(|field| (field.name.clone(), substitute(&field.ty, &substitutions)))
                .collect(),
        )
    }

    /// Each variant of enum `name` and its payload types for `args`.
    pub(crate) fn enum_variants(
        &self,
        name: &str,
        args: &[Type],
    ) -> Option<Vec<(String, Vec<Type>)>> {
        let item = self.enums.get(name)?;
        if item.type_params.len() != args.len() {
            return None;
        }
        let substitutions: BTreeMap<&str, &Type> = item
            .type_params
            .iter()
            .map(String::as_str)
            .zip(args)
            .collect();
        Some(
            item.variants
                .iter()
                .map(|variant| {
                    (
                        variant.name.clone(),
                        variant
                            .payloads
                            .iter()
                            .map(|ty| substitute(ty, &substitutions))
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    /// The names of the variants of enum `name`, in order.
    pub(crate) fn variant_names(&self, name: &str) -> Vec<String> {
        self.enums
            .get(name)
            .map(|item| {
                item.variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn variant_index(&self, name: &str, variant: &str) -> Option<usize> {
        // The builtin `Lookup` a checked list read returns.
        if name == LOOKUP && !self.enums.contains_key(name) {
            return ["Found", "Missing"]
                .iter()
                .position(|candidate| *candidate == variant);
        }
        self.enums
            .get(name)?
            .variants
            .iter()
            .position(|candidate| candidate.name == variant)
    }

    /// The type of field or tuple position `segment` of a value of `ty`.
    pub(crate) fn project_type(&self, ty: &Type, segment: &str) -> Option<Type> {
        match ty {
            Type::Union(union) => union
                .members
                .get(exec::union_payload_index(segment)?)
                .cloned(),
            Type::Tuple(items) => items.get(segment.parse::<usize>().ok()?).cloned(),
            Type::Named(name, args) if crate::mir::enum_payload_projection(segment).is_some() => {
                let (variant, index) = crate::mir::enum_payload_projection(segment)?;
                self.enum_variants(name, args)?
                    .into_iter()
                    .find(|(candidate, _)| candidate == variant)?
                    .1
                    .into_iter()
                    .nth(index)
            }
            Type::Named(name, args) => self
                .class_fields(name, args)?
                .into_iter()
                .find(|(field, _)| field == segment)
                .map(|(_, ty)| ty),
            _ => None,
        }
    }
}

fn substitute(ty: &Type, substitutions: &BTreeMap<&str, &Type>) -> Type {
    match ty {
        Type::TypeParam(name) => substitutions
            .get(name.as_str())
            .map(|ty| (*ty).clone())
            .unwrap_or_else(|| ty.clone()),
        Type::Named(name, args) => Type::Named(
            name.clone(),
            args.iter()
                .map(|arg| substitute(arg, substitutions))
                .collect(),
        ),
        Type::Tuple(items) => Type::Tuple(
            items
                .iter()
                .map(|item| substitute(item, substitutions))
                .collect(),
        ),
        _ => ty.clone(),
    }
}

/// Prefix of the function that builds the frame of a generator the checker
/// also spells as a state machine, and of the frame's class.
const GENERATOR_FRAME_NEW_PREFIX: &str = "__aura_frame_new_";
const GENERATOR_FRAME_CLASS_PREFIX: &str = "__aura_frame_";

/// Whether `function` is the checker's state-machine copy of a generator:
/// the function that builds its frame, or the frame's method. The copy
/// repeats the statements of the generator's body, which is verified as
/// written, and its checks would read the frame's fields with no memory of
/// the statements that ran before the last `yield`.
fn generator_frame_function(function: &MirFunction) -> bool {
    function.span.column >= crate::diag::GENERATED_COLUMN_STRIDE
        && (function.name.starts_with(GENERATOR_FRAME_NEW_PREFIX)
            || (function.name.starts_with(GENERATOR_FRAME_CLASS_PREFIX)
                && function.name.contains('.')))
}

/// Whether `function` is one the report covers: a function of the entry
/// module that is not a `spec def`.
/// The time limit of each query a spec-quality lint asks, in milliseconds.
/// A lint is only raised on a proof, so a query that runs out says nothing.
const LINT_TIMEOUT_MS: u64 = 2_000;

/// Whether MIR function `name` is the hidden function of an `example`.
fn is_example_function(name: &str) -> bool {
    crate::ast::example_owner(&crate::mir::public_function_name(name)).is_some()
}

fn verified_function(program: &Program, cx: &VerifyContext<'_>, function: &MirFunction) -> bool {
    if cx.owner_module(function) != program.module_name {
        return false;
    }
    if function.name.contains("::__default_") || generator_frame_function(function) {
        return false;
    }
    // A host function's forwarding body has nothing to prove: its contract
    // is trusted, and checked where the runtime returns (ADR-0238).
    if is_host_forwarder(cx, function) {
        return false;
    }
    // A class's invariant check runs where the invariant must hold, and
    // each of its callers proves it there.
    if spec::base_name(&function.name)
        .ends_with(&format!(".{}", crate::ast::CLASS_INVARIANT_METHOD))
    {
        return false;
    }
    !cx.decl(&function.name).is_some_and(|decl| decl.spec)
}

/// Whether `function` belongs to another source module of the program and a
/// build may leave out its proved checks. Its proof stands on the same
/// ground as the entry module's: its own `requires`, which still run, and
/// class invariants, whose every erased obligation the build also asks about.
///
/// The library's own modules keep their checks, so a build does not prove
/// them again for each program. So does a trusted body, which nothing proves.
fn imported_function_with_sites(
    program: &Program,
    cx: &VerifyContext<'_>,
    function: &MirFunction,
) -> bool {
    let owner = cx.owner_module(function);
    if owner == program.module_name
        || crate::builtin_modules::is_builtin_root_module(owner)
        || crate::builtin_modules::is_builtin_root_module(&function.module_name)
    {
        return false;
    }
    if function.name.contains("::__default_")
        || generator_frame_function(function)
        || spec::base_name(&function.name)
            .ends_with(&format!(".{}", crate::ast::CLASS_INVARIANT_METHOD))
        || cx.decl(&function.name).is_some_and(|decl| decl.spec)
    {
        return false;
    }
    // A lambda in a trusted function shares its trust.
    let written_in = function
        .name
        .split_once("::__lambda_")
        .or_else(|| function.name.split_once("::__bound_"))
        .map_or(function.name.as_str(), |(outer, _)| outer);
    ![function.name.as_str(), written_in].iter().any(|name| {
        cx.entry_decl(name)
            .and_then(|decl| decl.proof.as_ref())
            .is_some_and(crate::ast::ProofMarker::is_trusted)
    })
}

/// Whether `function` is the body lowering gives a function the runtime
/// provides, which only forwards its arguments to the runtime.
pub(crate) fn is_host_forwarder(cx: &VerifyContext<'_>, function: &MirFunction) -> bool {
    crate::builtin_modules::is_builtin_root_module(&function.module_name)
        && cx
            .decl(&function.name)
            .is_some_and(|decl| decl.body.is_empty())
}

/// Default-argument thunks in the entry module and imported `lemma def`
/// bodies are also checked so an ill-defined default or an unproved imported
/// lemma cannot go unnoticed.
fn auxiliary_verified_function(
    program: &Program,
    cx: &VerifyContext<'_>,
    function: &MirFunction,
) -> bool {
    if let Some((owner, _)) = function.name.split_once("::__default_") {
        let owner_module = cx
            .impl_owner(owner)
            .unwrap_or(function.module_name.as_str());
        return owner_module == program.module_name
            && !cx.decl(owner).is_some_and(|decl| decl.spec);
    }
    if cx.owner_module(function) == program.module_name {
        return false;
    }
    cx.decl(&function.name).is_some_and(|decl| decl.lemma)
}

pub(crate) fn assembly_boundary(span: Span) -> Diagnostic {
    Diagnostic::coded_at(
        "AU4035",
        span,
        "the verifier cannot reason through assembly",
    )
}

/// A builtin module can supply target-specific assembly routines alongside
/// portable functions. Importing the portable part must still allow proofs.
fn reached_assembly(program: &Program, module: &MirModule) -> Option<Diagnostic> {
    let assembly: BTreeMap<_, _> = module
        .functions
        .iter()
        .chain(&module.top_level)
        .filter_map(|function| {
            let span = function
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .find_map(|instruction| match instruction {
                    crate::mir::Instruction::InlineAsm { span, .. } => Some(*span),
                    _ => None,
                })?;
            Some((function.name.as_str(), span))
        })
        .collect();
    if assembly.is_empty() {
        return None;
    }
    let (functions, callees) = crate::mir::recursion::call_graph(module);
    let mut pending: Vec<_> = functions
        .iter()
        .enumerate()
        .filter(|(_, function)| function.module_name == program.module_name)
        .collect();
    let mut visited = vec![false; callees.len()];
    while let Some((index, root)) = pending.pop() {
        if std::mem::replace(&mut visited[index], true) {
            continue;
        }
        if let Some((function, span)) = functions.get(index).and_then(|function| {
            assembly
                .get(function.name.as_str())
                .map(|span| (*function, span))
        }) {
            if function.module_name == program.module_name {
                return Some(assembly_boundary(*span));
            }
            return Some(assembly_boundary(root.span).with_note(format!(
                "`{}` reaches assembly in `{}`",
                root.name, function.name
            )));
        }
        pending.extend(callees[index].iter().map(|&callee| (callee, root)));
    }
    None
}

/// Verifies every function of `program` whose MIR is `module`.
pub fn verify_module(
    program: &Program,
    module: &MirModule,
    options: &Options,
) -> std::result::Result<Report, Diagnostic> {
    // Assembly can change memory that an Aura contract describes. An imported
    // routine can affect a caller even when a function filter hides its body.
    if let Some(span) = program.module.asm_span {
        return Err(assembly_boundary(span));
    }
    if !module.foreign_link.module_asm.is_empty() {
        return Err(assembly_boundary(Span::new(1, 1)));
    }
    if let Some(diagnostic) = reached_assembly(program, module) {
        return Err(diagnostic);
    }
    let command = match smt::SolverCommand::find(options.solver.as_deref()) {
        Ok(command) => Some(command),
        Err(_) if options.engine_without_solver && options.engine != EngineMode::Off => None,
        Err(message) => return Err(Diagnostic::coded("AU5103", message)),
    };
    let cx = VerifyContext::new(program, module);
    let version = command
        .as_ref()
        .map_or_else(|| NO_SOLVER.to_string(), smt::SolverCommand::version);
    let second = match (options.cross_check, &command) {
        (true, Some(command)) => Some(
            command
                .second(options.cross_solver.as_deref())
                .map_err(|message| Diagnostic::coded("AU5103", message))?,
        ),
        _ => None,
    };
    let mut report = Report {
        solver: match &command {
            Some(command) => format!("{} ({version})", command.program.display()),
            None => NO_SOLVER.to_string(),
        },
        solver_missing: command.is_none(),
        spec_lints: options.spec_lints,
        ..Report::default()
    };
    // The functions the lints that ask the solver look at, with the names
    // the report shows for them.
    let mut lint_targets: Vec<(&MirFunction, String)> = Vec::new();
    let mut merged: BTreeMap<(String, (usize, usize), ObligationKind, String), ObligationReport> =
        BTreeMap::new();
    let mut proved_sites = BTreeSet::new();
    let mut disputed_keys = BTreeSet::new();
    let mut engine_disputed_keys = BTreeSet::new();
    let proof_cache = options
        .cache_dir
        .as_deref()
        .and_then(cache::ProofCache::open);
    let mut erased_open = options.prove_sites && options.function_filter.is_some();
    // The solver starts at the first function the cache cannot answer.
    let mut solver: Option<smt::Solver> = None;
    let mut rough_solver: Option<smt::Solver> = None;
    let mut sample_solver: Option<smt::Solver> = None;
    let mut second_solver: Option<smt::Solver> = None;
    let mut stability_solvers: stability::Slots = Default::default();
    let mut unstable_keys: BTreeMap<_, BTreeSet<&'static str>> = BTreeMap::new();
    let trace = options.trace;
    let notices = options.notices.then(notices::Notices::start);
    let raw_effects = raw_memory::affected_functions(module);
    // The module body is verified like a function. A build that removes
    // proved checks runs it only for erased contract obligations.
    let at_calls = closures::checked_at_calls(program, &cx, module);
    let top_level_name = module.top_level.as_ref().map(|f| f.name.as_str());
    let mut function_spans: BTreeMap<String, Span> = BTreeMap::new();
    let mut markers: BTreeMap<String, crate::ast::ProofMarker> = BTreeMap::new();
    for function in module.functions.iter().chain(module.top_level.iter()) {
        let is_top_level = top_level_name == Some(function.name.as_str());
        let is_primary =
            (!is_top_level || !options.prove_sites) && verified_function(program, &cx, function);
        let is_auxiliary =
            !is_primary && !is_top_level && auxiliary_verified_function(program, &cx, function);
        // A build leaves out proved checks in every module of the program,
        // not only in the entry module.
        let is_imported = !is_primary
            && !is_auxiliary
            && !is_top_level
            && options.prove_sites
            && imported_function_with_sites(program, &cx, function);
        // When removing proved checks, also check erased obligations of the
        // module body and imported functions so an unverified caller cannot
        // violate an erased callable contract or class invariant.
        let is_erased_only = !is_primary
            && !is_auxiliary
            && !is_imported
            && options.prove_sites
            && (is_top_level
                || (cx.owner_module(function) != program.module_name
                    && !generator_frame_function(function)
                    && !spec::base_name(&function.name)
                        .ends_with(&format!(".{}", crate::ast::CLASS_INVARIANT_METHOD))
                    && !cx.decl(&function.name).is_some_and(|decl| decl.spec)));
        if !is_primary && !is_auxiliary && !is_imported && !is_erased_only {
            continue;
        }
        // A closure checked where it is called is run on its own only for
        // a build, which asks which of its checks hold for any capture.
        let at_calls = at_calls.contains(function.name.as_str());
        if at_calls && !options.prove_sites {
            continue;
        }
        if let Some(filter) = &options.function_filter {
            if !function.name.contains(filter.as_str()) {
                continue;
            }
        }
        // A check in a generator's body is reported under the generator,
        // and one in a copy made for a generator argument under the
        // function that was copied, at the place it was written.
        let (public, is_copy) = match cx.generator_of_body(&function.name) {
            Some((generator, _)) => (generator, false),
            None => workflow::reported_name(&function.name),
        };
        let reported_span = |span: Span| if is_copy { span.written() } else { span };
        // A lambda written in a trusted function, including one a generator
        // expression there becomes, shares the function's trust.
        let marker = cx
            .entry_decl(&function.name)
            .and_then(|decl| decl.proof.as_ref())
            .or_else(|| {
                let (outer, _) = function
                    .name
                    .split_once("::__lambda_")
                    .or_else(|| function.name.split_once("::__bound_"))?;
                cx.entry_decl(outer)
                    .and_then(|decl| decl.proof.as_ref())
                    .filter(|marker| marker.is_trusted())
            });
        if is_primary && !is_copy {
            report.functions += usize::from(!is_example_function(&function.name));
            function_spans
                .entry(public.clone())
                .or_insert(function.span);
            if let Some(marker) = marker {
                markers
                    .entry(public.clone())
                    .or_insert_with(|| marker.clone());
            }
            if options.spec_lints != SpecLints::Off && !is_example_function(&function.name) {
                if let Some(decl) = cx.entry_decl(&function.name) {
                    let inherits = lints::inherits_contract(&cx, &function.name);
                    report
                        .lints
                        .extend(lints::declaration_lints(decl, &public, inherits));
                    lint_targets.push((function, public.clone()));
                }
            }
        }
        // A trusted body is not proved: callers rely on its contract, which
        // stays a run-time check. A build that removes proved checks still
        // needs to know whether the body holds a check that no run makes.
        if is_primary && marker.is_some_and(crate::ast::ProofMarker::is_trusted) {
            if options.prove_sites {
                erased_open |= trusted_body_erases(&cx, function, &raw_effects);
            }
            continue;
        }
        let module_order = if function.module_name == program.module_name {
            String::new()
        } else {
            function.module_name.clone()
        };
        if let Some(notices) = &notices {
            notices.working_on(&public, function);
        }
        let mut exec = exec::Exec::new(&cx, function);
        exec.prove_sites = options.prove_sites && !is_erased_only;
        if raw_effects.contains(function.name.as_str()) {
            exec.unsupported = Some("raw memory effects may change an aliased Aura value".into());
        } else {
            let entry = exec.entry_state();
            exec.prove_weakened_requires(&entry);
            let before = exec.facts.len();
            exec.assume_entry_requires(&entry);
            exec.assume_entry_invariant(&entry);
            exec.assume_entry_parameters(&entry);
            if exec.facts.len() > before {
                exec.oblige(
                    ObligationKind::Satisfiable,
                    function.span,
                    format!("the contract `{public}` assumes on entry"),
                    "true",
                    exec::Goal::CanHold,
                );
            }
            if let Some(target) = cx.charged(&function.name) {
                let erasing = exec.erasing;
                exec.erasing = true;
                exec.oblige(
                    ObligationKind::ClassInvariant,
                    function.span,
                    format!(
                        "class invariant holds wherever `{public}` may call `{}`, which assumes it",
                        crate::mir::public_function_name(target)
                    ),
                    &entry.pc,
                    exec::Goal::Unsupported(
                        "a call on a union, through a function value, or on a value of a type parameter does not prove the receiver's class invariant".into(),
                    ),
                );
                exec.erasing = erasing;
            }
            // `aura spec` checks the contract, not the body. An example's
            // body is the example itself.
            if !options.spec_only || is_example_function(&function.name) {
                exec.run(entry);
            }
        }
        // A build at level `contracts` stops only on a written check, so
        // the implicit ones are not solved.
        if options.written_only {
            exec.obligations.retain(exec::Obligation::is_written);
            if exec.unsupported.is_some() || exec.obligations.is_empty() {
                continue;
            }
        }
        if let Some(reason) = exec.unsupported.clone() {
            if cx.has_erased_contracts()
                || (!is_primary && cx.decl(&function.name).is_some_and(|decl| decl.lemma))
            {
                erased_open = true;
            }
            if is_erased_only {
                continue;
            }
            let key = (
                module_order,
                (function.span.line, function.span.column),
                ObligationKind::Body,
                "function body".to_string(),
            );
            merged.insert(
                key,
                ObligationReport {
                    kind: ObligationKind::Body,
                    function: public.clone(),
                    span: function.span,
                    message: "the function body".to_string(),
                    status: Status::Unsupported(reason),
                    fix: Fix::NotModeled,
                    id: String::new(),
                    library: false,
                },
            );
            continue;
        }
        if is_erased_only && !exec.obligations.iter().any(|ob| ob.erased) {
            continue;
        }
        // A build reads only which sites are proved and whether an erased
        // check is open, so the other checks are not solved for it.
        if options.sites_only {
            exec.obligations
                .retain(|obligation| obligation.site.is_some() || obligation.erased);
            if exec.obligations.is_empty() {
                continue;
            }
        }
        let cache = proof_cache
            .as_ref()
            .map(|proof_cache| (proof_cache, cache_key(&version, options, &exec)));
        let mut engine_disputed = vec![false; exec.obligations.len()];
        let mut statuses = match cache
            .as_ref()
            .and_then(|(proof_cache, key)| proof_cache.read(key, exec.obligations.len()))
        {
            Some(statuses) => {
                if is_primary && !is_copy {
                    report.cached += 1;
                }
                statuses
            }
            None => {
                let start = || match &command {
                    Some(command) => smt::Solver::start(command, options.timeout_ms),
                    None => Err(NO_SOLVER.to_string()),
                };
                let rough_start = || match &command {
                    Some(command) => {
                        smt::Solver::start(command, options.timeout_ms.min(ROUGH_TIMEOUT_MS))
                    }
                    None => Err(NO_SOLVER.to_string()),
                };
                let sample_start = || match &command {
                    Some(command) => {
                        smt::Solver::start(command, options.timeout_ms.min(SAMPLE_TIMEOUT_MS))
                    }
                    None => Err(NO_SOLVER.to_string()),
                };
                let main_lane = match command {
                    Some(_) => Lane::new(&mut solver, &start),
                    None => Lane::absent(&mut solver, &start),
                };
                let floats = !exec.rounded.is_empty() && command.is_some();
                let rough = floats.then(|| Lane::new(&mut rough_solver, &rough_start));
                // Samples look for a counterexample, which a build does not
                // report.
                let sample = (floats && !options.sites_only)
                    .then(|| Lane::new(&mut sample_solver, &sample_start));
                // An erased check left open keeps every check of the
                // program, so a build with a short limit gives it the
                // usual one.
                let erased_only = options.sites_only && options.timeout_ms <= QUICK_TIMEOUT_MS;
                let full_ms = if erased_only {
                    Options::default().timeout_ms
                } else {
                    options.timeout_ms
                };
                let full_start = |limit_ms: u64| match &command {
                    Some(command) => smt::Solver::start(command, limit_ms),
                    None => Err(NO_SOLVER.to_string()),
                };
                // Only Z3 takes a new limit between queries.
                let retry = (command
                    .as_ref()
                    .is_some_and(|command| command.kind == smt::SolverKind::Z3)
                    && full_ms > QUICK_TIMEOUT_MS)
                    .then_some(Retry {
                        quick_ms: options.timeout_ms.min(QUICK_TIMEOUT_MS),
                        full_ms,
                        erased_only,
                        // A limit above the usual one asks for the time.
                        undecided_limit: (full_ms <= Options::default().timeout_ms)
                            .then_some(UNDECIDED_LIMIT),
                        start: &full_start,
                    });
                let solved = solve(
                    main_lane,
                    rough,
                    sample,
                    retry.as_ref(),
                    &exec,
                    trace,
                    options.engine,
                    if options.sites_only {
                        Effort::Sites {
                            undecided_limit: options.undecided_limit,
                        }
                    } else {
                        Effort::Every
                    },
                )
                .map_err(|message| Diagnostic::coded("AU5103", message))?;
                report.engine_proved += solved.engine_proved;
                engine_disputed = solved.engine_disputed;
                let statuses = solved.statuses;
                // An answer the solver gave up on depends on the machine's
                // speed, so it is solved again next time.
                if let Some((proof_cache, key)) = &cache {
                    if (options.cache_undecided && command.is_some())
                        || !statuses.contains(&Status::Unknown)
                    {
                        proof_cache.write(key, &statuses);
                    }
                }
                statuses
            }
        };
        // The cache holds the first solver's answers, so a cross-check
        // asks the second one each time.
        let disputed = match &second {
            Some(second) => {
                let start = || smt::Solver::start(second, options.timeout_ms);
                let lane = Lane::new(&mut second_solver, &start);
                cross_check(lane, &exec, &mut statuses, trace)
                    .map_err(|message| Diagnostic::coded("AU5103", message))?
            }
            None => vec![false; statuses.len()],
        };
        // The stability report asks only Z3, whose seeds and resource
        // limit it varies, and only when this function's checks are
        // reported.
        let mut lost = vec![Vec::new(); statuses.len()];
        let stability_solver = command
            .as_ref()
            .filter(|command| command.kind == smt::SolverKind::Z3);
        if let (true, Some(command)) = (
            options.stability && is_primary && !is_erased_only && !at_calls,
            stability_solver,
        ) {
            lost = stability::stability(
                &mut stability_solvers,
                command,
                options.timeout_ms,
                &exec,
                &statuses,
                options.engine,
                trace,
            )
            .map_err(|message| Diagnostic::coded("AU5103", message))?;
        }
        let disputed: Vec<(bool, bool)> = disputed.into_iter().zip(engine_disputed).collect();
        // A site is proved only when every path that reaches it is.
        let mut sites: BTreeMap<(usize, usize), bool> = BTreeMap::new();
        for (((obligation, status), disputed), lost) in exec
            .obligations
            .iter()
            .zip(statuses)
            .zip(disputed)
            .zip(lost)
        {
            erased_open |= obligation.erased && status != Status::Proved;
            if is_erased_only {
                continue;
            }
            if let Some(site) = obligation.site {
                *sites.entry(site).or_insert(true) &= status == Status::Proved;
                continue;
            }
            if at_calls || (!is_primary && status == Status::Proved) {
                continue;
            }
            // A contract that can hold is not a check of the program, so
            // only one that cannot is reported.
            if obligation.kind == ObligationKind::Satisfiable && status == Status::Proved {
                continue;
            }
            let span = reported_span(obligation.span);
            let status = if is_copy {
                workflow::copy_status(status)
            } else {
                status
            };
            let key = (
                module_order.clone(),
                (span.line, span.column),
                obligation.kind,
                obligation.message.clone(),
            );
            let (by_second, by_engine) = disputed;
            if !lost.is_empty() {
                unstable_keys.entry(key.clone()).or_default().extend(lost);
            }
            if by_second {
                disputed_keys.insert(key.clone());
            }
            if by_engine {
                engine_disputed_keys.insert(key.clone());
            }
            match merged.get_mut(&key) {
                Some(existing) => {
                    if status.rank() > existing.status.rank() {
                        existing.fix = fix_for(&exec, obligation, &status);
                        existing.status = status;
                        existing.function = public.clone();
                    }
                }
                None => {
                    let fix = fix_for(&exec, obligation, &status);
                    merged.insert(
                        key,
                        ObligationReport {
                            kind: obligation.kind,
                            function: public.clone(),
                            span,
                            message: obligation.message.clone(),
                            status,
                            fix,
                            id: String::new(),
                            library: obligation.kind.is_written() && !obligation.is_written(),
                        },
                    );
                }
            }
        }
        if !is_erased_only {
            proved_sites.extend(
                sites
                    .into_iter()
                    .filter(|(_, proved)| *proved)
                    .map(|((block, position), _)| (function.name.clone(), block, position)),
            );
        }
    }
    // A check another path fails stays failed.
    for (index, (key, obligation)) in merged.iter().enumerate() {
        if obligation.status == Status::Proved {
            if let Some(variants) = unstable_keys.get(key) {
                report.unstable.push(Unstable {
                    obligation: index,
                    variants: stability::VARIANTS
                        .iter()
                        .filter(|variant| variants.contains(variant.name))
                        .map(|variant| variant.name.to_string())
                        .collect(),
                });
            }
        }
        if obligation.status != Status::Unknown {
            continue;
        }
        if engine_disputed_keys.contains(key) {
            report.disputes.push(Dispute {
                obligation: index,
                second: command.as_ref().map_or(String::new(), |command| {
                    command.program.display().to_string()
                }),
                engine: true,
            });
        } else if disputed_keys.contains(key) {
            report.disputes.push(Dispute {
                obligation: index,
                second: second
                    .as_ref()
                    .map_or(String::new(), |second| second.program.display().to_string()),
                engine: false,
            });
        }
    }
    report.obligations = merged.into_values().collect();
    // Count the checks of each function, kind and message in source order.
    let mut seen: BTreeMap<(String, ObligationKind, String), usize> = BTreeMap::new();
    for obligation in &mut report.obligations {
        let nth = seen
            .entry((
                obligation.function.clone(),
                obligation.kind,
                obligation.message.clone(),
            ))
            .or_insert(0);
        obligation.id = obligation_id(
            &obligation.function,
            obligation.kind,
            &obligation.message,
            *nth,
        );
        *nth += 1;
    }
    let verified: Vec<String> = markers
        .iter()
        .filter(|(_, marker)| !marker.is_trusted())
        .map(|(name, _)| name.clone())
        .collect();
    report.must_verify = workflow::must_verify(&verified, &function_spans, &report);
    report.function_reports = workflow::function_reports(&report, &function_spans, &markers);
    report.unchecked_modules = workflow::unchecked_modules(program, module);
    // The lints that ask the solver need one.
    if let (true, Some(command)) = (
        options.spec_lints != SpecLints::Off && options.solver_lints,
        &command,
    ) {
        let lint_ms = options.timeout_ms.min(LINT_TIMEOUT_MS);
        let start = || smt::Solver::start(command, lint_ms);
        let mut lint_solver: Option<smt::Solver> = None;
        // `until_open` stops at the first check that is not proved, for a
        // lint that needs every check proved.
        let mut ask = |exec: &exec::Exec<'_>,
                       until_open: bool|
         -> std::result::Result<Vec<Status>, Diagnostic> {
            let key = cache_key(&version, options, exec);
            let key = format!("lint-{key}{}", if until_open { "-open" } else { "" });
            if let Some(statuses) = proof_cache
                .as_ref()
                .and_then(|cache| cache.read(&key, exec.obligations.len()))
            {
                return Ok(statuses);
            }
            let lane = Lane::new(&mut lint_solver, &start);
            let solved = solve(
                lane,
                None,
                None,
                None,
                exec,
                trace,
                options.engine,
                if until_open {
                    Effort::UntilOpen
                } else {
                    Effort::Every
                },
            )
            .map_err(|message| Diagnostic::coded("AU5103", message))?;
            if let Some(cache) = &proof_cache {
                if !solved.statuses.contains(&Status::Unknown) {
                    cache.write(&key, &solved.statuses);
                }
            }
            Ok(solved.statuses)
        };
        for (function, public) in &lint_targets {
            if let Some(notices) = &notices {
                notices.working_on(public, function);
            }
            let Some(decl) = cx.entry_decl(&function.name) else {
                continue;
            };
            if raw_effects.contains(function.name.as_str()) {
                continue;
            }
            // Under a contract no call can meet, every `ensures` holds.
            let impossible = report.obligations.iter().any(|obligation| {
                &obligation.function == public
                    && obligation.kind == ObligationKind::Satisfiable
                    && matches!(obligation.status, Status::Failed { .. })
            });
            if !impossible && lints::lint_on(decl, LintKind::VacuousEnsures) {
                let mut exec = exec::Exec::new(&cx, function);
                let asked = exec.erased_body_ensures(decl);
                if !asked.is_empty() {
                    let statuses = ask(&exec, false)?;
                    report
                        .lints
                        .extend(lints::vacuous_lints(public, &asked, &statuses));
                }
            }
            let proved = report
                .function_reports
                .iter()
                .any(|f| &f.name == public && f.status == FunctionStatus::Proved);
            if options.spec_only || !proved {
                continue;
            }
            for clause in lints::requires_to_try(decl) {
                let mut exec = exec::Exec::new(&cx, function);
                exec.skipped_requires = Some((clause.span, clause.condition.span));
                let entry = exec.entry_state();
                exec.assume_entry_requires(&entry);
                exec.assume_entry_invariant(&entry);
                exec.assume_entry_parameters(&entry);
                exec.run(entry);
                if exec.unsupported.is_some() {
                    continue;
                }
                let statuses = ask(&exec, true)?;
                report.lints.extend(lints::unused_requires_lint(
                    public, clause, &exec, &statuses,
                ));
            }
        }
    }
    // A generator's body and a decorated function's wrapper can raise the
    // same lint at the same place.
    report.lints.sort_by(|a, b| {
        (a.span.line, a.span.column, a.kind).cmp(&(b.span.line, b.span.column, b.kind))
    });
    report
        .lints
        .dedup_by(|a, b| a.span == b.span && a.kind == b.kind);
    // A lemma or erased contract obligation that is not proved may have let the
    // verifier assume what no run checks, so no access counts as proved.
    if !erased_open {
        report.proved_sites = proved_sites;
    }
    Ok(report)
}

/// Whether the body of trusted function `function` holds an obligation
/// that a build which removes proved checks would also remove from the
/// program, such as a lemma's own checks. Nothing proves such a check in a
/// trusted body, so no access may count as proved.
fn trusted_body_erases<'a>(
    cx: &'a VerifyContext<'a>,
    function: &'a MirFunction,
    raw_effects: &BTreeSet<&str>,
) -> bool {
    if raw_effects.contains(function.name.as_str()) {
        return cx.has_erased_contracts();
    }
    let mut exec = exec::Exec::new(cx, function);
    let entry = exec.entry_state();
    exec.assume_entry_requires(&entry);
    exec.assume_entry_invariant(&entry);
    exec.assume_entry_parameters(&entry);
    exec.run(entry);
    if exec.unsupported.is_some() {
        return cx.has_erased_contracts();
    }
    exec.obligations.iter().any(|obligation| obligation.erased)
}

/// What a report names as its solver when none was found.
const NO_SOLVER: &str = "no solver found; built-in engine only";

/// The proof cache key of a function's queries: everything the solver
/// sees, the solver's version, and the time limit.
fn cache_key(version: &str, options: &Options, exec: &exec::Exec<'_>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut part = |text: &str| {
        hasher.update(text.len().to_le_bytes());
        hasher.update(text.as_bytes());
    };
    part("aura-verify-cache-5");
    part(&smt::RLIMIT_PER_MS.to_string());
    part(version);
    // A run that keeps undecided answers keeps them apart from one that
    // asks again.
    if options.cache_undecided {
        part("undecided-kept");
    }
    // The built-in engine can prove a check the solver gives up on, so
    // its answers are kept apart from the solver's own.
    part(match options.engine {
        EngineMode::Off => "engine-off",
        EngineMode::On | EngineMode::Check => "engine-1",
    });
    part(&options.timeout_ms.to_string());
    if options.sites_only {
        part(&format!("sites {:?}", options.undecided_limit));
    }
    for decl in &exec.decls {
        part(decl);
    }
    part("facts");
    for fact in &exec.facts {
        part(fact);
    }
    part("inputs");
    for (name, term) in &exec.inputs {
        part(name);
        part(term);
    }
    for obligation in &exec.obligations {
        part(&obligation.facts.to_string());
        part(&obligation.pc);
        match &obligation.goal {
            exec::Goal::Holds(goal) => part(goal),
            exec::Goal::Unsupported(reason) => {
                part("unsupported");
                part(reason);
            }
            exec::Goal::CanHold => part("can hold"),
        }
    }
    // A failed check's status names the unmodeled step it depends on.
    for (name, step) in &exec.unmodeled {
        let (what, span) = &exec.unmodeled_steps[*step];
        part(name);
        part(what);
        part(&span.line.to_string());
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The time limit of the first, weaker query of a check that reads a float
/// `/` or `sqrt` (see `verify_float.rs`).
const ROUGH_TIMEOUT_MS: u64 = 2_000;

/// The time limit of a check asked with each float input fixed to a
/// sampled value.
const SAMPLE_TIMEOUT_MS: u64 = 2_000;

/// How many checks of one function can be tried with every sample.
const SAMPLE_CHECKS: usize = 8;

/// The first `float::SAMPLES` of `candidates` that the facts on entry
/// allow, so each one tried against a check is an input the function can
/// have. `None` when the solver could not decide one in time.
fn allowed_samples(
    lane: &mut Lane<'_>,
    exec: &exec::Exec<'_>,
    candidates: Vec<String>,
    trace: bool,
) -> std::result::Result<Option<Vec<String>>, String> {
    let mut entry = String::from("; inputs the function can have\n");
    for fact in &exec.facts[..exec.entry_facts] {
        entry.push_str(&format!("(assert {fact})\n"));
    }
    let mut allowed = Vec::new();
    let mut tried = 0usize;
    for fixed in candidates {
        if allowed.len() == float::SAMPLES {
            break;
        }
        tried += 1;
        match lane.ask(&format!("(push 1)\n{fixed}{entry}"), None)? {
            Status::Failed { .. } => allowed.push(fixed),
            Status::Proved => {}
            _ => return Ok(None),
        }
    }
    if trace {
        eprintln!(
            "; {} of {tried} candidate float inputs are allowed on entry",
            allowed.len()
        );
    }
    Ok(Some(allowed))
}

/// The declarations of `exec` with each float input fixed to a value, one
/// text for each row of candidate values. Empty when no input is a float.
///
/// A fixed input is defined, not declared and constrained, so the solver
/// computes every operation on it while it reads the problem.
fn sample_preludes(exec: &exec::Exec<'_>, literals: &[f64]) -> Vec<String> {
    let mut fixed: Vec<(usize, &str, exec::FloatTy)> = Vec::new();
    for (_, term) in &exec.inputs {
        for float in [exec::FloatTy::F32, exec::FloatTy::F64] {
            let decl = format!("(declare-const {term} {})", float.sort());
            if let Some(at) = exec.decls.iter().position(|existing| *existing == decl) {
                if !fixed.iter().any(|(index, _, _)| *index == at) {
                    fixed.push((at, term, float));
                }
            }
        }
    }
    if fixed.is_empty() {
        return Vec::new();
    }
    float::candidates(fixed.len(), literals)
        .into_iter()
        .map(|row| {
            let mut text = String::new();
            for (index, decl) in exec.decls.iter().enumerate() {
                match fixed.iter().position(|(at, _, _)| *at == index) {
                    Some(slot) => {
                        let (_, term, float) = fixed[slot];
                        text.push_str(&format!(
                            "(define-fun {term} () {} {})\n",
                            float.sort(),
                            float::literal(float, row[slot])
                        ));
                    }
                    None => {
                        text.push_str(decl);
                        text.push('\n');
                    }
                }
            }
            text
        })
        .collect()
}

/// A solver process for one function's queries, with everything sent at
/// the function's own scope kept so a fresh process can be brought to the
/// same point.
///
/// Z3 does not always survive a query that stops at its time limit: later
/// queries in the same process have crashed it (SIGSEGV) or had a `push`
/// canceled. So a solver that answered `unknown` is not reused, and the
/// next query runs in a fresh one. A solver that dies mid-query gets one
/// fresh retry of that query; a second death is reported, so a solver that
/// always crashes still fails the run. One that dies between queries, after
/// an answer, is replaced at the next thing sent.
///
/// A solver counts as dead when a write to it or a read from it fails, not
/// when its process is seen to have exited: the pipe closes first, and how
/// long the exit then takes is the system's business (a crash handler can
/// hold the process for seconds).
struct Lane<'a> {
    slot: &'a mut Option<smt::Solver>,
    start: &'a dyn Fn() -> std::result::Result<smt::Solver, String>,
    base: String,
    /// No solver was found: every question is answered `unknown`, so only
    /// the built-in engine proves anything.
    absent: bool,
}

impl<'a> Lane<'a> {
    fn new(
        slot: &'a mut Option<smt::Solver>,
        start: &'a dyn Fn() -> std::result::Result<smt::Solver, String>,
    ) -> Self {
        Self {
            slot,
            start,
            base: String::new(),
            absent: false,
        }
    }

    /// A lane with no solver behind it.
    fn absent(
        slot: &'a mut Option<smt::Solver>,
        start: &'a dyn Fn() -> std::result::Result<smt::Solver, String>,
    ) -> Self {
        Self {
            absent: true,
            ..Self::new(slot, start)
        }
    }

    /// The running solver, started and given the function's scope so far
    /// when there is none.
    fn solver(&mut self) -> std::result::Result<&mut smt::Solver, String> {
        if self.slot.is_none() {
            let mut fresh = (self.start)()?;
            if !self.base.is_empty() {
                fresh.send(&self.base)?;
            }
            *self.slot = Some(fresh);
        }
        Ok(self.slot.as_mut().expect("a solver was started above"))
    }

    /// Sends `text` at the function's scope. A solver found dead here, after
    /// its last answer, is replaced by a fresh one.
    fn send(&mut self, text: &str) -> std::result::Result<(), String> {
        if self.absent {
            return Ok(());
        }
        self.base.push_str(text);
        self.base.push('\n');
        if let Some(solver) = self.slot.as_mut() {
            if solver.send(text).is_ok() {
                return Ok(());
            }
            *self.slot = None;
        }
        self.solver().map(|_| ())
    }

    /// Asserts `query` (a `(push 1)` and the negated goal) and asks whether
    /// it is satisfiable, with the model's values of `exec`'s inputs after
    /// `sat` when `exec` is given. The query's scope is closed after.
    fn ask(
        &mut self,
        query: &str,
        exec: Option<Asked<'_, '_>>,
    ) -> std::result::Result<Status, String> {
        if self.absent {
            return Ok(Status::Unknown);
        }
        let mut retried = false;
        let status = loop {
            let solver = self.solver()?;
            match ask_once(solver, query, exec) {
                Ok(status) => break status,
                Err(_) if !retried && solver.stopped() => {
                    *self.slot = None;
                    retried = true;
                }
                Err(message) => return Err(message),
            }
        };
        // A solver that died after answering, or that the watchdog
        // stopped while it gave a model, is dropped like one that answered
        // `unknown`: the answer it gave stands.
        let solver = self.solver()?;
        if status == Status::Unknown || solver.stopped() || solver.send("(pop 1)").is_err() {
            *self.slot = None;
        }
        Ok(status)
    }

    /// Closes the function's scope. A solver dropped after an `unknown`
    /// has none left to close, and one that died after its last answer
    /// is dropped here: the next function starts a fresh one.
    fn close(self) {
        if let Some(solver) = self.slot.as_mut() {
            if solver.send("(pop 1)").is_err() {
                *self.slot = None;
            }
        }
    }
}

/// The function and check a query asks about, for its counterexample.
type Asked<'e, 'a> = (&'e exec::Exec<'a>, &'e exec::Obligation);

fn ask_once(
    solver: &mut smt::Solver,
    query: &str,
    exec: Option<Asked<'_, '_>>,
) -> std::result::Result<Status, String> {
    solver.send(query)?;
    Ok(match solver.check()? {
        smt::SatResult::Unsat => Status::Proved,
        smt::SatResult::Unknown => Status::Unknown,
        smt::SatResult::Sat => match exec {
            Some((exec, obligation)) => failure(solver, exec, obligation),
            None => Status::Failed {
                counterexample: Vec::new(),
                path: Vec::new(),
            },
        },
    })
}

/// A failed check after `sat`: the model's values of `exec`'s inputs, and
/// which way each branch on the way to `obligation` went. Both are empty
/// when the solver gives no model.
fn failure(
    solver: &mut smt::Solver,
    exec: &exec::Exec<'_>,
    obligation: &exec::Obligation,
) -> Status {
    let terms: Vec<String> = exec.inputs.iter().map(|(_, term)| term.clone()).collect();
    let counterexample = solver
        .values(&terms)
        .map(|values| {
            exec.inputs
                .iter()
                .zip(values)
                .map(|((name, _), value)| {
                    (name.clone(), exec.input_text(name, smt::render_int(&value)))
                })
                .collect()
        })
        .unwrap_or_default();
    Status::Failed {
        counterexample,
        path: path_taken(solver, exec, obligation),
    }
}

/// The branches the model's run takes before it reaches `obligation`: each
/// branch whose path condition holds, and whether its condition does. A
/// branch is listed once per line, the first time the run takes it.
fn path_taken(
    solver: &mut smt::Solver,
    exec: &exec::Exec<'_>,
    obligation: &exec::Obligation,
) -> Vec<PathStep> {
    let branches = &exec.branches[..obligation.branches.min(exec.branches.len())];
    if branches.is_empty() {
        return Vec::new();
    }
    let terms: Vec<String> = branches
        .iter()
        .flat_map(|branch| [branch.pc.clone(), branch.condition.clone()])
        .collect();
    let Some(values) = solver.values(&terms) else {
        return Vec::new();
    };
    // A branch on a float the check does not depend on is left out: the
    // query did not say what the float is.
    let given = exec.lazy_reached(obligation);
    let mut path: Vec<PathStep> = Vec::new();
    for (branch, pair) in branches.iter().zip(values.chunks(2)) {
        let [reached, taken] = pair else {
            continue;
        };
        if reached.trim() != "true"
            || path.iter().any(|step| step.line == branch.line)
            || !exec.defined_with(&[&branch.pc, &branch.condition], &given)
        {
            continue;
        }
        path.push(PathStep {
            line: branch.line,
            taken: taken.trim() == "true",
        });
    }
    path
}

/// How a check that Z3 does not decide quickly is asked again.
///
/// Z3 answers a query in a scope with the solver it keeps between queries,
/// which does not simplify the problem first. Many checks it gives up on
/// that way it decides in a moment as one problem on its own, with every
/// fact restated in a fresh process; a few it decides only in a scope. So
/// each check first gets a short limit in a scope, and one still open is
/// then asked both ways at once with the full limit. The first answer
/// that decides it wins.
struct Retry<'a> {
    /// The limit of the first attempt, in milliseconds.
    quick_ms: u64,
    /// The limit of a check, in milliseconds.
    full_ms: u64,
    /// Whether only an erased check gets the second attempt.
    erased_only: bool,
    /// After how many undecided checks of a function the others get only
    /// `quick_ms` for the second attempt too. Each check that runs into the
    /// limit takes seconds, and a function whose facts the solver cannot
    /// work with runs into it with nearly every check. A check the program
    /// wrote, and an erased one, always gets the full limit.
    undecided_limit: Option<usize>,
    /// Starts a fresh solver with a limit in milliseconds.
    start: &'a dyn Fn(u64) -> std::result::Result<smt::Solver, String>,
}

impl Retry<'_> {
    /// The check `obligation`, whose query is `query` in the scope that
    /// `scope` sets up, asked again in two fresh solvers: as one problem,
    /// and in a scope. A solver that fails drops out of the race.
    fn again(
        &self,
        scope: &str,
        exec: &exec::Exec<'_>,
        obligation: &exec::Obligation,
        query: &str,
        undecided: usize,
    ) -> Status {
        let hurry = self.undecided_limit.is_some_and(|limit| undecided >= limit)
            && !obligation.erased
            && !obligation.is_written();
        let limit_ms = if hurry { self.quick_ms } else { self.full_ms };
        let mut problem = String::new();
        for decl in &exec.decls {
            problem.push_str(decl);
            problem.push('\n');
        }
        problem.push_str(&shared_facts(exec, 0, obligation.facts));
        problem.push_str(&query["(push 1)\n".len()..]);
        let scoped = format!("{scope}\n{query}");
        let mut racers: Vec<smt::Solver> = [problem, scoped]
            .iter()
            .filter_map(|text| {
                let mut solver = (self.start)(limit_ms).ok()?;
                solver.send(text).ok()?;
                solver.start_check().ok()?;
                Some(solver)
            })
            .collect();
        while !racers.is_empty() {
            let mut index = 0;
            while index < racers.len() {
                match racers[index].poll_check(RACE_POLL) {
                    Ok(None) => index += 1,
                    Ok(Some(smt::SatResult::Unsat)) => return Status::Proved,
                    Ok(Some(smt::SatResult::Sat)) => {
                        return failure(&mut racers[index], exec, obligation);
                    }
                    _ => {
                        racers.remove(index);
                    }
                }
            }
        }
        Status::Unknown
    }
}

/// See [`Retry::undecided_limit`].
const UNDECIDED_LIMIT: usize = 3;

/// How long a race of solvers waits on one before it looks at the other.
const RACE_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// How many tries with the facts kept apart (see `Exec::second_try`) may
/// fail before a function stops making them, and the time limit of each.
const SECOND_TRIES: usize = 3;
const SECOND_TRY_MS: u64 = 500;

/// The time limit of the first attempt at a check (see [`Retry`]).
const QUICK_TIMEOUT_MS: u64 = 1_000;

/// The query of the check `obligation`, whose goal is `goal`: a scope with
/// the facts only this check reads, the lazy facts at positions `lazy`,
/// and the goal's negation.
fn check_query(
    exec: &exec::Exec<'_>,
    described: &BTreeMap<&str, BTreeSet<usize>>,
    obligation: &exec::Obligation,
    goal: &str,
    lazy: &[usize],
) -> String {
    query_with(exec, described, obligation, goal, &exec.lazy_asserts(lazy))
}

/// As [`check_query`], with the lazy facts already written as `lazy`.
fn query_with(
    exec: &exec::Exec<'_>,
    described: &BTreeMap<&str, BTreeSet<usize>>,
    obligation: &exec::Obligation,
    goal: &str,
    lazy: &str,
) -> String {
    format!(
        "(push 1)\n{lazy}{}(assert {})\n",
        exec.descriptions(described, obligation, goal),
        exec::and(&obligation.pc, &exec::not(goal))
    )
}

/// The facts `exec` assumes from fact `from` up to fact `to` that every
/// later check reads, as assertions.
fn shared_facts(exec: &exec::Exec<'_>, from: usize, to: usize) -> String {
    (from..to)
        .filter(|index| !exec.lazy.contains_key(index) && !exec.is_described(*index))
        .map(|index| format!("(assert {})\n", exec.facts[index]))
        .collect()
}

/// Asks a second solver, on `lane`, about every check of `exec` that
/// `statuses` has proved, and says which ones it refutes. One of the two
/// solvers is wrong about such a check, so it becomes undecided.
/// The status of an example whose query, that the contract rules the
/// example out, has status `ruled_out`.
fn example_status(ruled_out: Status) -> Status {
    match ruled_out {
        Status::Proved => Status::Failed {
            counterexample: Vec::new(),
            path: Vec::new(),
        },
        Status::Failed { .. } => Status::Proved,
        other => other,
    }
}

fn cross_check(
    mut lane: Lane<'_>,
    exec: &exec::Exec<'_>,
    statuses: &mut [Status],
    trace: bool,
) -> std::result::Result<Vec<bool>, String> {
    let mut disputed = vec![false; statuses.len()];
    let mut prelude = String::from("(push 1)\n");
    for decl in &exec.decls {
        prelude.push_str(decl);
        prelude.push('\n');
    }
    lane.send(&prelude)?;
    let described = exec.described_by();
    let mut asserted = 0usize;
    for ((obligation, status), disputed) in exec
        .obligations
        .iter()
        .zip(statuses.iter_mut())
        .zip(&mut disputed)
    {
        let exec::Goal::Holds(goal) = &obligation.goal else {
            continue;
        };
        // An example's proof is that its query has a model, which a
        // second solver cannot refute.
        if *status != Status::Proved || obligation.kind == ObligationKind::Example {
            continue;
        }
        if obligation.facts > asserted {
            lane.send(&shared_facts(exec, asserted, obligation.facts))?;
            asserted = obligation.facts;
        }
        let answer = lane.ask(
            &check_query(
                exec,
                &described,
                obligation,
                goal,
                &exec.lazy_reached(obligation),
            ),
            None,
        )?;
        if trace {
            eprintln!(
                "; {} at {}:{} by the second solver => {answer:?}",
                obligation.message, obligation.span.line, obligation.span.column
            );
        }
        if matches!(answer, Status::Failed { .. }) {
            *status = Status::Unknown;
            *disputed = true;
        }
    }
    lane.close();
    Ok(disputed)
}

/// Checks each obligation of `exec` against its declarations and facts.
/// Writes the check `obligation` the solver answered `status` to a file
/// of its own in `dir`, as one SMT-LIB problem: its status, the
/// declarations and shared facts, a `; query` line and the query. The
/// `aura-proof` crate's `replay` example reads such files to measure the
/// built-in engine against the solver. Set by `AURA_VERIFY_DUMP`.
fn dump_query(
    dir: &std::path::Path,
    exec: &exec::Exec<'_>,
    obligation: &exec::Obligation,
    query: &str,
    status: &Status,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DUMPED: AtomicUsize = AtomicUsize::new(0);
    let status = match status {
        Status::Proved => "proved",
        Status::Failed { .. } => "failed",
        Status::Unknown | Status::Unsupported(_) => "unknown",
    };
    let mut text = format!("; status: {status}\n");
    for decl in &exec.decls {
        text.push_str(decl);
        text.push('\n');
    }
    text.push_str(&shared_facts(exec, 0, obligation.facts));
    text.push_str("; query\n");
    text.push_str(query.strip_prefix("(push 1)\n").unwrap_or(query));
    let number = DUMPED.fetch_add(1, Ordering::Relaxed);
    let name = format!("{}-{number}.smt2", std::process::id());
    let _ = std::fs::write(dir.join(name), text);
}

/// What [`solve`] found about a function's checks.
struct Solved {
    statuses: Vec<Status>,
    /// By check: the built-in engine proved it and the solver refuted it
    /// (only with [`EngineMode::Check`]).
    engine_disputed: Vec<bool>,
    /// How many checks the built-in engine proved.
    engine_proved: usize,
}

/// Which of a function's checks [`solve`] asks about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Effort {
    Every,
    /// None after the first check that is not proved.
    UntilOpen,
    /// For a build: none for a site that already has an open check, and
    /// only the built-in engine's answer once the solver has left
    /// `undecided_limit` checks undecided. An erased check is always asked.
    Sites {
        undecided_limit: Option<usize>,
    },
}

#[allow(clippy::too_many_arguments)]
fn solve(
    mut solver: Lane<'_>,
    mut rough: Option<Lane<'_>>,
    mut sample: Option<Lane<'_>>,
    retry: Option<&Retry<'_>>,
    exec: &exec::Exec<'_>,
    trace: bool,
    engine_mode: EngineMode,
    effort: Effort,
) -> std::result::Result<Solved, String> {
    // The built-in engine reads the same declarations and facts, and
    // answers each check first.
    let mut engine = (engine_mode != EngineMode::Off).then(|| {
        let mut engine = aura_proof::Engine::new();
        for decl in &exec.decls {
            engine.declare(decl);
        }
        engine
    });
    let mut engine_disputed = vec![false; exec.obligations.len()];
    let mut engine_proved = 0usize;
    let dump = std::env::var_os("AURA_VERIFY_DUMP").map(std::path::PathBuf::from);
    let mut prelude = String::from("(push 1)\n");
    for decl in &exec.decls {
        prelude.push_str(decl);
        prelude.push('\n');
    }
    if trace {
        eprintln!("; function {}\n{prelude}", exec.function.name);
    }
    solver.send(&prelude)?;
    // The weaker problem has each float `/` and `sqrt` result's facts in
    // place of the fact that defines it.
    let mut replaced: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    // Candidate inputs until a check needs samples, then the allowed ones.
    let mut candidates = Vec::new();
    let mut samples: Option<Vec<String>> = None;
    if let Some(rough) = rough.as_mut() {
        rough.send(&prelude)?;
        let all_literals =
            float::all_literals(
                exec.facts
                    .iter()
                    .map(String::as_str)
                    .chain(exec.obligations.iter().filter_map(
                        |obligation| match &obligation.goal {
                            exec::Goal::Holds(goal) => Some(goal.as_str()),
                            exec::Goal::Unsupported(_) | exec::Goal::CanHold => None,
                        },
                    )),
            );
        let literals = float::literals(&all_literals);
        for rounded in &exec.rounded {
            replaced.insert(rounded.fact, float::axioms(rounded, &literals));
        }
        candidates = sample_preludes(exec, &all_literals);
    }
    // Samples are cheap, not free: a function gets this many attempts.
    let mut attempts = SAMPLE_CHECKS * float::SAMPLES;
    let mut statuses = Vec::new();
    let mut asserted = 0usize;
    // What says what a made-up result is goes only to the checks that read
    // the result.
    let described = exec.described_by();
    let mut open = false;
    let mut second_tries = SECOND_TRIES;
    let mut open_sites = BTreeSet::new();
    let mut undecided = 0usize;
    for (number, obligation) in exec.obligations.iter().enumerate() {
        let retry = retry.filter(|retry| !retry.erased_only || obligation.erased);
        // Once a check is not proved, a caller that needs all of them
        // proved learns nothing from the rest.
        if let (Effort::Sites { .. }, Some(last)) = (effort, number.checked_sub(1)) {
            if statuses[last] != Status::Proved {
                open_sites.extend(exec.obligations[last].site);
            }
            if obligation
                .site
                .is_some_and(|site| open_sites.contains(&site))
            {
                statuses.push(Status::Unsupported("another path keeps the check".into()));
                continue;
            }
        }
        if effort == Effort::UntilOpen {
            open = open
                || number.checked_sub(1).is_some_and(|last| {
                    exec.obligations[last].kind != ObligationKind::Satisfiable
                        && statuses[last] != Status::Proved
                });
            if open {
                statuses.push(Status::Unknown);
                continue;
            }
        }
        // Facts are asserted in the order the walk assumed them, so each
        // check sees only what holds before it.
        if obligation.facts > asserted {
            let mut text = String::new();
            for (index, fact) in exec.facts[asserted..obligation.facts].iter().enumerate() {
                // A fact about constants of its own is asserted only for
                // the checks that reach them.
                let shared = !exec.lazy.contains_key(&(asserted + index))
                    && !exec.is_described(asserted + index);
                if let Some(engine) = engine.as_mut() {
                    engine.assume(shared.then_some(fact.as_str()));
                }
                if !shared {
                    continue;
                }
                text.push_str(&format!("(assert {fact})\n"));
            }
            if trace {
                eprintln!("{text}");
            }
            solver.send(&text)?;
            if let Some(rough) = rough.as_mut() {
                rough.send(&text)?;
            }
            asserted = obligation.facts;
        }
        let goal = match &obligation.goal {
            exec::Goal::Unsupported(reason) => {
                statuses.push(Status::Unsupported(reason.clone()));
                continue;
            }
            // Unsatisfiable facts are a contract no input meets. A solver
            // that cannot tell is not a reason to report one.
            exec::Goal::CanHold => {
                let limit = retry.map_or(String::new(), |retry| {
                    smt::limit_options(smt::SolverKind::Z3, retry.full_ms)
                });
                // What the contract says of a float reads its definition.
                let defined = exec.lazy_asserts(&exec.lazy_definitions(obligation.facts));
                let status = match solver.ask(&format!("{limit}(push 1)\n{defined}"), None)? {
                    Status::Proved => Status::Failed {
                        counterexample: Vec::new(),
                        path: Vec::new(),
                    },
                    _ => Status::Proved,
                };
                if trace {
                    eprintln!("; the entry contract can hold => {status:?}");
                }
                statuses.push(status);
                continue;
            }
            exec::Goal::Holds(goal) => goal,
        };
        // The lazy facts the check reaches, without those kept for a
        // second try.
        let reached = exec.lazy_reached(obligation);
        let first: Vec<usize> = reached
            .iter()
            .copied()
            .filter(|index| !exec.second_try.contains(index))
            .collect();
        let query = check_query(exec, &described, obligation, goal, &first);
        if trace {
            eprintln!(
                "; {} at {}:{}\n{query}",
                obligation.message, obligation.span.line, obligation.span.column
            );
        }
        let by_engine = engine.as_mut().is_some_and(|engine| {
            engine.prove(obligation.facts, &query, aura_proof::Budget::default())
                == aura_proof::Answer::Proved
        });
        if by_engine {
            engine_proved += 1;
            if trace {
                eprintln!("; => Proved by the built-in engine");
            }
            if engine_mode == EngineMode::On {
                statuses.push(Status::Proved);
                continue;
            }
        }
        if let Effort::Sites {
            undecided_limit: Some(limit),
        } = effort
        {
            // An erased check left open keeps every check of the program, so
            // it is always asked.
            if undecided >= limit && !obligation.erased {
                statuses.push(Status::Unknown);
                continue;
            }
        }
        // A check that reaches facts kept apart (see `Exec::second_try`)
        // is first asked with them, briefly: they may prove it. Otherwise
        // it is asked without them, where a counterexample is easier to
        // find. A function whose tries keep failing stops making them.
        if let (Some(retry), true) = (retry, reached.len() > first.len() && second_tries > 0) {
            let with = format!(
                "{}{}",
                smt::limit_options(smt::SolverKind::Z3, retry.quick_ms.min(SECOND_TRY_MS)),
                check_query(exec, &described, obligation, goal, &reached)
            );
            if solver.ask(&with, None)? == Status::Proved {
                if trace {
                    eprintln!("; => Proved with the facts kept apart");
                }
                statuses.push(Status::Proved);
                continue;
            }
            second_tries -= 1;
        }
        // A check the weaker problem proves is proved.
        if let Some(rough) = rough.as_mut() {
            let mut lazy = String::new();
            for index in &first {
                match replaced.get(index) {
                    Some(axioms) => {
                        for axiom in axioms {
                            lazy.push_str(&format!("(assert {axiom})\n"));
                        }
                    }
                    None => lazy.push_str(&exec.lazy_asserts(&[*index])),
                }
            }
            let query = query_with(exec, &described, obligation, goal, &lazy);
            if rough.ask(&query, None)? == Status::Proved {
                if trace {
                    eprintln!("; => Proved from the facts of float `/` and `sqrt`");
                }
                statuses.push(Status::Proved);
                continue;
            }
        }
        // A check that fails with its float inputs fixed fails.
        let mut refuted = None;
        if let Some(lane) = sample.as_mut() {
            if samples.is_none() {
                let drawn = std::mem::take(&mut candidates);
                samples = Some(allowed_samples(lane, exec, drawn, trace)?.unwrap_or_default());
            }
            let rows = samples.as_mut().expect("the samples were just drawn");
            let facts = format!(
                "; the check with its float inputs fixed\n{}",
                shared_facts(exec, 0, obligation.facts)
            );
            let goal = &query["(push 1)\n".len()..];
            for fixed in rows.iter().take(attempts) {
                attempts -= 1;
                match lane.ask(
                    &format!("(push 1)\n{fixed}{facts}{goal}"),
                    Some((exec, obligation)),
                )? {
                    Status::Proved => {}
                    status @ Status::Failed { .. } => {
                        refuted = Some(status);
                        break;
                    }
                    // The solver could not compute this one in time, so
                    // the rest of the function goes without samples.
                    _ => {
                        attempts = 0;
                        break;
                    }
                }
            }
        }
        if let Some(status) = refuted {
            if trace {
                eprintln!("; => {status:?} with the float inputs fixed");
            }
            statuses.push(status);
            continue;
        }
        let status = match retry {
            Some(retry) => {
                let quick = format!(
                    "{}{query}",
                    smt::limit_options(smt::SolverKind::Z3, retry.quick_ms)
                );
                match solver.ask(&quick, Some((exec, obligation)))? {
                    Status::Unknown => {
                        if trace {
                            eprintln!(
                                "; => Unknown within {} ms, so asked again as one problem",
                                retry.quick_ms
                            );
                        }
                        retry.again(&solver.base, exec, obligation, &query, undecided)
                    }
                    status => status,
                }
            }
            None => solver.ask(&query, Some((exec, obligation)))?,
        };
        if trace {
            eprintln!("; => {status:?}");
        }
        if let Some(dir) = &dump {
            dump_query(dir, exec, obligation, &query, &status);
        }
        // The engine proved a check the solver refutes: the engine is
        // wrong, and the check is undecided.
        let status = if by_engine && matches!(status, Status::Failed { .. }) {
            engine_disputed[number] = true;
            Status::Unknown
        } else {
            status
        };
        undecided += usize::from(status == Status::Unknown);
        statuses.push(status);
    }
    // A check that fails only by the solver's choice of a result the
    // encoding does not model has no counterexample: the program may never
    // produce that result.
    for (obligation, status) in exec.obligations.iter().zip(&mut statuses) {
        if !matches!(status, Status::Failed { .. }) {
            continue;
        }
        if let Some((what, span)) = exec.unmodeled_cause(obligation) {
            *status = Status::Unsupported(format!(
                "it depends on {what} at line {}, which the verifier does not model",
                span.line
            ));
        }
    }
    // An example's query asks whether the contract rules the example out:
    // proving that is the failure, and inputs that break it show the
    // example can hold.
    for (obligation, status) in exec.obligations.iter().zip(&mut statuses) {
        if obligation.kind == ObligationKind::Example {
            *status = example_status(std::mem::replace(status, Status::Unknown));
        }
    }
    solver.close();
    if let Some(rough) = rough {
        rough.close();
    }
    Ok(Solved {
        statuses,
        engine_disputed,
        engine_proved,
    })
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "verify_closures_tests.rs"]
mod tests_closures;
#[cfg(test)]
#[path = "verify_engine_tests.rs"]
mod tests_engine;
#[cfg(test)]
#[path = "verify_imported_sites_tests.rs"]
mod tests_imported_sites;
#[cfg(test)]
#[path = "verify_outcomes_tests.rs"]
mod tests_outcomes;
#[cfg(test)]
#[path = "verify_proof_steps_tests.rs"]
mod tests_proof_steps;
#[cfg(test)]
#[path = "verify_refinements_tests.rs"]
mod tests_refinements;
#[cfg(test)]
#[path = "verify_solver_tests.rs"]
mod tests_solver;
#[cfg(test)]
#[path = "verify_text_tests.rs"]
mod tests_text;

#[cfg(test)]
#[path = "verify_generators_tests.rs"]
mod tests_generators;

#[cfg(test)]
#[path = "verify_spans_tests.rs"]
mod tests_spans;

#[cfg(test)]
#[path = "verify_classes_tests.rs"]
mod tests_classes;

#[cfg(test)]
#[path = "verify_collections_tests.rs"]
mod tests_collections;

#[cfg(test)]
#[path = "verify_integers_tests.rs"]
mod tests_integers;

#[cfg(test)]
#[path = "verify_report_tests.rs"]
mod tests_report;
#[cfg(test)]
#[path = "verify_status_tests.rs"]
mod tests_status;
#[cfg(test)]
#[path = "verify_workflow_tests.rs"]
mod tests_workflow;

#[cfg(test)]
#[path = "verify_shapes_tests.rs"]
mod tests_shapes;

#[cfg(test)]
#[path = "verify_recovery_tests.rs"]
mod tests_recovery;

#[cfg(test)]
#[path = "verify_soundness_tests.rs"]
mod tests_soundness;

#[cfg(test)]
#[path = "verify_constructs_tests.rs"]
mod tests_constructs;

#[cfg(test)]
#[path = "verify_library_tests.rs"]
mod tests_library;

#[cfg(test)]
#[path = "verify_core_library_tests.rs"]
mod tests_core_library;

#[cfg(test)]
#[path = "verify_builtin_checks_tests.rs"]
mod tests_builtin_checks;

#[cfg(test)]
#[path = "verify_kept_lengths_tests.rs"]
mod tests_kept_lengths;

#[cfg(test)]
#[path = "verify_leftovers_tests.rs"]
mod tests_leftovers;

/// The builtin enum a checked list read returns: `Found(element)` or
/// `Missing`.
pub(crate) const LOOKUP: &str = "Lookup";

#[cfg(test)]
#[path = "verify_lints_tests.rs"]
mod tests_lints;
