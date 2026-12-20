//! `aura lint` (ADR-0303): runs the lint rules over source files and
//! reports every finding, as text or as one JSON document.

use std::fs;
use std::path::{Path, PathBuf};

use aura_compiler::diag::DiagnosticSeverity;
use aura_compiler::lint::{self, LintLevel, LintSettings};
use aura_compiler::Diagnostic;

use crate::{collect_aura_source_paths, render_error, write_stdout, DiagnosticFormat};

/// A command-line level change, applied after the package's `[lint]`.
struct Override {
    name: String,
    level: LintLevel,
}

struct Options {
    format: DiagnosticFormat,
    fix: bool,
    overrides: Vec<Override>,
    inputs: Vec<PathBuf>,
    list: bool,
}

fn usage_error(message: &str) -> i32 {
    eprintln!("aura lint: {message}");
    eprintln!(
        "usage: aura lint [--format human|json] [--fix] [--allow <rule>] [--warn <rule>] [--deny <rule>] [--rules] [path ...]"
    );
    2
}

fn parse(args: Vec<String>) -> Result<Options, i32> {
    let mut options = Options {
        format: DiagnosticFormat::Human,
        fix: false,
        overrides: Vec::new(),
        inputs: Vec::new(),
        list: false,
    };
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        let level = match argument.as_str() {
            "--allow" | "-A" => Some(LintLevel::Allow),
            "--warn" | "-W" => Some(LintLevel::Warn),
            "--deny" | "-D" => Some(LintLevel::Deny),
            _ => None,
        };
        if let Some(level) = level {
            let Some(name) = args.next() else {
                return Err(usage_error(&format!("`{argument}` needs a rule name")));
            };
            for name in name
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                if !matches!(name, "all" | "warnings") && lint::lint_rule(name).is_none() {
                    let error = LintSettings::default()
                        .set(name, level)
                        .expect_err("an unknown rule is refused");
                    eprintln!("{}", render_error("<command line>", "", &error));
                    return Err(2);
                }
                options.overrides.push(Override {
                    name: name.to_string(),
                    level,
                });
            }
            continue;
        }
        match argument.as_str() {
            "--format" => {
                options.format = match args.next().as_deref() {
                    Some("human") => DiagnosticFormat::Human,
                    Some("json") => DiagnosticFormat::Json,
                    _ => return Err(usage_error("`--format` takes `human` or `json`")),
                }
            }
            "--fix" => options.fix = true,
            "--rules" => options.list = true,
            "--" => options.inputs.extend(args.by_ref().map(PathBuf::from)),
            _ if argument.starts_with('-') => {
                return Err(usage_error(&format!("unknown option `{argument}`")))
            }
            _ => options.inputs.push(PathBuf::from(argument)),
        }
    }
    Ok(options)
}

/// Prints each rule with its code, default level and summary.
fn list_rules(format: DiagnosticFormat) {
    match format {
        DiagnosticFormat::Human => {
            let mut text = String::new();
            for rule in lint::LINT_RULES {
                text.push_str(&format!(
                    "{}  {:<24} {:<5}  {}\n",
                    rule.code,
                    rule.name,
                    rule.default.name(),
                    rule.summary
                ));
            }
            write_stdout(&text);
        }
        DiagnosticFormat::Json => {
            let rules = lint::LINT_RULES
                .iter()
                .map(|rule| {
                    serde_json::json!({
                        "code": rule.code,
                        "name": rule.name,
                        "default": rule.default.name(),
                        "summary": rule.summary,
                    })
                })
                .collect::<Vec<_>>();
            write_stdout(&format!(
                "{}\n",
                serde_json::json!({"schema_version": 1, "rules": rules})
            ));
        }
    }
}

/// The settings for `path`: its package's `[lint]` section, then the
/// command line.
fn settings_for(path: &Path, overrides: &[Override]) -> Result<LintSettings, Diagnostic> {
    let mut settings = LintSettings::for_path(path)?;
    for change in overrides {
        settings.set(&change.name, change.level)?;
    }
    Ok(settings)
}

