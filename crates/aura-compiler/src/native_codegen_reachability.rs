//! Drops builtin module wrappers that no program function reaches before
//! native code generation.
//!
//! Lowering emits a MIR wrapper for every builtin module function, such as
//! `toml::is_valid`, whether or not the program imports it. Most programs
//! call a few, so generating the rest only costs compile time and object
//! size. Every function from the program itself is kept, so codegen still
//! validates and diagnoses code the program never calls. The walk is
//! conservative: any string inside a kept function that names a wrapper keeps
//! that wrapper, which covers function values and parameter defaults.
//! Builtin module constants, such as `math.e`, keep their initializers.
//!
//! The standard `iter` adapter classes, such as `iter.MapIter`, are lowered
//! into every program with their `Iterator` methods, and so are the default
//! methods' copies on `iter.Generator`. A method that no kept function names
//! is dropped too (ADR-0298).

use std::collections::{HashMap, HashSet};

use crate::mir::{CallTarget, Instruction, MirFunction, MirModule, Rvalue};

pub(super) fn prune_unreachable_functions(module: &MirModule) -> MirModule {
    let module = &prune_unused_iterator_adapters(module);
    let wrappers = module
        .functions
        .iter()
        .filter(|function| is_builtin_wrapper(function))
        .map(|function| (function.name.as_str(), function))
        .collect::<HashMap<_, _>>();
    if wrappers.is_empty() {
        return module.clone();
    }

    // Module constants, class methods, and trait methods name their functions
    // outside any function body, so they are roots alongside the program.
    let named_roots = module
        .constants
        .iter()
        .map(|constant| constant.initializer.as_str())
        .chain(
            module
                .classes
                .iter()
                .flat_map(|class| class.methods.iter())
                .chain(
                    module
                        .trait_impls
                        .iter()
                        .flat_map(|implementation| implementation.methods.iter()),
                )
                .map(|method| method.function_name.as_str()),
        );
    let mut kept = HashSet::new();
    let mut pending = module
        .functions
        .iter()
        .filter(|function| !is_builtin_wrapper(function))
        .chain(module.top_level.iter())
        .collect::<Vec<_>>();
    for name in named_roots {
        if let Some(wrapper) = wrappers.get(name) {
            if kept.insert(name.to_string()) {
                pending.push(wrapper);
            }
        }
    }
    let mut names = Vec::new();
    while let Some(function) = pending.pop() {
        // MIR is plain serializable data. If a function ever fails to
        // serialize, keep every wrapper rather than guess what it names.
        let Ok(value) = serde_json::to_value(function) else {
            return module.clone();
        };
        collect_strings(&value, &mut names);
        collect_named_op_callees(function, &mut names);
        for name in names.drain(..) {
            if let Some(wrapper) = wrappers.get(name.as_str()) {
                if kept.insert(name) {
                    pending.push(wrapper);
                }
            }
        }
    }

    let mut pruned = module.clone();
    pruned
        .functions
        .retain(|function| !is_builtin_wrapper(function) || kept.contains(&function.name));
    pruned
}

/// The standard adapter classes that `Iterator`'s default methods return.
/// They are plain library classes: nothing reaches their methods by a name
/// the MIR does not spell out.
const ITERATOR_ADAPTERS: [&str; 10] = [
    "iter.MapIter",
    "iter.FilterIter",
    "iter.TakeIter",
    "iter.SkipIter",
    "iter.TakeWhileIter",
    "iter.SkipWhileIter",
    "iter.EnumerateIter",
    "iter.ChainIter",
    "iter.ListIter",
    "iter.RangeIter",
];

/// The `Iterator` default methods every implementation gets a copy of.
const ITERATOR_DEFAULTS: [&str; 14] = [
    "collect",
    "map",
    "filter",
    "take",
    "skip",
    "take_while",
    "skip_while",
    "enumerated",
    "chain",
    "count",
    "fold",
    "any",
    "all",
    "find",
];

