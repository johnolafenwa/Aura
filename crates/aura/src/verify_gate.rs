//! Verification inside `aura build`, `aura run` and `aura test` (ADR-0224).
//!
//! Before a program is built or run, the verifier proves the checks the
//! package's level asks about, through the proof cache. A function that
//! fails the level stops the command. `--no-verify` skips the step for one
//! command, and the output says so.

use std::path::{Path, PathBuf};

use aura_compiler::diag::{Diagnostic, DiagnosticSeverity};
use aura_compiler::verify::{Level, Options, Report, Setting};

use super::DiagnosticFormat;

/// The flag that skips verification for one command.
pub(super) const NO_VERIFY: &str = "--no-verify";

/// Removes `--no-verify` from the options before a `--`, and says whether
/// it was there.
pub(super) fn take_no_verify(args: Vec<String>) -> (bool, Vec<String>) {
    let end = args
        .iter()
        .position(|argument| argument == "--")
        .unwrap_or(args.len());
    let found = args[..end].iter().any(|argument| argument == NO_VERIFY);
    if !found {
        return (false, args);
    }
    let mut kept = Vec::with_capacity(args.len());
    for (index, argument) in args.into_iter().enumerate() {
        if index < end && argument == NO_VERIFY {
            continue;
        }
        kept.push(argument);
    }
    (true, kept)
}

/// One program to verify: its entry file, and its text when it comes from
/// standard input.
pub(super) struct Entry<'a> {
    pub path: &'a str,
    pub source: &'a str,
    pub from_stdin: bool,
    /// Whether the entry's own functions are verified. A test file's
    /// `assert`s are what the test run checks, so `aura test` verifies
    /// only the package modules a test imports.
    pub gate_self: bool,
}

/// What a passed gate found, for the command's own summary.
pub(super) struct Passed {
    pub level: Level,
    pub checks: usize,
    pub proved: usize,
    pub cached: usize,
}

/// Verifies `entry` at its package's level, and the modules of the same
/// package it imports. Prints any warning; on a function that fails the
/// level, prints the open checks and the diagnostic that stops the
/// command, and exits 1. Returns what passed, or `None` when nothing was
/// verified.
pub(super) fn verify_or_exit(
    entry: &Entry<'_>,
    format: DiagnosticFormat,
    no_verify: bool,
) -> Option<Passed> {
    verify(entry, format, no_verify).unwrap_or_else(|Stopped| std::process::exit(1))
}

/// Verification stopped the command, and has printed why.
#[derive(Debug)]
pub(super) struct Stopped;

