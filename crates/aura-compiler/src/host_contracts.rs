//! Contracts of the functions the runtime provides (ADR-0238).
//!
//! A builtin module's host functions have signatures but no Aura body, so
//! nothing proves what they return. `std/contracts/<module>.au` states it:
//! one declaration per host function, with the function's signature, its
//! `requires` and `ensures`, a `@trusted("reason")` marker and no body.
//!
//! The contract joins the host function's declaration in every namespace
//! that binds the module. `aura verify` then proves the `requires` at each
//! call and assumes the `ensures` of the result, as for any function with
//! a contract. The forwarding body lowering gives the host function checks
//! each clause where the call enters and leaves the runtime, and every
//! call goes through that body, so a runtime that breaks its contract
//! stops the program instead of making a proof wrong.
//!
//! Each contract file is checked once per process: the declarations must
//! match a host function of the module exactly, and their clauses must
//! type-check against that signature. A wrong file is a bug in the
//! compiler, so it panics, and the tests in `host_contracts_tests.rs`
//! check every file.

#[cfg(test)]
use crate::ast::Stmt;
use crate::ast::{FunctionDecl, Item};
#[cfg(test)]
use crate::sema::ModuleContext;
use crate::sema::ModuleNamespace;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

/// Each module with host contracts, and its contract file.
const SOURCES: &[(&str, &str)] = &[
    (
        "collections",
        include_str!("../std/contracts/collections.au"),
    ),
    ("numbers", include_str!("../std/contracts/numbers.au")),
    ("crypto", include_str!("../std/contracts/crypto.au")),
    ("random", include_str!("../std/contracts/random.au")),
    ("zstd", include_str!("../std/contracts/zstd.au")),
    ("fs", include_str!("../std/contracts/fs.au")),
    ("sqlite", include_str!("../std/contracts/sqlite.au")),
    ("zip", include_str!("../std/contracts/zip.au")),
    ("tar", include_str!("../std/contracts/tar.au")),
    ("image", include_str!("../std/contracts/image.au")),
    ("tz", include_str!("../std/contracts/tz.au")),
    ("time", include_str!("../std/contracts/time.au")),
    ("http", include_str!("../std/contracts/http.au")),
    ("regex", include_str!("../std/contracts/regex.au")),
    ("toml", include_str!("../std/contracts/toml.au")),
    ("path", include_str!("../std/contracts/path.au")),
    ("bytes", include_str!("../std/contracts/bytes.au")),
    ("gzip", include_str!("../std/contracts/gzip.au")),
];

/// The modules that have a contract file.
#[cfg(test)]
pub(crate) fn contract_modules() -> impl Iterator<Item = &'static str> {
    SOURCES.iter().map(|(name, _)| *name)
}

/// The contract file of module `name`.
pub(crate) fn contract_source(name: &str) -> Option<&'static str> {
    SOURCES
        .iter()
        .find(|(module, _)| *module == name)
        .map(|(_, source)| *source)
}

/// The path a diagnostic names for the contract file of module `name`.
pub(crate) fn contract_path(name: &str) -> Option<String> {
    contract_source(name).map(|_| format!("<std>/contracts/{name}.au"))
}

/// The qualified MIR name, such as `random::secure_int`, of each host
/// function with a contract. Read from the parsed files alone, so the
/// checks that ask it on every call stay cheap.
fn contracted_names() -> &'static BTreeSet<String> {
    static NAMES: OnceLock<BTreeSet<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        SOURCES
            .iter()
            .flat_map(|(module, source)| {
                declarations(module, source)
                    .into_iter()
                    .map(move |decl| format!("{module}::{}", decl.name))
            })
            .collect()
    })
}

/// Whether the host function with MIR name `name` has a contract, so its
/// forwarding body checks it and every call must run that body.
pub(crate) fn has_contract(name: &str) -> bool {
    contracted_names().contains(name)
}

/// The declarations of a contract file, each with only clauses.
fn declarations(module: &str, source: &str) -> Vec<FunctionDecl> {
    let parsed = crate::parse_source(source)
        .unwrap_or_else(|error| panic!("contracts of `{module}` should parse: {error:?}"));
    parsed
        .items
        .into_iter()
        .map(|item| match item {
            Item::Function(decl) => decl,
            other => panic!(
                "contracts of `{module}` declare only functions, not `{}`",
                other.name()
            ),
        })
        .collect()
}

/// Contract declarations by module, shared by every thread: the test
/// harness and the runtime start many threads.
static CHECKED: std::sync::Mutex<BTreeMap<String, BTreeMap<String, FunctionDecl>>> =
    std::sync::Mutex::new(BTreeMap::new());

/// The contract declarations of module `name`, by function name.
///
/// The files are part of the compiler, and `every_contract_file_checks`
/// runs [`check`] over each of them, so a program only parses them here:
/// type-checking all of them cost every program, even one that imports no
/// library module, about as much as checking a small program per file.
pub(crate) fn checked_contracts(name: &str) -> BTreeMap<String, FunctionDecl> {
    let Some(source) = contract_source(name) else {
        return BTreeMap::new();
    };
    let mut checked = CHECKED.lock().unwrap_or_else(|poison| poison.into_inner());
    checked
        .entry(name.to_string())
        .or_insert_with(|| {
            declarations(name, source)
                .into_iter()
                .map(|decl| (decl.name.clone(), decl))
                .collect()
        })
        .clone()
}

