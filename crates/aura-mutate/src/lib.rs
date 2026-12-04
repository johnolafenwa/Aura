//! Single-edit mutation testing over Aura source.

use aura_compiler::{
    ast::{ContractClause, ContractKind, FunctionDecl, Item, Module, ReceiverKind, TraitDecl},
    verify::{FunctionStatus, Options, Status},
    Result,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};

mod operators;
mod source;

pub use operators::OPERATOR_IDS;
use source::Source;

/// Selects which function bodies and operators to visit.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    /// An empty list selects all operators.
    pub operators: Vec<String>,
    /// Only names containing this text are visited.
    pub function: Option<String>,
    /// Include bodies that declare no contract.
    pub all_functions: bool,
}

/// One edit applied independently to the original source.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Mutant {
    pub path: PathBuf,
    pub function: String,
    pub line: usize,
    pub column: usize,
    pub operator: &'static str,
    pub original: String,
    pub replacement: String,
    pub ensures: Vec<String>,
    pub hint: &'static str,
    #[serde(skip)]
    range: Range<usize>,
}

impl Mutant {
    /// Apply this edit to the same source used to generate it.
    pub fn apply(&self, source: &str) -> String {
        let mut result = source.to_owned();
        result.replace_range(self.range.clone(), &self.replacement);
        result
    }
}

/// The verifier's result for a mutant, optionally refined by package tests.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Killed,
    Survived,
    Invalid,
    Undecided,
    EquivalentSuspect,
}

/// Collect mutations from the selected function bodies in `source`.
pub fn generate(path: &Path, source: &str, selection: &Selection) -> Result<Vec<Mutant>> {
    let module = aura_compiler::parse_path_with_source(path, source)?;
    let source = Source::new(source, &module.inactive_lines);
    let mut mutants = Vec::new();
    let mut visit = |name: String,
                     function: &FunctionDecl,
                     inherited: &[ContractClause],
                     enclosing_contract: bool| {
        let has_contract = enclosing_contract
            || !function.contracts.is_empty()
            || !inherited.is_empty()
            || operators::has_loop_contract(&function.body);
        if function.spec
            || function.lemma
            || function.name == aura_compiler::ast::CLASS_INVARIANT_METHOD
            || (!selection.all_functions && !has_contract)
            || selection
                .function
                .as_ref()
                .is_some_and(|filter| !name.contains(filter))
        {
            return;
        }
        let ensures: Vec<_> = function
            .contracts
            .iter()
            .chain(inherited)
            .filter(|clause| clause.kind == ContractKind::Ensures)
            .collect();
        let hint = if ensures.is_empty() {
            "no ensures at all"
        } else if ensures
            .iter()
            .any(|clause| operators::mentions_result(&clause.condition))
        {
            "ensures does not constrain this change"
        } else {
            "ensures never mentions result"
        };
        let mut clause_texts = Vec::new();
        for clause in ensures {
            if !clause_texts.contains(&clause.text) {
                clause_texts.push(clause.text.clone());
            }
        }
        mutants.extend(
            operators::collect(&source, &module, function, &selection.operators)
                .into_iter()
                .map(|edit| {
                    let (line, column) = source.position(edit.range.start);
                    Mutant {
                        path: path.to_path_buf(),
                        function: name.clone(),
                        line,
                        column,
                        operator: edit.operator,
                        original: source.text()[edit.range.clone()].to_owned(),
                        replacement: edit.replacement,
                        ensures: clause_texts.clone(),
                        hint,
                        range: edit.range,
                    }
                }),
        );
    };
    for item in &module.items {
        match item {
            Item::Function(function) => visit(function.name.clone(), function, &[], false),
            Item::Class(class) => {
                let has_invariant = class
                    .methods
                    .iter()
                    .any(|method| method.name == aura_compiler::ast::CLASS_INVARIANT_METHOD);
                for method in &class.methods {
                    let invariant_boundary = method.name == "__init__"
                        || (method.public
                            && matches!(
                                method.receiver,
                                Some(ReceiverKind::Borrow | ReceiverKind::BorrowMut)
                            ));
                    visit(
                        format!("{}.{}", class.name, method.name),
                        method,
                        &[],
                        has_invariant && invariant_boundary,
                    );
                }
            }
            Item::Trait(trait_decl) => {
                for method in &trait_decl.methods {
                    visit(
                        format!("{}.{}", trait_decl.name, method.name),
                        method,
                        &[],
                        false,
                    );
                }
            }
            Item::Impl(implementation) => {
                if let Some((owner, trait_decl)) = impl_owner(&source, &module, implementation) {
                    for method in &implementation.methods {
                        let inherited = trait_decl
                            .methods
                            .iter()
                            .find(|declaration| declaration.name == method.name)
                            .map_or(&[][..], |declaration| declaration.contracts.as_slice());
                        visit(format!("{owner}.{}", method.name), method, inherited, false);
                    }
                }
            }
            _ => {}
        }
    }
    select(&mut mutants, None, 0);
    mutants.dedup();
    Ok(mutants)
}

