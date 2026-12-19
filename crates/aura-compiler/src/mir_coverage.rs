//! Collects source coverage in the MIR interpreter without modifying ordinary MIR.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use aura_runtime::runtime_value::host_builtins::test_coverage::{CounterSession, HIT_NAME};

use crate::ast::ReceiverKind;
use crate::builtin_modules::{HostBuiltinMetadata, HostBuiltinParamMetadata};
use crate::mir::{
    self, BasicBlock, CallTarget, Instruction, MirArg, MirFunction, MirLocalType, Operand, Rvalue,
    Terminator,
};
use crate::runtime_ops::{HostBuiltin, RuntimeOp};
use crate::sema::Type;
use crate::{CheckedMirModule, Diagnostic, ModuleLoader, Result};

pub(crate) const HOST_ENTRY: (&str, &str) = (HIT_NAME, "aura_test_coverage_hit");

pub(crate) fn host_metadata(name: &str) -> Option<&'static HostBuiltinMetadata> {
    static METADATA: OnceLock<HostBuiltinMetadata> = OnceLock::new();
    (name == HIT_NAME).then(|| {
        METADATA.get_or_init(|| HostBuiltinMetadata {
            qualified_name: HIT_NAME.to_string(),
            params: ["session", "counter"]
                .into_iter()
                .map(|name| HostBuiltinParamMetadata {
                    name: name.to_string(),
                    ty: Type::named("uint64"),
                    passing: ReceiverKind::Borrow,
                    required: true,
                })
                .collect(),
            return_type: Type::Unit,
        })
    })
}

#[derive(Default)]
pub struct Coverage {
    session: CounterSession,
    files: BTreeMap<PathBuf, FileSites>,
}

#[derive(Default)]
struct FileSites {
    source: String,
    lines: BTreeMap<u32, usize>,
    branches: BTreeMap<Decision, Vec<Counter>>,
    match_fallthroughs: Vec<MatchFallthrough>,
}

struct MatchFallthrough {
    counter: usize,
    successor_outcomes: Vec<usize>,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct Decision {
    line: u32,
    function_line: usize,
    function_column: usize,
    function: String,
    block: usize,
}

#[derive(Clone, Copy)]
enum Counter {
    Direct(usize),
    Difference { entered: usize, body: usize },
}

pub struct FileReport {
    pub path: PathBuf,
    pub source: String,
    pub lines: BTreeMap<u32, u64>,
    pub branches: Vec<BranchReport>,
}

pub struct BranchReport {
    pub line: u32,
    pub block: usize,
    pub outcome: usize,
    pub hits: u64,
    pub reached: bool,
}

impl Coverage {
    /// Adds probes to the checked MIR of one file and its own loaded modules.
    pub fn lower_test_file(&mut self, path: &Path) -> Result<CheckedMirModule> {
        let mut loader = ModuleLoader::new(path)?;
        let program = loader.load_program(path)?;
        loader.write_lockfile()?;
        let entry = crate::host_path::canonicalize(path).ok();
        let standalone_root = entry.as_deref().and_then(Path::parent);
        let mut owned_paths = HashMap::new();
        let mut module = mir::lower_with_source_locations(&program);
        for function in module.functions.iter_mut().chain(&mut module.top_level) {
            let Some(source_path) = &function.source_path else {
                continue;
            };
            let path = owned_paths.entry(source_path.clone()).or_insert_with(|| {
                // Some built-in functions carry synthetic source paths.
                crate::host_path::canonicalize(Path::new(source_path))
                    .ok()
                    .filter(|path| match &loader.package_graph {
                        Some(package) => package
                            .source_for_path(path)
                            .is_some_and(|source| source.external_prefix.is_none()),
                        None => standalone_root.is_some_and(|root| path.starts_with(root)),
                    })
            });
            let Some(path) = path else {
                continue;
            };
            let sites = match self.files.entry(path.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let source = crate::read_source_file(entry.key()).map_err(|error| {
                        Diagnostic::coded(
                            "AU4042",
                            format!(
                                "failed to read coverage source `{}`: {error}",
                                entry.key().display()
                            ),
                        )
                    })?;
                    entry.insert(FileSites {
                        source,
                        ..FileSites::default()
                    })
                }
            };
            instrument_function(function, &self.session, sites);
        }
        CheckedMirModule::validated(module)
    }

