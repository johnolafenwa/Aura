//! Source diagnostics for commands that accept a single entry file.
use super::{emit_diagnostics, print_usage_and_exit, write_stdout, DiagnosticFormat, Input};
use aura_compiler::diag::{Diagnostic, DiagnosticSeverity, StructuredDiagnostic};
use serde_json::{json, Value};
use std::path::Path;
use std::process;
use std::sync::OnceLock;

pub(super) struct Options {
    pub(super) max_errors: usize,
    deny: bool,
    fix: bool,
}

impl Options {
    pub(super) fn take(command: &str, args: Vec<String>) -> (Self, Vec<String>) {
        let mut options = Self {
            max_errors: 50,
            deny: false,
            fix: false,
        };
        let mut remaining = Vec::new();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--" => {
                    remaining.push(arg);
                    remaining.extend(args);
                    break;
                }
                "--max-errors" => {
                    options.max_errors = args
                        .next()
                        .and_then(|value| value.parse().ok())
                        .filter(|limit| *limit > 0)
                        .unwrap_or_else(|| print_usage_and_exit(2))
                }
                "--deny-warnings" => options.deny = true,
                "--fix" if command == "check" => options.fix = true,
                _ => remaining.push(arg),
            }
        }
        if options.fix && remaining.iter().any(|arg| arg == "--all-targets") {
            eprintln!("aura check --fix requires a single target");
            process::exit(2);
        }
        (options, remaining)
    }

    pub(super) fn collect(&self, input: &Input) -> Vec<Diagnostic> {
        aura_compiler::source_diagnostics(
            Path::new(&input.path),
            &input.source,
            self.max_errors,
            self.deny,
        )
    }

    pub(super) fn check(&self, input: &mut Input, format: DiagnosticFormat) -> Vec<Diagnostic> {
        if self.fix && input.from_stdin {
            eprintln!("aura check --fix requires a file");
            process::exit(2);
        }
        let mut diagnostics = self.collect(input);
        if self.fix {
            let path = Path::new(&input.path);
            let entry = aura_compiler::host_path::canonicalize(path).ok();
            let local: Vec<_> = diagnostics
                .iter()
                .filter(|diagnostic| {
                    diagnostic.render_path.as_deref().is_none_or(|other| {
                        Path::new(other) == path || entry.as_deref() == Some(Path::new(other))
                    })
                })
                .cloned()
                .collect();
            let fixed = aura_compiler::apply_fixes(&input.source, &local);
            if fixed != input.source {
                if let Err(error) = replace_source(path, &input.source, &fixed) {
                    super::emit_diagnostic(
                        format,
                        &input.path,
                        &input.source,
                        &Diagnostic::new(format!("could not apply fixes: {error}")),
                    );
                    process::exit(1);
                }
                input.source = fixed;
                diagnostics = self.collect(input);
            }
        }
        stop_on_errors(input, format, diagnostics)
    }

    pub(super) fn before_build(&self, input: &Input, format: DiagnosticFormat) {
        let warnings = stop_on_errors(input, format, self.collect(input));
        if !warnings.is_empty() {
            match format {
                DiagnosticFormat::Human => {
                    emit_diagnostics(format, &input.path, &input.source, warnings)
                }
                DiagnosticFormat::Json => {
                    let _ = WARNINGS.set(
                        warnings
                            .iter()
                            .map(|warning| warning.structured(&input.path))
                            .collect(),
                    );
                }
            }
        }
    }
}

fn replace_source(path: &Path, original: &str, fixed: &str) -> std::io::Result<()> {
    if std::fs::read_to_string(path)? != original {
        return Err(std::io::Error::other("source changed during checking"));
    }
    std::fs::write(path, fixed)
}

pub(super) fn stop_on_errors(
    input: &Input,
    format: DiagnosticFormat,
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    if diagnostics
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        emit_diagnostics(format, &input.path, &input.source, diagnostics);
        process::exit(1);
    }
    diagnostics
}

pub(super) fn success(input: &Input, format: DiagnosticFormat, warnings: Vec<Diagnostic>) {
    match format {
        DiagnosticFormat::Human => {
            emit_diagnostics(format, &input.path, &input.source, warnings);
            write_stdout("ok\n");
        }
        DiagnosticFormat::Json => {
            let diagnostics: Vec<_> = warnings.iter().map(|d| d.structured(&input.path)).collect();
            write_stdout(&format!(
                "{}\n",
                json!({"schema_version":1,"diagnostics":diagnostics})
            ));
        }
    }
}

// A JSON run has one stderr document, including on a runtime trap. Hold
// warnings until the outcome is known. Each process runs one command.
static WARNINGS: OnceLock<Vec<StructuredDiagnostic>> = OnceLock::new();

pub(super) fn json_outcome(mut report: Value) {
    if let Some(warnings) = WARNINGS.get() {
        let mut diagnostics = serde_json::to_value(warnings).unwrap();
        if let Some(errors) = report["diagnostics"].as_array_mut() {
            diagnostics.as_array_mut().unwrap().append(errors);
        }
        report["diagnostics"] = diagnostics;
    }
    if !report.is_null() {
        if report.get("schema_version").is_none() {
            report["schema_version"] = json!(1);
        }
        eprintln!("{report}");
    }
}
