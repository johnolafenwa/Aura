//! Builtin modules with an Aura-source part.
//!
//! Most builtin module members are host functions and enums declared in
//! `builtin_modules`. A module listed here also has public items written in
//! Aura under `std/`. The compiler checks that source as the module itself,
//! with the host part imported under the module's own name, and merges its
//! exports into the namespace that `import` binds. Its functions, classes,
//! and implementations then lower like any imported module's.

use crate::ast::ImportKind;
use crate::builtin_modules::builtin_module_namespace;
use crate::sema::{ModuleContext, ModuleNamespace};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

const JSON_SOURCE: &str = include_str!("../std/json.au");
const COLLECTIONS_SOURCE: &str = include_str!("../std/collections.au");
const ITER_SOURCE: &str = include_str!("../std/iter.au");
const PRELUDE_SOURCE: &str = include_str!("../std/prelude.au");
const SIMD_SOURCE: &str = include_str!("../std/simd.au");
const REGEX_SOURCE: &str = include_str!("../std/regex.au");
const TIME_SOURCE: &str = include_str!("../std/time.au");
const HTTP_SOURCE: &str = include_str!("../std/http.au");
const NUMBERS_SOURCE: &str = include_str!("../std/numbers.au");
const TENSOR_SOURCE: &str = include_str!("../std/tensor.au");
const SYNC_SOURCE: &str = include_str!("../std/sync.au");
const CONTROL_SOURCE: &str = include_str!("../std/control.au");
const SANDBOX_SOURCE: &str = include_str!("../std/sandbox.au");
const IMAGE_SOURCE: &str = include_str!("../std/image.au");
const TZ_SOURCE: &str = include_str!("../std/tz.au");
const FS_SOURCE: &str = include_str!("../std/fs.au");
const SQLITE_SOURCE: &str = include_str!("../std/sqlite.au");
const ZIP_SOURCE: &str = include_str!("../std/zip.au");
const TAR_SOURCE: &str = include_str!("../std/tar.au");

pub(crate) fn module_source(name: &str) -> Option<&'static str> {
    match name {
        "mem" => crate::freestanding_check_target().map(crate::hardware::source),
        "json" => Some(JSON_SOURCE),
        "iter" => Some(ITER_SOURCE),
        "collections" => Some(COLLECTIONS_SOURCE),
        "prelude" => Some(PRELUDE_SOURCE),
        "csv" => Some(include_str!("../std/csv.au")),
        "simd" => Some(SIMD_SOURCE),
        "regex" => Some(REGEX_SOURCE),
        "time" => Some(TIME_SOURCE),
        "http" => Some(HTTP_SOURCE),
        "tensor" => Some(TENSOR_SOURCE),
        "sync" => Some(SYNC_SOURCE),
        "control" => Some(CONTROL_SOURCE),
        "sandbox" => Some(SANDBOX_SOURCE),
        "crypto" => Some(include_str!("../std/crypto.au")),
        "image" => Some(IMAGE_SOURCE),
        "numbers" => Some(NUMBERS_SOURCE),
        "tz" => Some(TZ_SOURCE),
        "fs" => Some(FS_SOURCE),
        "sqlite" => Some(SQLITE_SOURCE),
        "zip" => Some(ZIP_SOURCE),
        "tar" => Some(TAR_SOURCE),
        "zstd" => Some(include_str!("../std/zstd.au")),
        "xml" => Some(include_str!("../std/xml.au")),
        "toml" => Some(include_str!("../std/toml.au")),
        _ => None,
    }
}

/// Whether the builtin module at `path` has an Aura-source part.
pub(crate) fn has_source_part(path: &[String]) -> bool {
    matches!(path, [name] if module_source(name).is_some())
}

/// Source modules and the target-specific namespace are materialized on import.
pub(crate) fn needs_registry_entry(path: &[String]) -> bool {
    has_source_part(path) || matches!(path, [name] if name == "build")
}

/// The builtin imports whose target-specific or source definitions the registry needs.
pub(crate) fn imported_source_parts(module: &crate::ast::Module) -> BTreeSet<String> {
    module
        .imports
        .iter()
        .map(|import| match &import.kind {
            ImportKind::Module { path, .. } => path,
            ImportKind::From { module_path, .. } => module_path,
        })
        .filter(|path| needs_registry_entry(path))
        .map(|path| path[0].clone())
        .collect()
}