/// Whether `function` is a library `iter` method that only a call by name
/// reaches: any method of an adapter class, or a default method's copy on
/// `iter.Generator`.
fn is_prunable_iterator_method(function: &MirFunction, owners: &HashSet<&str>) -> bool {
    if function.module_name != "iter"
        || function.source_path.is_some()
        || !owners.contains(function.name.as_str())
    {
        return false;
    }
    let (owner, method) = function
        .name
        .rsplit_once('.')
        .unwrap_or((function.name.as_str(), ""));
    let owner = owner.rsplit_once(" for ").map_or(owner, |(_, owner)| owner);
    let owner = owner.split_once('[').map_or(owner, |(base, _)| base);
    ITERATOR_ADAPTERS.contains(&owner)
        || (owner == "iter.Generator" && ITERATOR_DEFAULTS.contains(&method))
}

/// `module` without the library iterator methods that nothing it keeps
/// names. Lowering adds the adapter classes and their `Iterator` methods to
/// every program; one that never maps, filters or chains drops them all.
fn prune_unused_iterator_adapters(module: &MirModule) -> MirModule {
    let owners = module
        .classes
        .iter()
        .filter(|class| class.name.starts_with("iter."))
        .flat_map(|class| class.methods.iter())
        .chain(
            module
                .trait_impls
                .iter()
                .filter(|implementation| {
                    matches!(&implementation.for_type, crate::sema::Type::Named(name, _) if name.starts_with("iter."))
                })
                .flat_map(|implementation| implementation.methods.iter()),
        )
        .map(|method| method.function_name.as_str())
        .collect::<HashSet<_>>();
    let candidates = module
        .functions
        .iter()
        .filter(|function| is_prunable_iterator_method(function, &owners))
        .map(|function| (function.name.as_str(), function))
        .collect::<HashMap<_, _>>();
    if candidates.is_empty() {
        return module.clone();
    }

    let mut by_method = HashMap::<&str, Vec<&MirFunction>>::new();
    for function in candidates.values() {
        if let Some((_, method)) = function.name.rsplit_once('.') {
            by_method.entry(method).or_default().push(function);
        }
    }
    let mut kept = HashSet::<&str>::new();
    let mut texts = Vec::new();
    let mut members = Vec::<String>::new();
    let mut pending = module
        .functions
        .iter()
        .filter(|function| !candidates.contains_key(function.name.as_str()))
        .chain(module.top_level.iter())
        .collect::<Vec<_>>();
    // Class methods outside the library and constants name functions
    // outside any body.
    let mut complete = record(serde_json::to_value(&module.constants), &mut texts);
    for class in &module.classes {
        if !class.name.starts_with("iter.") {
            complete &= record(serde_json::to_value(&class.methods), &mut texts);
        }
    }
    for implementation in &module.trait_impls {
        if !matches!(&implementation.for_type, crate::sema::Type::Named(name, _) if name.starts_with("iter."))
        {
            complete &= record(serde_json::to_value(&implementation.methods), &mut texts);
        }
    }
    if !complete {
        return module.clone();
    }
    loop {
        for text in texts.drain(..) {
            // A specialized copy, such as `...MapIter[T, U, I].next[int64]`,
            // keeps the generic method it was made from: validation reads
            // the callable contracts the generic method states.
            let generic = without_type_arguments(&text);
            for name in std::iter::once(text.as_str()).chain(generic) {
                if let Some((name, function)) = candidates.get_key_value(name) {
                    if kept.insert(name) {
                        pending.push(function);
                    }
                }
            }
        }
        // A member call the emitter resolves itself names only the method,
        // so every adapter method of that name stays.
        for method in members.drain(..) {
            if let Some(functions) = by_method.get(method.as_str()) {
                for function in functions {
                    if kept.insert(function.name.as_str()) {
                        pending.push(function);
                    }
                }
            }
        }
        let Some(function) = pending.pop() else {
            break;
        };
        let Ok(value) = serde_json::to_value(function) else {
            return module.clone();
        };
        collect_strings(&value, &mut texts);
        collect_undispatched_members(function, &mut members);
    }
    if kept.len() == candidates.len() {
        return module.clone();
    }
    let dropped = |name: &str| candidates.contains_key(name) && !kept.contains(name);
    let mut pruned = module.clone();
    pruned.functions.retain(|function| !dropped(&function.name));
    // A class or implementation may only list methods that still exist.
    for class in &mut pruned.classes {
        class
            .methods
            .retain(|method| !dropped(&method.function_name));
    }
    for implementation in &mut pruned.trait_impls {
        implementation
            .methods
            .retain(|method| !dropped(&method.function_name));
    }
    pruned
}