    pub fn report(&self) -> Vec<FileReport> {
        let mut counts = self.session.snapshot();
        for sites in self.files.values() {
            for fallthrough in &sites.match_fallthroughs {
                counts[fallthrough.counter] = fallthrough
                    .successor_outcomes
                    .iter()
                    .map(|&counter| counts[counter])
                    .fold(0, u64::saturating_add);
            }
        }
        self.files
            .iter()
            .filter(|(_, sites)| !sites.lines.is_empty())
            .map(|(path, sites)| FileReport {
                path: path.clone(),
                source: sites.source.clone(),
                lines: sites
                    .lines
                    .iter()
                    .map(|(&line, &index)| (line, counts[index]))
                    .collect(),
                branches: sites
                    .branches
                    .iter()
                    .filter(|(_, outcomes)| outcomes.len() > 1)
                    .enumerate()
                    .flat_map(|(block, (site, outcomes))| {
                        let reached = outcomes.iter().any(|outcome| outcome.hits(&counts) > 0);
                        let counts = &counts;
                        outcomes
                            .iter()
                            .enumerate()
                            .map(move |(outcome, counter)| BranchReport {
                                line: site.line,
                                block,
                                outcome,
                                hits: counter.hits(counts),
                                reached,
                            })
                    })
                    .collect(),
            })
            .collect()
    }
}

impl Counter {
    fn hits(self, counts: &[u64]) -> u64 {
        match self {
            Counter::Direct(index) => counts[index],
            Counter::Difference { entered, body } => counts[entered].saturating_sub(counts[body]),
        }
    }
}