/// [`verify_or_exit`], for a command with work to finish before it exits.
pub(super) fn verify(
    entry: &Entry<'_>,
    format: DiagnosticFormat,
    no_verify: bool,
) -> Result<Option<Passed>, Stopped> {
    let warn = |diagnostic: Diagnostic| warn(format, diagnostic);
    if no_verify {
        warn(Diagnostic::coded(
            "AU5153",
            "verification skipped: `--no-verify` was given",
        ));
        return Ok(None);
    }
    let setting = Setting::for_path(Path::new(entry.path)).map_err(|error| {
        super::emit_diagnostic(format, entry.path, entry.source, &error);
        Stopped
    })?;
    if setting.level == Level::Off {
        let manifest = setting
            .manifest
            .as_ref()
            .map_or_else(String::new, |path| format!(" in `{}`", path.display()));
        warn(Diagnostic::coded(
            "AU5153",
            format!("verification skipped: `[verify] level = \"off\"`{manifest}"),
        ));
        return Ok(None);
    }
    let options = Options {
        cache_dir: super::verify_cache_root(),
        notices: format == DiagnosticFormat::Human,
        written_only: setting.level.written_only(),
        engine_without_solver: true,
        cache_undecided: true,
        spec_lints: setting.level.spec_lints(),
        // The lints that ask the solver cost a query per clause; a build
        // leaves them to `aura verify`.
        solver_lints: false,
        ..Options::default()
    };
    let mut stopped: Vec<(String, String, Report)> = Vec::new();
    let mut passed = Passed {
        level: setting.level,
        checks: 0,
        proved: 0,
        cached: 0,
    };
    let mut solver_warned = false;
    let mut pending = vec![(
        PathBuf::from(entry.path),
        entry.from_stdin.then(|| entry.source.to_string()),
    )];
    let mut seen = std::collections::BTreeSet::new();
    let module_root = module_root(Path::new(entry.path), &setting);
    // A filter no function name contains: the entry is compiled only to
    // find the modules it imports.
    let imports_only = Options {
        function_filter: Some("\u{0}".to_string()),
        ..options.clone()
    };
    while let Some((path, text)) = pending.pop() {
        let options = if seen.is_empty() && !entry.gate_self {
            &imports_only
        } else {
            &options
        };
        let result = match &text {
            Some(text) => aura_compiler::verify_path_with_source(&path, text, options),
            None => aura_compiler::verify_path(&path, options),
        };
        let display = path.display().to_string();
        let source = text
            .clone()
            .or_else(|| std::fs::read_to_string(&path).ok())
            .unwrap_or_default();
        let report = match result {
            Ok(report) => report,
            // The verifier cannot follow assembly. At level `contracts` the
            // program builds with a warning; `strict` refuses it.
            Err(error) if error.code == "AU4035" && setting.level != Level::Strict => {
                warn(
                    Diagnostic::coded(
                        "AU5154",
                        format!("`{display}` is not verified: {}", error.message),
                    )
                    .with_note("its checks stay runtime checks"),
                );
                continue;
            }
            // A program that does not compile is reported by the command
            // itself.
            Err(error) if !matches!(error.code.as_ref(), "AU4035" | "AU5103") => {
                if seen.is_empty() {
                    return Ok(None);
                }
                continue;
            }
            Err(error) => {
                super::emit_diagnostic(format, &display, &source, &error);
                return Err(Stopped);
            }
        };
        if report.solver_missing && !solver_warned {
            solver_warned = true;
            warn(
                Diagnostic::coded(
                    "AU5152",
                    "no SMT solver found: checks the built-in engine cannot prove stay runtime checks",
                )
                .with_note(
                    "Aura looks in the `solver` folder next to the `aura` executable, then on PATH; install Z3, or set AURA_SMT_SOLVER to its path",
                ),
            );
        }
        seen.insert(path.clone());
        if let Some(root) = &module_root {
            for module in &report.unchecked_modules {
                let candidate = root.join(format!("{}.au", module.replace('.', "/")));
                if candidate.is_file() && !seen.contains(&candidate) {
                    seen.insert(candidate.clone());
                    pending.push((candidate, None));
                }
            }
        }
        passed.checks += report.obligations.len();
        passed.proved += report.proved();
        passed.cached += report.cached;
        if !report.solver_missing && setting.level.stops_report(&report) {
            stopped.push((display, source, report));
        }
    }
    if stopped.is_empty() {
        return Ok(Some(passed));
    }
    let mut functions = Vec::new();
    let mut lints = 0;
    let mut diagnostics = Vec::new();
    for (display, source, report) in &stopped {
        for diagnostic in report.diagnostics() {
            diagnostics.push((display.as_str(), source.as_str(), diagnostic));
        }
        functions.extend(setting.level.stopping(report));
        lints += report.lint_errors();
    }
    let (first_path, first_source, _) = &stopped[0];
    let summary = aura_compiler::verify::stopped(setting.level, &functions, lints);
    match format {
        DiagnosticFormat::Human => {
            for (path, source, diagnostic) in &diagnostics {
                eprintln!("{}", super::render_error(path, source, diagnostic));
            }
            eprintln!(
                "{}",
                super::render_error(first_path, first_source, &summary)
            );
        }
        DiagnosticFormat::Json => {
            let mut structured: Vec<_> = diagnostics
                .iter()
                .map(|(path, _, diagnostic)| diagnostic.structured(path))
                .collect();
            structured.push(summary.structured(first_path));
            super::source_diagnostics::json_outcome(
                serde_json::json!({ "schema_version": 1, "diagnostics": structured }),
            );
        }
    }
    Err(Stopped)
}

/// Prints `diagnostic` as a warning: one line and its notes.
fn warn(format: DiagnosticFormat, mut diagnostic: Diagnostic) {
    diagnostic.severity = DiagnosticSeverity::Warning;
    match format {
        DiagnosticFormat::Human => {
            let mut text = format!("warning[{}]: {}", diagnostic.code, diagnostic.message);
            for note in &diagnostic.notes {
                text.push_str(&format!("\n  = note: {note}"));
            }
            eprintln!("{text}");
        }
        // A JSON run writes one document to standard error, which belongs
        // to the program's own outcome; the warning shows in human output.
        DiagnosticFormat::Json => {}
    }
}

/// The directory imported module names resolve against: the package's
/// source root, or the entry's own directory outside a package.
fn module_root(entry: &Path, setting: &Setting) -> Option<PathBuf> {
    match &setting.manifest {
        Some(manifest) => manifest
            .parent()
            .map(aura_compiler::verify::package_source_root),
        None => entry.parent().map(|dir| {
            if dir.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                dir.to_path_buf()
            }
        }),
    }
}

/// The line `aura build` prints after a gate that verified something.
pub(super) fn summary(passed: &Passed) -> Option<String> {
    if passed.checks == 0 {
        return None;
    }
    let cached = match passed.cached {
        0 => String::new(),
        count => format!(", {count} functions from the proof cache"),
    };
    Some(format!(
        "aura: proved {} of {} checks at level `{}`{cached}",
        passed.proved,
        passed.checks,
        passed.level.name()
    ))
}