/// `name` without the type arguments that close it, such as
/// `...MapIter[T, U, I].next` for `...MapIter[T, U, I].next[int64]`.
fn without_type_arguments(name: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (index, character) in name.char_indices().rev() {
        match character {
            ']' => depth += 1,
            '[' if depth == 1 => return Some(&name[..index]),
            '[' => depth = depth.checked_sub(1)?,
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The method name of each member call in `function` that names no
/// dispatch, so that the emitter resolves it by the receiver's type.
fn collect_undispatched_members(function: &MirFunction, out: &mut Vec<String>) {
    let values = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. } => Some(value),
            _ => None,
        });
    for value in values {
        if let Rvalue::Call {
            callee:
                CallTarget::Member {
                    field,
                    dispatch: None,
                    ..
                }
                | CallTarget::TraitMember {
                    field,
                    dispatch: None,
                    ..
                },
            ..
        } = value
        {
            out.push(field.clone());
        }
    }
}

/// Adds the strings of a serialized MIR value to `texts`. False when it
/// does not serialize, so the caller keeps everything.
fn record(value: Result<serde_json::Value, serde_json::Error>, texts: &mut Vec<String>) -> bool {
    match value {
        Ok(value) => {
            collect_strings(&value, texts);
            true
        }
        Err(_) => false,
    }
}

fn is_builtin_wrapper(function: &MirFunction) -> bool {
    // A `Display` wrapper is a root: the renderer reaches it by its name's
    // prefix, not through a call.
    // A host function with a contract (ADR-0238) keeps a body that checks
    // it, but like any wrapper it is only generated when something calls it.
    crate::mir::display_wrapper_type_name(&function.name).is_none()
        && (crate::mir::is_builtin_wrapper(function)
            || (crate::builtin_modules::is_builtin_root_module(&function.module_name)
                && crate::host_contracts::has_contract(&function.name)))
}

/// The callee name of each named runtime op in `function`, such as
/// `fs::exists`. A resolved op serializes as its variant, not as the name
/// its wrapper has.
fn collect_named_op_callees(function: &MirFunction, out: &mut Vec<String>) {
    let values = function
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. } => Some(value),
            _ => None,
        });
    for value in values {
        if let Rvalue::Call {
            callee: CallTarget::Runtime {
                op, receiver: None, ..
            },
            ..
        } = value
        {
            // Ordered memory operations inline the ordering at the call site.
            // Their generic wrapper only has a runtime parameter for that order.
            if op
                .name()
                .strip_prefix("mem::")
                .and_then(aura_core::atomic_order::AtomicOperation::of)
                .is_some()
            {
                continue;
            }
            out.push(op.name().to_string());
        }
    }
}

fn collect_strings(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => out.push(text.clone()),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_strings(item, out);
            }
        }
        // A resolved host operation names a runtime entry directly. Its
        // callable-value wrapper is reachable only through a function operand.
        serde_json::Value::Object(fields) if fields.len() == 1 && fields.contains_key("Host") => {}
        serde_json::Value::Object(fields) => {
            for (key, item) in fields {
                out.push(key.clone());
                collect_strings(item, out);
            }
        }
        _ => {}
    }
}
