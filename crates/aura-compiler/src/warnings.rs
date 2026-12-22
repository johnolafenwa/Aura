//! Compiler warnings for a checked module. A recovered statement can hide
//! reads, so unused-name diagnostics require the original checked program.
use std::collections::BTreeSet;
use std::path::Path;

use crate::analysis::{AnalysisOccurrence, AnalysisRange};
use crate::ast::{ImportKind, Item, Stmt};
use crate::diag::{Diagnostic, DiagnosticSeverity, Span};
use crate::lexer::TokenKind;
use crate::{ModuleLoader, Program};

/// Report warnings for the entry source and checked modules in its package.
/// This read-only pass does not update a package lockfile.
pub fn source_warnings(path: &Path, source: &str) -> Vec<Diagnostic> {
    let Ok(mut loader) = ModuleLoader::new_with_source(path, Some(source)) else {
        return Vec::new();
    };
    let _ = loader.load_program_with_source(path, source);
    loader_warnings(&loader, path, source)
}

pub(crate) fn loader_warnings(
    loader: &ModuleLoader,
    entry: &Path,
    source: &str,
) -> Vec<Diagnostic> {
    let entry = crate::absolutize(entry);
    let mut warnings = Vec::new();
    let mut modules = loader.cache.iter().collect::<Vec<_>>();
    modules.sort_by_key(|(path, _)| *path);
    for (path, loaded) in modules {
        let imported = path != &entry;
        let contents;
        let text = if imported {
            if !path.starts_with(&loader.package_root) {
                continue;
            }
            let Ok(file) = crate::read_source_file(path) else {
                continue;
            };
            contents = file;
            &contents
        } else {
            source
        };
        let program = &loaded.program;
        let analysis = crate::analyze_program(text, program);
        // A rule the package's `[lint]` table turns off stays off here.
        // A bad table is `aura lint`'s to report.
        let settings = crate::lint::LintSettings::for_path(path).unwrap_or_default();
        for diagnostic in checked_warnings(text, program, &analysis.occurrences)
            .into_iter()
            .filter(|warning| {
                crate::lint::lint_rule(&warning.code)
                    .is_none_or(|rule| settings.level(rule.code) != crate::lint::LintLevel::Allow)
            })
        {
            warnings.push(if imported {
                diagnostic.with_render_context(path.display().to_string(), text.to_owned())
            } else {
                diagnostic
            });
        }
    }
    warnings
}

pub(crate) fn checked_warnings(
    source: &str,
    program: &Program,
    occurrences: &[AnalysisOccurrence],
) -> Vec<Diagnostic> {
    let lines = source.lines().collect::<Vec<_>>();
    let mut warnings = unused_binding_warnings(&lines, occurrences);
    let module = &program.module;
    unused_imports(source, program, &mut warnings);
    unreachable_statements(&module.top_level_stmts, &mut warnings);
    for item in &module.items {
        let functions = match item {
            Item::Class(class) => &class.methods[..],
            Item::Impl(implementation) => &implementation.methods,
            Item::Trait(decl) => &decl.methods,
            Item::Function(function) => std::slice::from_ref(function),
            _ => continue,
        };
        for function in functions {
            unreachable_statements(&function.body, &mut warnings);
        }
    }
    // `# allow(CODE)`, and the lint's `# aura: allow(rule)` and `@allow`,
    // since each of these warnings is also a lint rule.
    let suppressions = crate::lint::Suppressions::new(&lines, module);
    warnings.retain(|warning| {
        let span = warning.span.unwrap();
        let Some(line) = lines.get(span.line.saturating_sub(1)) else {
            return false;
        };
        let commented = line
            .trim_end()
            .ends_with(&format!("# allow({})", warning.code));
        !commented
            && !crate::lint::lint_rule(&warning.code)
                .is_some_and(|rule| suppressions.allows(rule, span.line))
    });
    warnings.sort_by_key(|warning| {
        let span = warning.span.unwrap();
        (span.line, span.column)
    });
    warnings.dedup();
    warnings
}

/// Count identifier tokens outside import declarations. This includes types
/// and contract terms absent from the editor's occurrence list. A possible
/// use in an interpolated string is enough to keep an import.
fn unused_imports(source: &str, program: &Program, warnings: &mut Vec<Diagnostic>) {
    let module = &program.module;
    if module.imports.is_empty() {
        return;
    }
    let Ok(tokens) = crate::lexer::lex(source) else {
        return;
    };
    let mut used = BTreeSet::new();
    let mut importing = false;
    for token in &tokens {
        match &token.kind {
            TokenKind::KwFrom | TokenKind::KwImport => importing = true,
            TokenKind::Newline => importing = false,
            TokenKind::Identifier(name) if !importing => {
                used.insert(name.as_str());
            }
            TokenKind::FStringLiteral(text) => {
                used.extend(text.split(|c: char| c != '_' && !c.is_alphanumeric()));
            }
            _ => {}
        }
    }
    let mut check = |name: &str, span: Span| {
        // A method can use its trait without spelling the trait's local alias.
        let method_used = program.traits.get(name).is_some_and(|info| {
            info.methods
                .keys()
                .any(|method| used.contains(method.as_str()))
        });
        if !name.starts_with('_') && !used.contains(name) && !method_used {
            warnings.push(
                Diagnostic::coded_at("AU2200", span, format!("unused import `{name}`"))
                    .with_severity(DiagnosticSeverity::Warning)
                    .with_help("remove the import if the module is not needed"),
            );
        }
    };
    for import in &module.imports {
        match &import.kind {
            ImportKind::Module { path, alias } => {
                // Raw pointer operations use the memory API through the
                // pointer receiver without qualifying each call with mem.
                if path != &["mem"] || !program.type_definitions.uses_raw_pointer.get() {
                    check(alias.as_ref().unwrap_or(&path[0]), import.span);
                }
            }
            ImportKind::From { names, .. } => {
                for name in names {
                    check(name.alias.as_ref().unwrap_or(&name.name), name.span);
                }
            }
        }
    }
}