fn instrument_function(
    function: &mut MirFunction,
    session: &CounterSession,
    sites: &mut FileSites,
) {
    // A branch with no marker of its own inherits the most recent marker in
    // a dominating block. This locates loop tests and short-circuit decisions
    // without taking a marker from a predecessor that may never execute.
    let (locations, match_next) = branch_locations(function);
    let mut match_previous = vec![None; match_next.len()];
    for (index, &next) in match_next.iter().enumerate() {
        if let Some(next) = next {
            match_previous[next] = Some(index);
        }
    }
    let mut match_outcomes = vec![Vec::new(); match_next.len()];
    let name = mir::public_function_name(&function.name);
    let prefix = format!("{}::", function.module_name);
    let name = name.strip_prefix(&prefix).unwrap_or(&name);
    let mut edge_blocks = Vec::new();
    let next_temporary = function
        .local_types
        .iter()
        .filter_map(|local| local.name.strip_prefix("%t"))
        .filter_map(|index| index.parse::<usize>().ok())
        .max()
        .map_or(0, |last| last + 1);
    let probe_target = format!("%t{next_temporary}");
    let mut inserted = false;
    for (index, (block, location)) in function.blocks.iter_mut().zip(locations).enumerate() {
        let line_sites = &mut sites.lines;
        let markers = block
            .instructions
            .iter()
            .filter(|instruction| matches!(instruction, Instruction::SourceLocation { .. }))
            .count();
        if markers > 0 {
            inserted = true;
            let original = std::mem::take(&mut block.instructions);
            block.instructions.reserve(original.len() + markers);
            for instruction in original {
                if let Instruction::SourceLocation { line, .. } = &instruction {
                    let counter = line_sites
                        .entry(*line)
                        .or_insert_with(|| session.add_counter());
                    block
                        .instructions
                        .push(probe(session, *counter, &probe_target));
                }
                block.instructions.push(instruction);
            }
        }
        let Some(line) = location else { continue };
        let site = Decision {
            line,
            function_line: function.span.line,
            function_column: function.span.column,
            function: name.to_string(),
            block: index,
        };
        let mut add_edge_probe = |destination: &mut String, index: usize| {
            let label = format!("{}_coverage_edge_{}", function.name, edge_blocks.len());
            let next = std::mem::replace(destination, label.clone());
            edge_blocks.push(BasicBlock {
                label,
                instructions: vec![probe(session, index, &probe_target)],
                terminator: Terminator::Goto(next),
            });
        };
        let is_match = matches!(block.terminator, Terminator::Match { .. });
        let preserve_fallthrough = match_next[index].is_some();
        let mut edges = match &mut block.terminator {
            Terminator::Branch {
                condition,
                then_label,
                else_label,
            } if !matches!(condition, Operand::Bool(_)) => vec![then_label, else_label],
            Terminator::Match {
                arms, otherwise, ..
            } => {
                let last = arms.iter().position(|arm| arm.wildcard);
                let end = last.map_or(arms.len(), |index| index + 1);
                let mut edges = arms[..end]
                    .iter_mut()
                    .filter(|arm| !preserve_fallthrough || arm.label != *otherwise)
                    .map(|arm| &mut arm.label)
                    .collect::<Vec<_>>();
                if last.is_none() {
                    edges.push(otherwise);
                }
                edges
            }
            Terminator::ForRange { body_label, .. } => {
                // The interpreter uses the original exit label to clear the
                // loop cursor on `break`. Keep it and derive natural exits
                // from the number of condition evaluations and body entries.
                let outcomes = sites.branches.entry(site).or_insert_with(|| {
                    let entered = session.add_counter();
                    let body = session.add_counter();
                    vec![Counter::Direct(body), Counter::Difference { entered, body }]
                });
                if let [Counter::Direct(body), Counter::Difference { entered, .. }] = &outcomes[..]
                {
                    block
                        .instructions
                        .push(probe(session, *entered, &probe_target));
                    add_edge_probe(body_label, *body);
                    inserted = true;
                }
                continue;
            }
            _ => continue,
        };
        if edges.len() < 2 && match_previous[index].is_none() {
            continue;
        }
        let edge_count = edges.len();
        let outcomes = sites.branches.entry(site).or_insert_with(|| {
            edges
                .iter()
                .map(|_| Counter::Direct(session.add_counter()))
                .collect()
        });
        for (edge_index, (edge, counter)) in edges.iter_mut().zip(outcomes).enumerate() {
            if let Counter::Direct(counter) = *counter {
                if !preserve_fallthrough || edge_index + 1 < edge_count {
                    add_edge_probe(edge, counter);
                }
                if is_match {
                    match_outcomes[index].push(counter);
                }
            }
        }
        inserted = true;
    }
    if inserted {
        function.local_types.push(MirLocalType {
            name: probe_target,
            ty: Type::Unit,
        });
        function.blocks.extend(edge_blocks);
    }
    // Record the sums from tail to head. A successor's fall-through can
    // itself depend on later outcomes in the same chain.
    for (tail, next) in match_next.iter().enumerate() {
        if next.is_some() {
            continue;
        }
        let mut successor = tail;
        while let Some(previous) = match_previous[successor] {
            if let Some(&counter) = match_outcomes[previous].last() {
                sites.match_fallthroughs.push(MatchFallthrough {
                    counter,
                    successor_outcomes: match_outcomes[successor].clone(),
                });
            }
            successor = previous;
        }
    }
}

fn probe(session: &CounterSession, index: usize, target: &str) -> Instruction {
    Instruction::Assign {
        target: target.to_string(),
        value: Rvalue::Call {
            callee: CallTarget::Runtime {
                op: RuntimeOp::Host(HostBuiltin::coverage_hit()),
                receiver: None,
                receiver_place: None,
            },
            args: [u128::from(session.id()), index as u128]
                .into_iter()
                .map(|value| MirArg {
                    name: None,
                    value: Operand::Int(value),
                    writeback_place: None,
                })
                .collect(),
            type_args: Default::default(),
        },
    }
}

