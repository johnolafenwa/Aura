//! Which functions no longer need their checks on entry (ADR-0351).
//!
//! A function checks its `requires` when it starts, and a public
//! `mut self` method checks its class invariant. The function's own proof
//! assumes both, so only its callers can show that they hold. A build may
//! leave the checks out of a function when every place that can run it is a
//! direct call whose `requires` and invariant are proved.
//!
//! The places are counted in the MIR of the whole program, not read from
//! the walk, so a way to reach the function that the walk does not know
//! keeps the checks. MIR is plain serializable data: every name a body
//! holds is one of its strings.

use std::collections::{BTreeMap, BTreeSet};

use super::guard::count_names;
use super::{exec, spec, VerifyContext};
use crate::mir::check_regions::RegionKind;
use crate::mir::{
    AssertKind, CallTarget, Instruction, MethodDispatch, MirFunction, MirModule, ProofStep, Rvalue,
    Terminator,
};

/// A site: a function's name, and a block and a position in it.
type Site = (String, usize, usize);

/// Whether something other than a call in MIR may run `function`: the
/// runtime, a trait object, C code or the program's start.
fn runs_from_outside(name: &str) -> bool {
    let base = spec::base_name(name);
    let method = base.rsplit(['.', ':']).next().unwrap_or(base);
    base == "main"
        || base.contains(" for ")
        || base.contains("::__")
        || method.starts_with("__")
        || method == "close"
}

/// Whether `function` belongs to the program and not to the library.
fn in_source_module(cx: &VerifyContext<'_>, function: &MirFunction) -> bool {
    [cx.owner_module(function), &function.module_name]
        .iter()
        .all(|module| !crate::builtin_modules::is_builtin_root_module(module))
}

/// The sites in `function` that check what holds on entry: the failure of
/// each `requires`, and the mark before its class invariant.
fn entry_checks(function: &MirFunction) -> Vec<(usize, usize)> {
    let mut checks = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        if matches!(
            block.terminator,
            Terminator::AssertFail {
                kind: AssertKind::Requires,
                ..
            }
        ) {
            checks.push((index, exec::CHECK_FAILURE_SITE));
        }
        for instruction in &block.instructions {
            if let Instruction::ProofStep(ProofStep::Begin {
                kind: RegionKind::EntryInvariant,
                ..
            }) = instruction
            {
                checks.push((index, exec::ENTRY_INVARIANT_SITE));
            }
        }
    }
    checks
}

/// The functions of the program's source modules that check something on
/// entry, with those checks, when calls alone run them. The library keeps its
/// checks, as `imported_function_with_sites` says.
pub(super) fn candidates<'a>(
    cx: &VerifyContext<'_>,
    module: &'a MirModule,
) -> BTreeMap<&'a str, Vec<(usize, usize)>> {
    let mut found: BTreeMap<&str, Vec<(usize, usize)>> = module
        .functions
        .iter()
        .filter(|function| {
            in_source_module(cx, function)
                && !runs_from_outside(&function.name)
                && cx
                    .decl(&function.name)
                    .is_some_and(|decl| !decl.spec && !decl.lemma && decl.export.is_none())
        })
        .map(|function| (function.name.as_str(), entry_checks(function)))
        .filter(|(_, checks)| !checks.is_empty())
        .collect();
    // Code from outside the program, or data the runtime reads, may name a
    // function too.
    let outside = serde_json::to_value((
        &module.constants,
        &module.trait_impls,
        &module.foreign_link,
        &module.enums,
    ))
    .unwrap_or_default();
    let mut named = BTreeMap::new();
    count_names(&outside, &found.keys().copied().collect(), &mut named);
    found.retain(|name, _| !named.contains_key(*name));
    found
}

/// The entry checks a build may leave out: those of each candidate whose
/// every mention in the program is a direct call in `proved_calls`.
pub(super) fn proved_entries(
    module: &MirModule,
    candidates: &BTreeMap<&str, Vec<(usize, usize)>>,
    proved_calls: &BTreeSet<Site>,
) -> BTreeSet<Site> {
    let wanted: BTreeSet<&str> = candidates.keys().copied().collect();
    let mut open: BTreeSet<String> = BTreeSet::new();
    let mut called: BTreeSet<&str> = BTreeSet::new();
    for function in module.functions.iter().chain(&module.top_level) {
        let mut named = BTreeMap::new();
        // Each block's label starts with the function's own name, but is
        // never equal to it.
        let blocks = serde_json::to_value(&function.blocks).unwrap_or_default();
        count_names(&blocks, &wanted, &mut named);
        if named.is_empty() {
            continue;
        }
        let mut proved: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, block) in function.blocks.iter().enumerate() {
            for (position, instruction) in block.instructions.iter().enumerate() {
                let Some(callee) = direct_callee(instruction) else {
                    continue;
                };
                if wanted.contains(callee)
                    && proved_calls.contains(&(function.name.clone(), index, position))
                {
                    *proved.entry(callee).or_default() += 1;
                }
            }
        }
        for (name, count) in named {
            match proved.get_key_value(name.as_str()) {
                Some((name, proved)) if *proved == count => {
                    called.insert(name);
                }
                _ => {
                    open.insert(name);
                }
            }
        }
    }
    candidates
        .iter()
        .filter(|(name, _)| called.contains(**name) && !open.contains(**name))
        .flat_map(|(name, checks)| {
            checks
                .iter()
                .map(|(block, position)| (name.to_string(), *block, *position))
        })
        .collect()
}

/// The function an instruction calls by name.
fn direct_callee(instruction: &Instruction) -> Option<&str> {
    let (Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. }) = instruction
    else {
        return None;
    };
    let Rvalue::Call { callee, .. } = value else {
        return None;
    };
    match callee {
        CallTarget::Name(name) => Some(name),
        CallTarget::Member {
            dispatch: Some(MethodDispatch::Static { function }),
            ..
        } => Some(function),
        _ => None,
    }
}