/// Runs `aura lint` and returns its exit status: 0 when nothing is an
/// error, 1 when a file does not check or a rule set to `deny` fires, and
/// 2 for a usage error.
pub fn run(args: Vec<String>) -> i32 {
    let options = match parse(args) {
        Ok(options) => options,
        Err(status) => return status,
    };
    if options.list {
        list_rules(options.format);
        return 0;
    }
    let inputs = if options.inputs.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        options.inputs.clone()
    };
    let paths = match collect_aura_source_paths(&inputs) {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    let mut reports: Vec<(String, String, Vec<Diagnostic>)> = Vec::new();
    let mut fixed_total = 0usize;
    for path in &paths {
        let display = path.display().to_string();
        let mut source = match fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("failed to read `{display}`: {error}");
                return 1;
            }
        };
        let settings = match settings_for(path, &options.overrides) {
            Ok(settings) => settings,
            Err(error) => {
                reports.push((display, String::new(), vec![error]));
                continue;
            }
        };
        let mut findings = lint::lint_path_source(path, &source, &settings);
        if options.fix {
            // Each pass can expose more, such as a `pass` left alone by a
            // removed statement; stop when nothing changes.
            for _ in 0..4 {
                let Some(fixed) = lint::apply_fixes(&source, &findings) else {
                    break;
                };
                if fixed == source {
                    break;
                }
                let before = findings.len();
                let after = lint::lint_path_source(path, &fixed, &settings);
                if after.iter().any(|finding| {
                    finding.severity == DiagnosticSeverity::Error
                        && lint::lint_rule(&finding.code).is_none()
                }) {
                    // A fix that breaks the program is not applied.
                    break;
                }
                if let Err(error) = fs::write(path, &fixed) {
                    eprintln!("failed to write `{display}`: {error}");
                    return 1;
                }
                fixed_total += before.saturating_sub(after.len());
                source = fixed;
                findings = after;
            }
        }
        reports.push((display, source, findings));
    }
    let warnings = reports
        .iter()
        .flat_map(|(_, _, findings)| findings)
        .filter(|finding| finding.severity != DiagnosticSeverity::Error)
        .count();
    let errors = reports
        .iter()
        .flat_map(|(_, _, findings)| findings)
        .filter(|finding| finding.severity == DiagnosticSeverity::Error)
        .count();
    match options.format {
        DiagnosticFormat::Human => {
            let mut text = String::new();
            for (path, source, findings) in &reports {
                for finding in findings {
                    text.push_str(&render_error(path, source, finding));
                    text.push_str("\n\n");
                }
            }
            if fixed_total > 0 {
                text.push_str(&format!(
                    "fixed {fixed_total} {}\n",
                    plural(fixed_total, "problem")
                ));
            }
            if warnings == 0 && errors == 0 {
                text.push_str("ok\n");
            } else {
                text.push_str(&format!(
                    "{} {}, {} {} in {} {}\n",
                    warnings,
                    plural(warnings, "warning"),
                    errors,
                    plural(errors, "error"),
                    paths.len(),
                    plural(paths.len(), "file")
                ));
            }
            write_stdout(&text);
        }
        DiagnosticFormat::Json => {
            let diagnostics = reports
                .iter()
                .flat_map(|(path, _, findings)| {
                    findings.iter().map(move |finding| {
                        let mut value = serde_json::to_value(finding.structured(path))
                            .unwrap_or(serde_json::Value::Null);
                        if let (Some(object), Some(rule)) =
                            (value.as_object_mut(), lint::lint_rule(&finding.code))
                        {
                            object.insert("rule".to_string(), rule.name.into());
                        }
                        value
                    })
                })
                .collect::<Vec<_>>();
            write_stdout(&format!(
                "{}\n",
                serde_json::json!({
                    "schema_version": 1,
                    "diagnostics": diagnostics,
                    "summary": {
                        "files": paths.len(),
                        "warnings": warnings,
                        "errors": errors,
                        "fixed": fixed_total,
                    },
                })
            ));
        }
    }
    i32::from(errors > 0)
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        word.to_string()
    } else {
        format!("{word}s")
    }
}
