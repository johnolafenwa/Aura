//! Which proved checks `aura build` leaves out (ADR-0306).
//!
//! A release build that passed verification leaves out each check the
//! verifier proves can never fail. `--keep-proved-checks` keeps them all.
//! `--remove-proved-checks` asks for the removal, so it also applies when
//! verification was skipped, and to a freestanding build.

use aura_compiler::diag::Diagnostic;
use aura_compiler::mir::ProvedChecks;
use aura_compiler::verify::{Level, OpenRule, Options, SpecLints};

use super::DiagnosticFormat;

const REMOVE: &str = "--remove-proved-checks";
const KEEP: &str = "--keep-proved-checks";

/// The solver's limit for each check of a build that was not asked to
/// remove checks. A check that needs longer stays a run-time check, so a
/// hard query does not hold up the build. A check that the build's own
/// verification has proved gets the limit it had there. The limit counts solver steps,
/// so every machine removes the same checks.
const DEFAULT_TIMEOUT_MS: u64 = 1_000;

/// How many checks of one function may run into that limit before the
/// build stops asking the solver about the function.
const DEFAULT_UNDECIDED_LIMIT: usize = 3;

/// How many functions whose rules keep every check a build names.
const SHOWN_FUNCTIONS: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    /// Neither flag: remove what a verified release build can.
    Default,
    Remove,
    Keep,
}

/// Takes the two flags out of `args`. Both together are an error.
pub(super) fn take_choice(args: Vec<String>) -> Result<(Choice, Vec<String>), String> {
    let mut choice = Choice::Default;
    let mut rest = Vec::with_capacity(args.len());
    for arg in args {
        let next = match arg.as_str() {
            REMOVE => Choice::Remove,
            KEEP => Choice::Keep,
            _ => {
                rest.push(arg);
                continue;
            }
        };
        if choice != Choice::Default && choice != next {
            return Err(format!("`{REMOVE}` and `{KEEP}` cannot be used together"));
        }
        choice = next;
    }
    Ok((choice, rest))
}

/// `take_choice` for a command line: reports an error and exits 2.
pub(super) fn take_choice_or_exit(args: Vec<String>) -> (Choice, Vec<String>) {
    take_choice(args).unwrap_or_else(|message| {
        eprintln!("aura: {message}");
        std::process::exit(2);
    })
}

impl Choice {
    /// How to prove the checks a build removes, or `None` when it keeps
    /// them all. `verified` is the level the build's own verification
    /// passed, if it ran. A `debug` build keeps every check.
    pub(super) fn options(self, verified: Option<Level>, debug: bool) -> Option<Options> {
        let shared = Options {
            cache_dir: super::verify_cache_root(),
            // The build's verification has already reported these.
            spec_lints: SpecLints::Off,
            solver_lints: false,
            ..Options::default()
        };
        match self {
            _ if debug => None,
            Self::Keep => None,
            Self::Remove => Some(shared),
            Self::Default => verified.map(|level| Options {
                passed_level: Some(level),
                timeout_ms: DEFAULT_TIMEOUT_MS,
                undecided_limit: Some(DEFAULT_UNDECIDED_LIMIT),
                engine_without_solver: true,
                cache_undecided: true,
                ..shared
            }),
        }
    }

    /// Whether the build keeps every check and goes on after `error` from
    /// the proofs. The build's own verification has passed by then, so a
    /// solver that fails on a further check costs speed, not the build.
    /// `--remove-proved-checks` asked for the proofs, so there it stops.
    pub(super) fn keeps_checks_after(self, error: &Diagnostic) -> bool {
        self == Self::Default && error.code == "AU5103"
    }

    /// Prints how many checks the build left out. A build that was not
    /// asked to remove any says nothing when it removed none.
    pub(super) fn report(self, removed: ProvedChecks, format: DiagnosticFormat) {
        if format != DiagnosticFormat::Human || (self == Self::Default && removed.total() == 0) {
            return;
        }
        eprintln!(
            "aura: {} checks proved and removed ({} bounds, {} arithmetic, {} assertion)",
            removed.total(),
            removed.bounds,
            removed.arithmetic,
            removed.assertions
        );
    }
}

/// Says which rules made the build keep every check, so that a program is
/// not slow without a reason to read.
pub(super) fn report_open(rules: &[OpenRule], format: DiagnosticFormat) {
    if format != DiagnosticFormat::Human || rules.is_empty() {
        return;
    }
    eprintln!(
        "aura: every run-time check is kept, because no run checks these rules and they are not proved:"
    );
    let mut functions: Vec<(&OpenRule, usize)> = Vec::new();
    for rule in rules {
        let known = functions
            .iter_mut()
            .find(|(first, _)| first.module == rule.module && first.function == rule.function);
        match known {
            Some((_, more)) => *more += 1,
            None => functions.push((rule, 0)),
        }
    }
    for (rule, more) in functions.iter().take(SHOWN_FUNCTIONS) {
        let module = if rule.module.is_empty() {
            String::new()
        } else {
            format!("module `{}`, ", rule.module)
        };
        let more = match more {
            0 => String::new(),
            more => format!(" (and {more} more)"),
        };
        eprintln!(
            "  {module}`{}`, line {}: {}{more}",
            rule.function, rule.line, rule.message
        );
    }
    if functions.len() > SHOWN_FUNCTIONS {
        eprintln!("  and {} more functions", functions.len() - SHOWN_FUNCTIONS);
    }
}

/// Says that the build kept every check because the solver failed.
pub(super) fn report_kept(error: &Diagnostic, format: DiagnosticFormat) {
    if format == DiagnosticFormat::Human {
        eprintln!(
            "aura: every run-time check is kept, because {}",
            error.message
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn flags_are_taken_and_contradict_each_other() {
        assert_eq!(
            take_choice(args(&["-o", "out", "main.au"])),
            Ok((Choice::Default, args(&["-o", "out", "main.au"])))
        );
        assert_eq!(
            take_choice(args(&["--keep-proved-checks", "main.au"])),
            Ok((Choice::Keep, args(&["main.au"])))
        );
        assert_eq!(
            take_choice(args(&["--remove-proved-checks", "--remove-proved-checks"])),
            Ok((Choice::Remove, Vec::new()))
        );
        let error = take_choice(args(&["--remove-proved-checks", "--keep-proved-checks"]));
        assert!(error.unwrap_err().contains("cannot be used together"));
    }

    #[test]
    fn only_a_verified_release_build_removes_checks_by_default() {
        let options = Choice::Default.options(Some(Level::Contracts), false);
        assert_eq!(options.unwrap().passed_level, Some(Level::Contracts));
        assert!(Choice::Default.options(None, false).is_none());
        assert!(Choice::Remove.options(None, false).is_some());
        assert!(Choice::Keep
            .options(Some(Level::Contracts), false)
            .is_none());
        for choice in [Choice::Default, Choice::Remove, Choice::Keep] {
            assert!(choice.options(Some(Level::Contracts), true).is_none());
        }
    }
}