fn branch_locations(function: &MirFunction) -> (Vec<Option<u32>>, Vec<Option<usize>>) {
    let labels = function
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.label.as_str(), index))
        .collect::<HashMap<_, _>>();
    let successors = function
        .blocks
        .iter()
        .map(|block| {
            let mut targets = mir::terminator_successors(&block.terminator)
                .into_iter()
                .map(|label| labels[label])
                .collect::<Vec<_>>();
            targets.sort_unstable();
            targets.dedup();
            targets
        })
        .collect::<Vec<_>>();
    let entry = labels[function.entry.as_str()];
    let (order, parents) = dominators(entry, &successors);
    let mut locations = vec![None; function.blocks.len()];
    for index in order {
        let block = &function.blocks[index];
        locations[index] = block
            .instructions
            .iter()
            .rev()
            .find_map(|instruction| match instruction {
                Instruction::SourceLocation { line, .. } => Some(*line),
                _ => None,
            })
            .or(locations[parents[index]]);
    }
    let mut incoming = vec![0; function.blocks.len()];
    for &target in successors.iter().flatten() {
        incoming[target] += 1;
    }
    let match_next = function
        .blocks
        .iter()
        .map(|block| {
            let Terminator::Match {
                scrutinee: Operand::Place(place) | Operand::MovePlace(place),
                arms,
                otherwise,
            } = &block.terminator
            else {
                return None;
            };
            let next = labels[otherwise.as_str()];
            let successor = &function.blocks[next];
            // The ownership checker proves an exhaustive match by following
            // a release-only fall-through block that matches the same place.
            // Count this edge indirectly so the checker can still follow it.
            if next != entry
                && incoming[next] == 1
                && !arms.iter().any(|arm| arm.wildcard)
                && successor
                    .instructions
                    .iter()
                    .all(|instruction| matches!(instruction, Instruction::Release { .. }))
                && matches!(
                    &successor.terminator,
                    Terminator::Match {
                        scrutinee: Operand::Place(next_place) | Operand::MovePlace(next_place),
                        ..
                    } if next_place == place
                )
            {
                Some(next)
            } else {
                None
            }
        })
        .collect();
    (locations, match_next)
}

