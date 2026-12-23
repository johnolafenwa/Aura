//! The workflow around a verified module: which outcomes fail a run, the
//! functions that must verify completely, and a run over several files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::{FunctionReport, FunctionStatus, Options, Report, Status};
use crate::ast::ProofMarker;
use crate::diag::{Diagnostic, Span};
use crate::mir::MirModule;
use crate::sema::Program;

/// The open outcomes, besides a failed check, that fail a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Deny {
    pub not_modeled: bool,
    pub undecided: bool,
}

impl Deny {
    /// Every open outcome fails the run.
    pub const ALL: Deny = Deny {
        not_modeled: true,
        undecided: true,
    };

    /// Adds the class a `--deny` argument names: `not-modeled`,
    /// `undecided`, or `all`. Returns whether `class` is one of them.
    pub fn add(&mut self, class: &str) -> bool {
        match class {
            "not-modeled" => self.not_modeled = true,
            "undecided" => self.undecided = true,
            "all" => *self = Self::ALL,
            _ => return false,
        }
        true
    }
}

/// A function that must verify completely, and how many of its checks are
/// not proved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MustVerify {
    pub function: String,
    pub span: Span,
    pub open: usize,
}

impl MustVerify {
    pub(super) fn diagnostic(&self) -> Diagnostic {
        Diagnostic::coded_at(
            "AU5122",
            self.span,
            format!(
                "`@verified` function `{}` has checks that are not proved",
                self.function
            ),
        )
        .with_note(format!(
            "checks not proved: {}; each has its own diagnostic",
            self.open
        ))
    }
}

impl Report {
    /// The functions that must verify and have a check that is not proved.
    pub fn unverified(&self) -> impl Iterator<Item = &MustVerify> {
        self.must_verify.iter().filter(|marked| marked.open > 0)
    }

    /// Whether the run passes: no check failed, every function that must
    /// verify did, and no check has an outcome `deny` names.
    pub fn passes(&self, deny: Deny) -> bool {
        self.lint_errors() == 0
            && self.failed() == 0
            && self.disputes.is_empty()
            && self.unverified().next().is_none()
            && !(deny.not_modeled && self.not_modeled() > 0)
            && !(deny.undecided && self.undecided() > 0)
    }
}

/// The `@verified` functions `names` that the report covers, each with its
/// count of open checks.
pub(super) fn must_verify(
    names: &[String],
    spans: &BTreeMap<String, Span>,
    report: &Report,
) -> Vec<MustVerify> {
    names
        .iter()
        .filter_map(|name| {
            let span = *spans.get(name)?;
            let open = report
                .obligations
                .iter()
                .filter(|obligation| {
                    obligation.function == *name && obligation.status != Status::Proved
                })
                .count();
            Some(MustVerify {
                function: name.clone(),
                span,
                open,
            })
        })
        .collect()
}

/// The status of each function `spans` names, and of any other function
/// the report holds a check of, in source order.
pub(super) fn function_reports(
    report: &Report,
    spans: &BTreeMap<String, Span>,
    markers: &BTreeMap<String, ProofMarker>,
) -> Vec<FunctionReport> {
    let mut functions: BTreeMap<&str, FunctionReport> = spans
        .iter()
        .map(|(name, span)| {
            let marker = markers.get(name).cloned();
            let status = match &marker {
                Some(marker) if marker.is_trusted() => FunctionStatus::Trusted,
                _ => FunctionStatus::Proved,
            };
            (
                name.as_str(),
                FunctionReport {
                    name: name.clone(),
                    span: *span,
                    status,
                    marker,
                    checks: 0,
                    proved: 0,
                },
            )
        })
        .collect();
    for (index, obligation) in report.obligations.iter().enumerate() {
        let function = functions
            .entry(obligation.function.as_str())
            .or_insert_with(|| FunctionReport {
                name: obligation.function.clone(),
                span: obligation.span,
                status: FunctionStatus::Proved,
                marker: None,
                checks: 0,
                proved: 0,
            });
        function.checks += 1;
        let proved = obligation.status == Status::Proved && report.disputed_by(index).is_none();
        if proved {
            function.proved += 1;
            continue;
        }
        let written = obligation.kind.is_written() && !obligation.library;
        let status = if written || report.disputed_by(index).is_some() {
            FunctionStatus::Failed
        } else {
            FunctionStatus::RuntimeChecked
        };
        if function.status != FunctionStatus::Trusted {
            function.status = function.status.max(status);
        }
    }
    for marked in report.unverified() {
        if let Some(function) = functions.get_mut(marked.function.as_str()) {
            function.status = FunctionStatus::Failed;
        }
    }
    let mut functions: Vec<FunctionReport> = functions.into_values().collect();
    functions.sort_by(|a, b| {
        (a.span.line, a.span.column, &a.name).cmp(&(b.span.line, b.span.column, &b.name))
    });
    functions
}