/// Report just the first unreachable statement in a suite. Visit every
/// branch even when an earlier branch falls through.
fn unreachable_statements(body: &[Stmt], warnings: &mut Vec<Diagnostic>) -> bool {
    let mut stops = false;
    for stmt in body {
        if stops {
            let span = crate::sema::statement_span(stmt);
            if span.column == span.written().column {
                warnings.push(
                    Diagnostic::coded_at("AU2201", span, "unreachable statement")
                        .with_severity(DiagnosticSeverity::Warning)
                        .with_help("move this statement before the exit or remove it"),
                );
            }
            break;
        }
        stops = match stmt {
            Stmt::Return(_) | Stmt::Break(_) | Stmt::Continue(_) => true,
            Stmt::Assert(assertion) => assertion.todo,
            Stmt::If(branches) => {
                let mut all = true;
                for branch in &branches.branches {
                    all &= unreachable_statements(&branch.body, warnings);
                }
                branches
                    .else_body
                    .as_ref()
                    .is_some_and(|body| unreachable_statements(body, warnings))
                    && all
            }
            Stmt::Match(matching) => {
                let mut all = true;
                for arm in &matching.arms {
                    all &= unreachable_statements(&arm.body, warnings);
                }
                all
            }
            Stmt::For(loop_) => {
                unreachable_statements(&loop_.body, warnings);
                false
            }
            Stmt::While(loop_) => {
                unreachable_statements(&loop_.body, warnings);
                false
            }
            Stmt::With(with) => unreachable_statements(&with.body, warnings),
            _ => false,
        };
    }
    stops
}

/// `AU5001` warnings for locals that nothing reads. They are computed only
/// for a program that checks, since a replaced statement hides its uses. A
/// name that starts with `_` is unused on purpose, and a `with` binding holds
/// its resource open.
fn unused_binding_warnings(lines: &[&str], occurrences: &[AnalysisOccurrence]) -> Vec<Diagnostic> {
    let same_place = |occurrence: &AnalysisOccurrence, range: &AnalysisRange| {
        occurrence.line == range.line
            && occurrence.start_character == range.start_character
            && occurrence.end_character == range.end_character
    };
    let mut warnings = Vec::new();
    let mut reported = BTreeSet::new();
    let reads = occurrences
        .iter()
        .filter_map(|occurrence| {
            let definition = occurrence.definition.as_ref()?;
            (!same_place(occurrence, definition)).then_some((
                definition.file_path.as_deref(),
                definition.line,
                definition.start_character,
            ))
        })
        .collect::<BTreeSet<_>>();
    for occurrence in occurrences {
        let Some(definition) = &occurrence.definition else {
            continue;
        };
        // Lowering can attach a generated local to a yield or loop span.
        // Only report a binding whose name is present at that exact range.
        let Some((name, _)) = occurrence
            .hover
            .strip_prefix("```aura\nbinding ")
            .or_else(|| occurrence.hover.strip_prefix("```aura\nlocal "))
            .and_then(|label| label.split_once(": "))
        else {
            continue;
        };
        let written = lines
            .get(occurrence.line)
            .and_then(|text| text.get(occurrence.start_character..occurrence.end_character));
        if written != Some(name)
            || !same_place(occurrence, definition)
            || !reported.insert((
                definition.file_path.clone(),
                definition.line,
                definition.start_character,
            ))
        {
            continue;
        }
        // A `with` binding keeps its resource open for the block even unread.
        let with_binding = lines
            .get(occurrence.line)
            .is_some_and(|text| text.trim_start().starts_with("with "));
        if name.is_empty() || name.starts_with('_') || with_binding {
            continue;
        }
        if !reads.contains(&(
            definition.file_path.as_deref(),
            definition.line,
            definition.start_character,
        )) {
            let start = Span::new(occurrence.line + 1, occurrence.start_character + 1);
            let mut warning =
                Diagnostic::coded_at("AU5001", start, format!("local `{name}` is never read"))
                    .with_severity(DiagnosticSeverity::Warning)
                    .with_help(format!(
                        "remove it, or rename it to `_{name}` if it is unused on purpose"
                    ));
            // Only a plain assignment can turn into a discard while keeping
            // the initializer's original typing and evaluation.
            let line = lines[occurrence.line];
            if line[..occurrence.start_character].trim().is_empty()
                && line[occurrence.end_character..]
                    .trim_start()
                    .starts_with('=')
            {
                warning = warning.with_edit(
                    start,
                    Span::new(start.line, occurrence.end_character + 1),
                    "_",
                );
            }
            warnings.push(warning);
        }
    }
    warnings
}