// Compute immediate dominators in reverse postorder. Each parent is visited
// before all the blocks that inherit its source location.
fn dominators(entry: usize, successors: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let mut order = Vec::new();
    let mut visited = vec![false; successors.len()];
    let mut pending = vec![(entry, false)];
    while let Some((index, expanded)) = pending.pop() {
        if expanded {
            order.push(index);
        } else if !std::mem::replace(&mut visited[index], true) {
            pending.push((index, true));
            pending.extend(
                successors[index]
                    .iter()
                    .map(|&successor| (successor, false)),
            );
        }
    }
    order.reverse();
    let mut ranks = vec![usize::MAX; successors.len()];
    let mut predecessors = vec![Vec::new(); successors.len()];
    for (rank, &index) in order.iter().enumerate() {
        ranks[index] = rank;
        for &successor in &successors[index] {
            predecessors[successor].push(index);
        }
    }
    let mut parents = vec![usize::MAX; successors.len()];
    parents[entry] = entry;
    loop {
        let mut changed = false;
        for &index in &order[1..] {
            let parent = predecessors[index]
                .iter()
                .copied()
                .filter(|&candidate| parents[candidate] != usize::MAX)
                .reduce(|mut a, mut b| {
                    while a != b {
                        while ranks[a] > ranks[b] {
                            a = parents[a];
                        }
                        while ranks[b] > ranks[a] {
                            b = parents[b];
                        }
                    }
                    a
                })
                .expect("reachable blocks have a visited predecessor");
            changed |= parents[index] != parent;
            parents[index] = parent;
        }
        if !changed {
            return (order, parents);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("aura-mir-coverage-{}-{stamp}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn package_coverage_starts_uncovered_and_accumulates_across_entries() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("packages")
            .join("test_coverage");
        // Checking a package can write a lockfile. Use a private directory
        // so the test never writes to the checked-in example.
        let temp = TempDir::new();
        let root = &temp.0;
        for (directory, name) in [("src", "subject.au"), ("tests", "coverage.au")] {
            std::fs::create_dir(root.join(directory)).unwrap();
            std::fs::copy(
                source.join(directory).join(name),
                root.join(directory).join(name),
            )
            .unwrap();
        }
        std::fs::copy(source.join("Aura.toml"), root.join("Aura.toml")).unwrap();
        let path = root.join("tests").join("coverage.au");
        let mut coverage = Coverage::default();
        let module = coverage.lower_test_file(&path).unwrap();
        let report = coverage.report();
        assert!(report
            .iter()
            .flat_map(|file| file.lines.values())
            .all(|&hits| hits == 0));
        assert!(report
            .iter()
            .flat_map(|file| &file.branches)
            .all(|edge| !edge.reached));
        for entry in ["test_zero", "test_positive", "test_positive"] {
            crate::run_checked_mir_entry_with_stdout_sink_and_program_args(
                &module,
                Some(entry),
                None,
                Vec::new(),
            )
            .unwrap();
        }
        let report = coverage.report();
        let subject = report
            .iter()
            .find(|file| file.path.ends_with("subject.au"))
            .unwrap();
        assert_eq!(subject.lines, BTreeMap::from([(3, 3), (4, 2), (5, 1)]));
        assert_eq!(
            subject
                .branches
                .iter()
                .map(|edge| edge.hits)
                .collect::<Vec<_>>(),
            // The `if`, then the `ensures` check, which always holds.
            [2, 1, 3, 0]
        );
    }

    #[test]
    fn branch_counts_for_range_distinguish_break_from_natural_exit() {
        let temp = TempDir::new();
        let path = temp.0.join("ranges.au");
        std::fs::write(
            &path,
            "\
def accumulate_range(values: Range, stop: bool) -> int64:
    mut total = 0
    for item in values:
        if stop:
            break
        total += item
    return total

def main():
    assert accumulate_range(range(3), false) == 3
    assert accumulate_range(range(3), true) == 0
",
        )
        .unwrap();
        let mut coverage = Coverage::default();
        let checked = coverage.lower_test_file(&path).unwrap();
        crate::run_checked_mir_entry_with_stdout_sink_and_program_args(
            &checked,
            None,
            None,
            Vec::new(),
        )
        .unwrap();
        let report = coverage.report();
        let range_outcomes = report[0]
            .branches
            .iter()
            .filter(|branch| branch.line == 3)
            .map(|branch| branch.hits)
            .collect::<Vec<_>>();
        assert_eq!(range_outcomes, [4, 1]);
    }

    #[test]
    fn probes_preserve_exhaustive_match_ownership() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("enums")
            .join("match_borrow_mut_fields.au");
        let temp = TempDir::new();
        let path = temp.0.join("match_borrow_mut_fields.au");
        std::fs::copy(example, &path).unwrap();
        let mut coverage = Coverage::default();
        let module = coverage.lower_test_file(&path).unwrap();
        let run = crate::run_checked_mir_entry_with_stdout_sink_and_program_args(
            &module,
            None,
            None,
            Vec::new(),
        )
        .unwrap();
        assert_eq!(run.stdout, "9\n11\n");
    }

    #[test]
    fn match_fallthrough_counts_sum_only_the_later_outcomes() {
        let temp = TempDir::new();
        let path = temp.0.join("choices.au");
        std::fs::write(
            &path,
            "\
enum Choice:
    First
    Second
    Third

def classify(value: Choice) -> int64:
    match value:
        case First:
            return 1
        case Second:
            return 2
        case Third:
            return 3

def main():
    assert classify(Choice.First) == 1
    assert classify(Choice.Second) == 2
    assert classify(Choice.Second) == 2
    assert classify(Choice.Third) == 3
    assert classify(Choice.Third) == 3
    assert classify(Choice.Third) == 3
",
        )
        .unwrap();
        let mut coverage = Coverage::default();
        let module = coverage.lower_test_file(&path).unwrap();
        crate::run_checked_mir_entry_with_stdout_sink_and_program_args(
            &module,
            None,
            None,
            Vec::new(),
        )
        .unwrap();
        let report = coverage.report();
        let outcomes = report[0]
            .branches
            .iter()
            .filter(|branch| branch.line == 7)
            .map(|branch| branch.hits)
            .collect::<Vec<_>>();
        assert_eq!(outcomes, [1, 5, 2, 3, 3, 0]);
    }

    #[test]
    fn branch_anchors_follow_dominators_across_loops_and_joins() {
        let successors = vec![vec![2, 1], vec![3], vec![3], vec![4, 5], vec![3], vec![]];
        let (order, parents) = dominators(0, &successors);
        assert_eq!(order.first(), Some(&0));
        assert_eq!(parents, [0, 0, 0, 0, 3, 3]);
    }
}
