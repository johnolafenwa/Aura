//! Collects source coverage in the MIR interpreter without modifying ordinary MIR.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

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

pub(crate) fn host_metadata() -> HostBuiltinMetadata {
    HostBuiltinMetadata {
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
    }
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
        Ok(CheckedMirModule(module))
    }

    pub fn report(&self) -> Vec<FileReport> {
        let counts = self.session.snapshot();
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
    let locations = branch_locations(function);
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
        if edges.len() < 2 {
            continue;
        }
        let outcomes = sites.branches.entry(site).or_insert_with(|| {
            edges
                .iter()
                .map(|_| Counter::Direct(session.add_counter()))
                .collect()
        });
        for (edge, counter) in edges.iter_mut().zip(outcomes) {
            if let Counter::Direct(index) = *counter {
                add_edge_probe(edge, index);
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

fn branch_locations(function: &MirFunction) -> Vec<Option<u32>> {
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
            mir::terminator_successors(&block.terminator)
                .into_iter()
                .map(|label| labels[label])
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let (order, parents) = dominators(labels[function.entry.as_str()], &successors);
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
    locations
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
        assert_eq!(subject.lines, BTreeMap::from([(2, 3), (3, 2), (4, 1)]));
        assert_eq!(
            subject
                .branches
                .iter()
                .map(|edge| edge.hits)
                .collect::<Vec<_>>(),
            [2, 1]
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
    fn branch_anchors_follow_dominators_across_loops_and_joins() {
        let successors = vec![vec![2, 1], vec![3], vec![3], vec![4, 5], vec![3], vec![]];
        let (order, parents) = dominators(0, &successors);
        assert_eq!(order.first(), Some(&0));
        assert_eq!(parents, [0, 0, 0, 0, 3, 3]);
    }
}