fn impl_owner<'a>(
    source: &Source<'_>,
    module: &'a Module,
    implementation: &aura_compiler::ast::ImplDecl,
) -> Option<(String, &'a TraitDecl)> {
    // Local, non-generic names have the same spelling in the verifier's
    // report. Other implementations may resolve an alias or an import.
    let (target, args) = implementation.for_type.named_parts()?;
    if !args.is_empty() || !implementation.trait_args.is_empty() {
        return None;
    }
    let trait_decl = module.items.iter().find_map(|item| match item {
        Item::Trait(trait_decl) if trait_decl.name == implementation.trait_name => Some(trait_decl),
        _ => None,
    })?;
    let local_target = module.items.iter().any(|item| {
        matches!(item, Item::Class(class) if class.name == target)
            || matches!(item, Item::Enum(decl) if decl.name == target)
    });
    if !local_target || source.token(implementation.for_type.span).is_none() {
        return None;
    }
    Some((
        format!("{} for {target}", implementation.trait_name),
        trait_decl,
    ))
}

/// Take a deterministic sample and restore source order for reporting.
pub fn select(mutants: &mut Vec<Mutant>, max: Option<usize>, seed: u64) {
    fn source_order(left: &Mutant, right: &Mutant) -> std::cmp::Ordering {
        (
            &left.path,
            left.line,
            left.operator,
            left.column,
            &left.replacement,
            &left.function,
        )
            .cmp(&(
                &right.path,
                right.line,
                right.operator,
                right.column,
                &right.replacement,
                &right.function,
            ))
    }
    mutants.sort_by(source_order);
    if let Some(max) = max.filter(|max| *max < mutants.len()) {
        let mut state = seed;
        // SplitMix64 gives identical sampling on every supported machine.
        mutants.sort_by_cached_key(|_| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            mixed ^ (mixed >> 31)
        });
        mutants.truncate(max);
        mutants.sort_by(source_order);
    }
}

/// Classify the common status strings in verifier JSON reports.
pub fn classify_statuses<'a>(statuses: impl IntoIterator<Item = &'a str>) -> Outcome {
    let mut outcome = Outcome::Survived;
    for status in statuses {
        match status {
            "failed" => return Outcome::Killed,
            "proved" => {}
            _ => outcome = Outcome::Undecided,
        }
    }
    outcome
}

/// Verify an original source or mutant with the proof cache disabled.
///
/// The limit applies to each SMT query. Callers that need a hard wall-clock
/// limit can put the whole call in a child process.
pub fn verify(
    path: &Path,
    source: &str,
    function: Option<&str>,
    timeout_ms: u64,
) -> Result<Outcome> {
    let options = Options {
        timeout_ms,
        function_filter: function.map(str::to_owned),
        cache_dir: None,
        ..Options::default()
    };
    let report = match aura_compiler::verify_path_with_source(path, source, &options) {
        Ok(report) => report,
        Err(error) if error.code == "AU4035" => return Ok(Outcome::Undecided),
        Err(error)
            if error.code.starts_with("AU1")
                || error.code.starts_with("AU2")
                || error.code.starts_with("AU3") =>
        {
            return Ok(Outcome::Invalid)
        }
        Err(error) => return Err(error),
    };
    let mut functions = report
        .function_reports
        .iter()
        .filter(|reported| function.is_none_or(|name| reported.name == name))
        .peekable();
    if function.is_some() && functions.peek().is_none() {
        return Ok(Outcome::Undecided);
    }
    let statuses = report
        .obligations
        .iter()
        .enumerate()
        .filter_map(|(index, obligation)| {
            if function.is_some_and(|name| obligation.function != name) {
                return None;
            }
            Some(if report.disputed_by(index).is_some() {
                "disputed"
            } else {
                match &obligation.status {
                    Status::Proved => "proved",
                    Status::Failed { .. } => "failed",
                    _ => "unknown",
                }
            })
        });
    let outcome = classify_statuses(statuses);
    if outcome == Outcome::Survived
        && !functions.all(|reported| reported.status == FunctionStatus::Proved)
    {
        return Ok(Outcome::Undecided);
    }
    Ok(outcome)
}