/// The modules whose items the others use without importing them: the
/// traits behind operators and `for`.
const IMPLICIT_PARTS: [&str; 2] = ["prelude", "iter"];

thread_local! {
    static CHECKED: RefCell<BTreeMap<String, ModuleNamespace>> = const { RefCell::new(BTreeMap::new()) };
}

/// Swap the checked source namespaces when entering or leaving a configuration scope.
pub(crate) fn swap_checked_sources(cache: &mut BTreeMap<String, ModuleNamespace>) {
    CHECKED.with_borrow_mut(|checked| std::mem::swap(checked, cache));
}

/// The exports of the Aura-source part of builtin module `name`.
fn source_part(name: &str) -> Option<ModuleNamespace> {
    // The mem source varies by architecture. The target triple cannot collide
    // with a builtin module name and is shared by both x86-64 profiles.
    let key = if name == "mem" {
        crate::freestanding_check_target()?.name()
    } else {
        name
    };
    if let Some(namespace) = CHECKED.with(|checked| checked.borrow().get(key).cloned()) {
        return Some(namespace);
    }
    let program = checked_source_program(name)?;
    let mut namespace = crate::exported_namespace(&[name.to_string()], &program);
    for class in namespace
        .classes
        .values_mut()
        .chain(namespace.all_classes.values_mut())
    {
        if class.module_name == name {
            class.is_builtin_source = true;
        }
    }
    CHECKED.with(|checked| {
        checked
            .borrow_mut()
            .insert(key.to_string(), namespace.clone())
    });
    Some(namespace)
}

/// The names of the builtin modules with an Aura-source part.
pub(crate) fn source_module_names() -> Vec<&'static str> {
    SOURCE_MODULES
        .iter()
        .copied()
        .chain(["zstd"])
        .filter(|name| module_source(name).is_some())
        .chain(["crypto"])
        .collect()
}

const SOURCE_MODULES: [&str; 23] = [
    "collections",
    "control",
    "csv",
    "http",
    "image",
    "iter",
    "json",
    "numbers",
    "prelude",
    "regex",
    "sandbox",
    "simd",
    "sync",
    "tensor",
    "time",
    "toml",
    "xml",
    "tz",
    "fs",
    "sqlite",
    "zip",
    "tar",
    "mem",
];

/// The Aura-source part of builtin module `name`, checked as the module
/// itself, as `aura verify --std` proves it.
pub(crate) fn checked_source_program(name: &str) -> Option<crate::sema::Program> {
    let source = module_source(name)?;
    let module = crate::parse_source(source)
        .unwrap_or_else(|error| panic!("builtin `{name}` source should parse: {error:?}"));
    let imported_bindings = crate::builtin_imports_with(&module, false)
        .unwrap_or_else(|error| panic!("builtin `{name}` imports should resolve: {error:?}"));
    // A library source can implement traits from another source module.
    // The registry must include the dependency's impls and associated types
    // as well as its imported names. A module's self-import names its host
    // namespace and must not recursively compile the source being checked.
    let dependencies = imported_source_parts(&module);
    let mut module_registry =
        crate::builtin_modules::builtin_registry_for_imports(dependencies.contains("build"));
    let imported_bindings = crate::builtin_modules::data_formats::xml_source_imports(
        name,
        imported_bindings,
        &mut module_registry,
    );
    for dependency in dependencies {
        if dependency != name {
            if let (Some(namespace), Some(part)) = (
                module_registry.get_mut(&dependency),
                source_part(&dependency),
            ) {
                merge(namespace, part);
            }
        }
    }
    // The host functions the source calls have their contracts (ADR-0238).
    for namespace in module_registry.values_mut() {
        crate::host_contracts::attach(namespace);
    }
    let mut imported_bindings = imported_bindings;
    for binding in imported_bindings.values_mut() {
        if let crate::sema::ImportedBinding::Module(namespace) = binding {
            crate::host_contracts::attach(namespace);
        }
    }
    let program = crate::sema::check_with_context(
        module,
        ModuleContext {
            module_name: name.to_string(),
            imported_bindings,
            module_registry,
            is_entry_module: false,
        },
    )
    .unwrap_or_else(|error| panic!("builtin `{name}` source should check: {error:?}"));
    Some(program)
}