impl FunctionReport {
    /// Whether this entry holds the checks of a function's `example`
    /// clauses rather than a function: it is not counted by status.
    pub fn is_example(&self) -> bool {
        self.name.ends_with(EXAMPLE_SUFFIX)
    }
}

/// How the report names the checks of a function's examples.
const EXAMPLE_SUFFIX: &str = " (example)";

impl Report {
    /// How many functions have `status`.
    pub fn count_status(&self, status: FunctionStatus) -> usize {
        self.function_reports
            .iter()
            .filter(|function| function.status == status && !function.is_example())
            .count()
    }
}

/// The name a report shows for MIR function `name`, and whether the
/// function is a copy the checker made for a generator argument. Such a
/// copy is reported as the function it copies.
pub(super) fn reported_name(name: &str) -> (String, bool) {
    let public = crate::mir::public_function_name(name);
    let original = public
        .find(crate::diag::GENERATOR_COPY_PREFIX)
        .and_then(|at| {
            let original = crate::diag::generator_copy_original(&public[at..])?;
            Some(format!("{}{original}", &public[..at]))
        });
    if let Some((owner, _)) = crate::ast::example_owner(&public) {
        return (format!("{owner}{EXAMPLE_SUFFIX}"), false);
    }
    match original {
        Some(original) => (original, true),
        None if public == MODULE_BODY_FUNCTION => (MODULE_BODY.to_string(), false),
        None => match public.strip_prefix(CONSTANT_INITIALIZER_PREFIX) {
            // `<module>::<constant>`: the constant's name says enough.
            Some(constant) => {
                let name = constant.rsplit("::").next().unwrap_or(constant);
                (
                    decorated_slot_name(name).unwrap_or_else(|| name.to_string()),
                    false,
                )
            }
            None => match public.split_once(crate::sema::UNDECORATED_PREFIX) {
                // The body of a decorated function: the function's own
                // name is the wrapper that keeps its contract.
                Some((owner, function)) => (format!("{owner}{function} (body)"), false),
                None => (public, false),
            },
        },
    }
}

/// Whether MIR function `name` computes the value a decorated function
/// holds: what its decorators return.
pub(super) fn is_decorated_slot(name: &str) -> bool {
    crate::mir::public_function_name(name)
        .strip_prefix(CONSTANT_INITIALIZER_PREFIX)
        .and_then(|constant| decorated_slot_name(constant.rsplit("::").next()?))
        .is_some()
}

/// `run (decorators)` for the constant that holds decorated function
/// `run`: its value is what the decorators return. A method's slot is
/// keyed `method_<len>_<Class>_<name>` and reads `Class.name (decorators)`.
fn decorated_slot_name(constant: &str) -> Option<String> {
    let key = constant.strip_prefix(&format!("{}slot_", crate::sema::DECORATED_PREFIX))?;
    let name = match key.strip_prefix("method_") {
        Some(rest) => {
            let (len, rest) = rest.split_once('_')?;
            let len: usize = len.parse().ok()?;
            let class = rest.get(..len)?;
            let method = rest.get(len + 1..)?;
            format!("{class}.{method}")
        }
        None => key.to_string(),
    };
    Some(format!("{name} (decorators)"))
}

/// Prefix of the MIR function that computes a module constant's value.
const CONSTANT_INITIALIZER_PREFIX: &str = "__aura_const_init::";

/// The MIR function that holds a module's top-level statements.
const MODULE_BODY_FUNCTION: &str = "__script";

/// The name a report shows for the module's top-level statements.
pub const MODULE_BODY: &str = "<module>";

