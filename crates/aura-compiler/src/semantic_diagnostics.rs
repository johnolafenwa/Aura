//! Source diagnostics for a complete package. A loader in this mode can
//! retain signatures from invalid modules. Only its reports may escape.

use super::{ast, Diagnostic, ImportKind, ImportedBinding, ModuleLoader, Program};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct Reports {
    pub(super) limit: usize,
    pub(super) errors: Vec<Diagnostic>,
    failed: BTreeSet<PathBuf>,
}

impl Reports {
    pub(super) fn push(&mut self, mut error: Diagnostic, path: &Path, source: &str) {
        self.failed.insert(path.to_owned());
        if error.render_path.is_none() {
            error = error.with_render_context(path.display().to_string(), source);
        }
        let key = |d: &Diagnostic| d.span.map(|span| (span.line, span.written().column));
        let index = self.errors.partition_point(|existing| {
            (&existing.render_path, key(existing)) <= (&error.render_path, key(&error))
        });
        if index < self.limit && !self.errors[..index].contains(&error) {
            self.errors.insert(index, error);
            self.errors.truncate(self.limit);
        }
    }
}

/// Check a source overlay and all modules in its package, without writing
/// a lockfile or exposing a partially checked program.
pub fn semantic_diagnostics(path: &Path, source: &str, max_errors: usize) -> Vec<Diagnostic> {
    collect(path, source, max_errors, false)
}

/// The package directory in which a fix may edit sibling modules.
/// Outside a manifest, only the file named by the user can be edited.
pub fn fix_source_root(entry: &Path) -> Option<PathBuf> {
    super::PackageGraph::discover_for_entry(&super::absolutize(entry))
        .ok()
        .flatten()
        .map(|graph| graph.root_source_root)
}

/// Collect source errors and warnings without writing a lockfile. Apply the
/// package policy after recovery so warning denial cannot change type checking.
pub fn source_diagnostics(
    path: &Path,
    source: &str,
    max_errors: usize,
    deny: bool,
) -> Vec<Diagnostic> {
    let mut diagnostics = collect(path, source, max_errors, true);
    let deny = deny || crate::deny_warnings(path);
    let mut errors = 0;
    diagnostics.retain_mut(|diagnostic| {
        use crate::diag::DiagnosticSeverity::{Error, Warning};
        if deny && diagnostic.severity == Warning {
            diagnostic.severity = Error;
        }
        if diagnostic.severity == Error {
            errors += 1;
            if errors > max_errors {
                return false;
            }
        }
        let text = diagnostic.render_source.take();
        crate::suggest_fixes(text.as_deref().unwrap_or(source), diagnostic);
        diagnostic.render_source = text;
        true
    });
    diagnostics
}

fn collect(path: &Path, source: &str, max_errors: usize, warnings: bool) -> Vec<Diagnostic> {
    if max_errors == 0 {
        return Vec::new();
    }
    let mut loader = match ModuleLoader::new_with_source(path, Some(source)) {
        Ok(loader) => loader,
        Err(error) => return vec![error],
    };
    loader.diagnostics = Some(Reports {
        limit: max_errors,
        errors: Vec::new(),
        failed: BTreeSet::new(),
    });
    let entry = super::absolutize(path);
    loader.collect_file(&entry, source);
    let mut roots = vec![entry.clone()];
    if loader.package_graph.is_some() {
        let mut files = BTreeSet::new();
        if let Err(error) = package_files(&loader.package_root, &mut files) {
            loader
                .reports()
                .push(Diagnostic::new(error.to_string()), path, source);
        }
        for file in files {
            if file == entry || loader.cache.contains_key(&file) {
                continue;
            }
            match super::read_source_file(&file) {
                Ok(text) => {
                    loader.collect_file(&file, &text);
                    roots.push(file);
                }
                Err(error) => loader
                    .reports()
                    .push(Diagnostic::new(error.to_string()), &file, ""),
            }
        }
    }
    // Constant evaluation may lower expressions to MIR. Wait until every
    // module has passed, including files not imported by the entry point.
    if loader.reports().errors.is_empty() {
        let _config = loader.package_config();
        for root in roots {
            let mut program = Program::clone(&loader.cache[&root].program);
            if let Err(error) = loader.prepare_entry(&root, &mut program) {
                if root == entry {
                    loader.reports().push(error, &root, source);
                } else {
                    let text = super::read_source_file(&root).unwrap_or_default();
                    loader.reports().push(error, &root, &text);
                }
                break;
            }
        }
    }
    let reports = loader.diagnostics.take().unwrap();
    let mut diagnostics = reports.errors;
    if warnings {
        // A recovered statement can hide a read. Only lint intact modules,
        // including when the error cap hid a later module's diagnostics.
        loader
            .cache
            .retain(|path, _| !reports.failed.contains(path));
        diagnostics.extend(crate::warnings::loader_warnings(&loader, path, source));
        diagnostics.sort_by(|a, b| {
            let file_a = a.render_path.as_deref().map(Path::new).unwrap_or(&entry);
            let file_b = b.render_path.as_deref().map(Path::new).unwrap_or(&entry);
            let position = |d: &Diagnostic| d.span.map(|s| (s.line, s.written().column));
            file_a
                .cmp(file_b)
                .then_with(|| position(a).cmp(&position(b)))
        });
    }
    diagnostics
}

fn package_files(root: &Path, files: &mut BTreeSet<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            package_files(&entry.path(), files)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "au") {
            files.insert(entry.path());
        }
    }
    Ok(())
}

impl ModuleLoader {
    fn reports(&mut self) -> &mut Reports {
        self.diagnostics.as_mut().expect("diagnostic loader")
    }

    fn collect_file(&mut self, path: &Path, source: &str) {
        if let Err(error) = self.load_program_with_source(path, source) {
            self.reports().push(error, path, source);
            self.stack.clear();
        }
    }

    pub(super) fn collect_imports(
        &mut self,
        module: &ast::Module,
        path: &Path,
        source: &str,
        poisoned: &mut BTreeSet<String>,
    ) -> BTreeMap<String, ImportedBinding> {
        let mut bindings = BTreeMap::new();
        let depth = self.stack.len();
        let unread = self.unread_local_modules(module, path);
        for import in &module.imports {
            if let Err(error) =
                self.resolve_import_set(std::slice::from_ref(import), path, &mut bindings)
            {
                self.stack.truncate(depth);
                let error = crate::explain_unread_modules(error, &unread);
                self.reports().push(error, path, source);
                match &import.kind {
                    ImportKind::Module { path, alias } => {
                        poisoned.insert(alias.as_ref().unwrap_or(&path[0]).clone());
                    }
                    ImportKind::From { names, .. } => {
                        poisoned.extend(
                            names
                                .iter()
                                .map(|item| item.alias.as_ref().unwrap_or(&item.name).clone()),
                        );
                    }
                }
            }
        }
        bindings
    }
}