/// The namespace `import` binds for builtin module `path`: the host part,
/// plus the Aura-source part when the module has one.
pub(crate) fn importable_builtin_namespace(path: &[String]) -> Option<ModuleNamespace> {
    let mut namespace = builtin_module_namespace(path)?;
    if let [name] = path {
        if let Some(part) = source_part(name) {
            merge_with(&mut namespace, part, true);
        }
    }
    crate::host_contracts::attach(&mut namespace);
    Some(namespace)
}

/// The full builtin namespace for compiler-generated desugarings (such as
/// generator lowering), retaining internal `__aura_*` helpers that user
/// imports hide.
pub(crate) fn internal_builtin_namespace(path: &[String]) -> Option<ModuleNamespace> {
    let mut namespace = builtin_module_namespace(path)?;
    if let [name] = path {
        if let Some(part) = source_part(name) {
            merge_with(&mut namespace, part, false);
        }
    }
    crate::host_contracts::attach(&mut namespace);
    Some(namespace)
}

fn merge(host: &mut ModuleNamespace, part: ModuleNamespace) {
    merge_with(host, part, true);
}

fn merge_with(host: &mut ModuleNamespace, part: ModuleNamespace, hide_internal: bool) {
    host.union_injections.extend(part.union_injections);
    host.narrowed_reads.extend(part.narrowed_reads);
    host.type_param_calls.extend(part.type_param_calls);
    if hide_internal {
        // Source modules reach their own raw host namespace through a self
        // import. Public exports hide internal `__aura_*` host helpers.
        host.functions
            .retain(|name, _| !name.starts_with("__aura_"));
    }
    host.functions.extend(part.functions);
    if hide_internal && host.name == "iter" {
        host.functions
            .retain(|name, _| !name.starts_with("__aura_"));
    }
    host.all_functions.extend(part.all_functions);
    host.classes.extend(part.classes);
    host.all_classes.extend(part.all_classes);
    host.enums.extend(part.enums);
    host.all_enums.extend(part.all_enums);
    host.traits.extend(part.traits);
    host.all_traits.extend(part.all_traits);
    host.trait_impls.extend(part.trait_impls);
    host.imported_modules.extend(part.imported_modules);
    if hide_internal && host.name == "xml" {
        host.opaque_handles.remove("__ReaderHandle");
        if let Some(raw) = host.imported_modules.get_mut("xml") {
            raw.opaque_handles.remove("__ReaderHandle");
        }
    }
    if hide_internal {
        // Keep internal host handle representations in `all_classes` for
        // lowering without publishing them as nameable user types.
        let hidden_classes: &[&str] = match host.name.as_str() {
            "collections" => &["__Store"],
            "tensor" => &["Node"],
            "sync" => &["Cell", "Atom"],
            "iter" => &["GeneratorHandle"],
            _ => &[],
        };
        for class_name in hidden_classes {
            host.classes.remove(*class_name);
            if let Some(raw) = host.imported_modules.get_mut(&host.name) {
                raw.classes.remove(*class_name);
            }
        }
    }
    host.closures.extend(part.closures);
    host.comprehensions.extend(part.comprehensions);
}

/// The builtin module registry, with the Aura-source parts of the modules
/// in `parts` merged in, and with them the parts every other part relies
/// on. A program that imports no such module keeps the host-only registry,
/// and one that imports `json` carries nothing of `tensor`: every function
/// of a merged part is named in the program's output.
pub(crate) fn builtin_registry(parts: &BTreeSet<String>) -> BTreeMap<String, ModuleNamespace> {
    let parts = crate::builtin_modules::http_extras::source_parts(parts);
    let mut registry =
        crate::builtin_modules::builtin_registry_for_imports(parts.contains("build"));
    if parts.iter().any(|part| part != "build") {
        for (name, namespace) in registry.iter_mut() {
            if !parts.contains(name) && !IMPLICIT_PARTS.contains(&name.as_str()) {
                continue;
            }
            if let Some(part) = source_part(name) {
                merge(namespace, part);
            }
        }
    }
    // Modules whose public types name another module's.
    for (module, needed) in [("tz", "time"), ("sandbox", "control")] {
        if parts.contains(module) && !parts.contains(needed) {
            if let (Some(namespace), Some(part)) = (registry.get_mut(needed), source_part(needed)) {
                merge(namespace, part);
            }
        }
    }
    for namespace in registry.values_mut() {
        crate::host_contracts::attach(namespace);
    }
    registry
}

#[cfg(test)]
#[path = "builtin_sources_tests.rs"]
mod tests;