/// A failed check's status as a copy made for a generator argument should
/// report it: without the values of the names the checker made up.
pub(super) fn copy_status(status: Status) -> Status {
    match status {
        Status::Failed {
            counterexample,
            path,
        } => Status::Failed {
            path,
            counterexample: counterexample
                .into_iter()
                .filter(|(name, _)| !name.starts_with("__aura_"))
                .collect(),
        },
        other => other,
    }
}

/// The modules other than the entry module and the standard library whose
/// functions the program holds. Their bodies are verified only when the
/// module is itself the entry of a run.
pub(super) fn unchecked_modules(program: &Program, module: &MirModule) -> Vec<String> {
    let modules: BTreeSet<&str> = module
        .functions
        .iter()
        .map(|function| function.module_name.as_str())
        .filter(|name| *name != program.module_name)
        .filter(|name| {
            let root = name.split('.').next().unwrap_or(name);
            !crate::builtin_modules::is_builtin_root_module(root)
        })
        .collect();
    modules.into_iter().map(str::to_string).collect()
}

/// The directory that holds the modules of the package at `dir`: its `src`
/// directory when there is one, else `dir` itself.
pub fn package_source_root(dir: &Path) -> PathBuf {
    let src = dir.join("src");
    if src.is_dir() {
        src
    } else {
        dir.to_path_buf()
    }
}

/// What verifying one file of a package gave: its report, or the
/// diagnostic that stopped it.
#[derive(Clone, Debug)]
pub struct FileReport {
    pub path: PathBuf,
    pub source: String,
    pub result: std::result::Result<Report, Diagnostic>,
}

/// The reports of the files of one run, in the order given.
#[derive(Clone, Debug, Default)]
pub struct PackageReport {
    pub files: Vec<FileReport>,
}

/// The counts of a run over several files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: usize,
    /// Files that did not compile, or for which no solver ran.
    pub errors: usize,
    pub functions: usize,
    pub cached: usize,
    /// Checks the built-in proof engine proved without the solver.
    pub engine_proved: usize,
    pub checks: usize,
    pub proved: usize,
    pub failed: usize,
    pub not_modeled: usize,
    pub undecided: usize,
    /// Functions by status, in the order of [`FunctionStatus::ALL`].
    pub statuses: [usize; 4],
}

impl PackageReport {
    /// The reports of the files that were verified.
    pub fn reports(&self) -> impl Iterator<Item = &Report> {
        self.files
            .iter()
            .filter_map(|file| file.result.as_ref().ok())
    }

    pub fn totals(&self) -> Totals {
        let mut totals = Totals {
            files: self.files.len(),
            errors: self.files.len() - self.reports().count(),
            ..Totals::default()
        };
        for report in self.reports() {
            totals.functions += report.functions;
            totals.cached += report.cached;
            totals.engine_proved += report.engine_proved;
            totals.checks += report.obligations.len();
            totals.proved += report.proved();
            totals.failed += report.failed();
            totals.not_modeled += report.not_modeled();
            totals.undecided += report.undecided();
            for (count, status) in totals.statuses.iter_mut().zip(FunctionStatus::ALL) {
                *count += report.count_status(status);
            }
        }
        totals
    }

    /// Whether every file was verified and passes under `deny`.
    pub fn passes(&self, deny: Deny) -> bool {
        self.files
            .iter()
            .all(|file| file.result.as_ref().is_ok_and(|report| report.passes(deny)))
    }
}

/// Verifies each file in `paths` as the entry module of its own run, so
/// every module of a package is verified once. A file that does not
/// compile is recorded and the run goes on. A run with no solver stops at
/// the first file, since no later file can do better.
pub fn verify_files(paths: &[PathBuf], options: &Options) -> PackageReport {
    let mut package = PackageReport::default();
    for path in paths {
        let result = crate::verify_path(path, options);
        let stop = matches!(&result, Err(error) if error.code == "AU5103");
        package.files.push(FileReport {
            path: path.clone(),
            // The text only illustrates diagnostics, and a file that cannot
            // be read already has its own.
            source: std::fs::read_to_string(path).unwrap_or_default(),
            result,
        });
        if stop {
            break;
        }
    }
    package
}