/// Checks the contract file `source` of module `name`: each declaration
/// is `@trusted`, has no body, and matches a host function of the module;
/// and its clauses type-check. Returns the declarations by name. Run by
/// the tests over every file; see [`checked_contracts`].
#[cfg(test)]
pub(crate) fn check(name: &str, source: &str) -> Result<BTreeMap<String, FunctionDecl>, String> {
    let host = crate::builtin_modules::builtin_module_namespace(&[name.to_string()])
        .ok_or_else(|| format!("`{name}` is not a builtin module"))?;
    let decls = declarations(name, source);
    let mut lines: Vec<String> = source.lines().map(str::to_string).collect();
    // A forwarding body after each declaration's last clause lets the
    // checker type the clauses against the declared signature. Inserted
    // from the bottom up, so earlier line numbers stay put.
    let mut inserts = Vec::new();
    for decl in &decls {
        let at = format!("contracts of `{name}`: `{}`", decl.name);
        if !decl
            .proof
            .as_ref()
            .is_some_and(crate::ast::ProofMarker::is_trusted)
        {
            return Err(format!(
                "{at} needs `@trusted(\"reason\")`: the runtime, not Aura, keeps it"
            ));
        }
        let only_clauses = matches!(decl.body.as_slice(), [Stmt::Pass(_)])
            && decl.contracts.last().map(|clause| clause.end_line)
                >= Some(body_line(&decl.body[0]));
        if !only_clauses {
            return Err(format!(
                "{at} has a body; a contract declaration has only clauses"
            ));
        }
        if decl.contracts.is_empty() {
            return Err(format!("{at} states no `requires` or `ensures`"));
        }
        if !host.functions.contains_key(&decl.name) {
            return Err(format!("{at} names no host function of `{name}`"));
        }
        let args = decl
            .params
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let end = decl.contracts.last().map_or(decl.span.line, |c| c.end_line);
        inserts.push((end, format!("    return {name}.{}({args})", decl.name)));
    }
    inserts.sort_by_key(|insert| std::cmp::Reverse(insert.0));
    for (line, text) in inserts {
        lines.insert(line, text);
    }
    let checkable = crate::parse_source(&lines.join("\n"))
        .map_err(|error| format!("contracts of `{name}` should parse: {error:?}"))?;
    let imported_bindings = crate::builtin_imports_with(&checkable, false)
        .map_err(|error| format!("contracts of `{name}`: imports should resolve: {error:?}"))?;
    if !imported_bindings.contains_key(name) {
        return Err(format!("contracts of `{name}` must `import {name}`"));
    }
    let program = crate::sema::check_with_context(
        checkable,
        ModuleContext {
            module_name: format!("{name}.__contracts"),
            imported_bindings,
            module_registry: crate::builtin_modules::builtin_registry_for_imports(false),
            is_entry_module: false,
        },
    )
    .map_err(|error| format!("contracts of `{name}` should check: {error:?}"))?;
    let mut checked = BTreeMap::new();
    for decl in decls {
        let declared = program
            .functions
            .get(&decl.name)
            .ok_or_else(|| format!("contracts of `{name}`: `{}` was not checked", decl.name))?;
        let runtime = &host.functions[&decl.name];
        let same = declared.signature.params == runtime.signature.params
            && declared.signature.param_passings == runtime.signature.param_passings
            && declared.signature.return_type == runtime.signature.return_type
            && declared
                .decl
                .params
                .iter()
                .map(|param| &param.name)
                .eq(runtime.decl.params.iter().map(|param| &param.name));
        if !same {
            return Err(format!(
                "contracts of `{name}`: `{}` must repeat the host function's signature exactly",
                decl.name
            ));
        }
        checked.insert(decl.name.clone(), decl);
    }
    Ok(checked)
}

#[cfg(test)]
fn body_line(stmt: &Stmt) -> usize {
    match stmt {
        Stmt::Pass(pass) => pass.span.line,
        _ => usize::MAX,
    }
}

/// Gives each host function of `namespace` that has one its contract.
pub(crate) fn attach(namespace: &mut ModuleNamespace) {
    if contract_source(&namespace.name).is_none() {
        return;
    }
    let contracts = checked_contracts(&namespace.name);
    let namespace: &mut crate::sema::ModuleNamespaceData = namespace;
    for function in namespace
        .functions
        .values_mut()
        .chain(namespace.all_functions.values_mut())
    {
        if function.module_name != namespace.name || !function.decl.body.is_empty() {
            continue;
        }
        if let Some(contract) = contracts.get(&function.decl.name) {
            function.decl.contracts = contract.contracts.clone();
            function.decl.proof = contract.proof.clone();
            // A frame of the checking wrapper names the declaration's line
            // in the contract file, the path its diagnostics use.
            function.decl.span = contract.span;
        }
    }
}

#[cfg(test)]
#[path = "host_contracts_tests.rs"]
mod tests;
