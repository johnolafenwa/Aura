//! Read a nested scalar list through a table of row addresses and lengths.
//! The table belongs to the outer list, which stays confined. It is built
//! once on entry to a loop that can visit rows repeatedly. The row itself
//! is still lent as usual. A rejected table or a runtime lend reads the
//! view from the actual box, and a failed index uses the original trap.

use super::*;
use crate::mir::terminator_place_mentions;
use list_snapshots::{
    mentioned_roots, root, strongly_connected, ListSnapshot, ListSnapshotRegion, ViewWord,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct Table {
    pub(super) base: Var,
    access: i64,
}

#[derive(Clone, Copy)]
struct Row {
    table: Table,
    words: [Var; 3],
}

#[derive(Default)]
pub(super) struct Views {
    rows: HashMap<String, Row>,
    handles: HashMap<Val, Row>,
    pub(super) lending: Option<Var>,
}

/// A row index must itself be in a cycle after removing the loop's
/// entry blocks. One pass over all rows is cheaper without a table.
fn repeated(function: &MirFunction, region: &ListSnapshotRegion) -> HashSet<String> {
    let mut nodes = HashMap::new();
    let mut edges = HashMap::new();
    for b in &function.blocks {
        if region.blocks.contains(&b.label) && !region.entries.iter().any(|(_, to)| *to == b.label)
        {
            nodes.insert(b.label.as_str(), ());
            edges.insert(
                b.label.as_str(),
                direct_terminator_successors(&b.terminator),
            );
        }
    }
    strongly_connected(&nodes, &edges)
        .into_iter()
        .filter(|part| part.len() > 1 || part.iter().any(|label| edges[label].contains(label)))
        .flatten()
        .map(str::to_string)
        .collect()
}

/// The existing list pass excludes escaping lists and mutations of the
/// storage. Here a mutation of even one row must rule the loop out. A
/// loan used to populate the list before the loop is fine only when it
/// ends in the same block.
fn candidates(
    function: &MirFunction,
    region: &ListSnapshotRegion,
    lent: &elements::LentElements,
) -> Option<Vec<String>> {
    let list = region.list.as_str();
    let mut initialized = false;
    let mut targets = Vec::new();
    for block in &function.blocks {
        let inside = region.blocks.contains(&block.label);
        for (i, inst) in block.instructions.iter().enumerate() {
            match inst {
                Instruction::Assign { target, value } if target == list => {
                    if initialized || !matches!(value, Rvalue::VecLiteral { .. }) {
                        return None;
                    }
                    initialized = true;
                }
                Instruction::BeginElementLoan { source, loan, .. }
                    if root(source) == list
                        && (inside
                            || !block.instructions[i + 1..].iter().any(
                                |x| matches!(x, Instruction::EndLoan { loan: end } if end == loan),
                            )) =>
                {
                    return None;
                }
                Instruction::Assign {
                    target,
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    op: RuntimeOp::List(op),
                                    receiver: Some(Operand::Place(source)),
                                    ..
                                },
                            ..
                        },
                } if inside && source == list => match op {
                    ListOp::Len => (),
                    ListOp::Index | ListOp::IndexUnchecked
                        if lent.lists.get(target).is_some_and(|s| s == list) =>
                    {
                        targets.push(target.clone());
                    }
                    _ => return None,
                },
                _ => (),
            }
        }
    }
    if !initialized || targets.is_empty() {
        return None;
    }
    let cycles = repeated(function, region);
    let mut useful = false;
    // No other use of these temporaries can change a row or carry a
    // reference to another entry to the loop.
    for block in &function.blocks {
        if terminator_place_mentions(&block.terminator)
            .into_iter()
            .any(|p| targets.iter().any(|t| t == root(p)))
        {
            return None;
        }
        for inst in &block.instructions {
            let names = mentioned_roots(inst);
            for row in &targets {
                if !names.contains(row.as_str()) {
                    continue;
                }
                match inst {
                    Instruction::Release { place } if place == row => continue,
                    _ if !region.blocks.contains(&block.label) => return None,
                    Instruction::Assign {
                        target,
                        value:
                            Rvalue::Call {
                                callee:
                                    CallTarget::Runtime {
                                        op: RuntimeOp::List(ListOp::Index | ListOp::IndexUnchecked),
                                        receiver: Some(Operand::Place(source)),
                                        ..
                                    },
                                ..
                            },
                    } if target == row && source == list => {
                        useful |= cycles.contains(&block.label);
                    }
                    Instruction::Assign {
                        value:
                            Rvalue::Call {
                                callee:
                                    CallTarget::Runtime {
                                        op:
                                            RuntimeOp::List(
                                                ListOp::Len
                                                | ListOp::IndexScalar(_)
                                                | ListOp::IndexScalarUnchecked(_),
                                            ),
                                        receiver: Some(Operand::Place(source)),
                                        ..
                                    },
                                ..
                            },
                        ..
                    } if source == row => (),
                    Instruction::IndexInRange { list: source, .. } if source == row => (),
                    _ => return None,
                }
            }
        }
    }
    useful.then_some(targets)
}

pub(super) fn plan(
    function: &MirFunction,
    snapshots: &mut Vec<ListSnapshot>,
    lent: &elements::LentElements,
    scalar: impl Fn(&str) -> Option<ScalarElement>,
    mut variable: impl FnMut() -> Var,
) -> Views {
    let mut views = Views::default();
    for snapshot in snapshots.iter_mut() {
        let Some(kind) = scalar(&snapshot.region.list) else {
            continue;
        };
        let Some(rows) = candidates(function, &snapshot.region, lent) else {
            continue;
        };
        let table = Table {
            base: variable(),
            access: scalar_list_slot(kind).0 as i64,
        };
        snapshot.row_table = Some(table);
        for name in rows {
            views.rows.insert(
                name,
                Row {
                    table,
                    words: std::array::from_fn(|_| variable()),
                },
            );
        }
    }
    // The words of a single row are already invariant until the next
    // row is selected. An inner loop need not snapshot them again.
    snapshots.retain(|s| !views.rows.contains_key(&s.region.list));
    views
}

impl FunctionCompiler<'_> {
    pub(super) fn enter_row_table(&mut self, index: usize) -> Result<(), String> {
        if let Some(table) = self.list_snapshots[index].row_table {
            let list = &self.list_snapshots[index].region.list;
            let local = self.local_vars(list)?[0];
            let outer = self.builder.use_var(local);
            let access = self.builder.iconst(types::I64, table.access);
            let result = self
                .builder
                .call(self.runtime[RuntimeFn::VecRowViews], &[outer, access]);
            self.builder.def_var(table.base, result.results[0]);
        }
        Ok(())
    }

    pub(super) fn begin_row_read(&mut self, name: &str) {
        self.row_views.lending = self.row_views.rows.get(name).map(|row| row.table.base);
    }

    /// Called only on the in-bounds path for an outer list of boxes.
    pub(super) fn row_entry(&mut self, table: Var, index: Val) -> Val {
        let base = self.builder.use_var(table);
        let stride = aura_runtime::native_runtime::DIRECT_STR_VIEW_ENTRY_BYTES;
        let offset = self.builder.imul_imm(index, i64::from(stride));
        let address = self.builder.iadd(base, offset);
        let present = self.builder.icmp_imm(IntCC::NotEqual, base, 0);
        self.builder.select(present, address, base)
    }

    pub(super) fn finish_row_read(&mut self, name: &str, handle: Val, entry: Option<Val>) {
        use aura_runtime::native_runtime::{
            DIRECT_STR_VIEW_LEN_OFFSET, DIRECT_STR_VIEW_PTR_OFFSET,
        };
        self.row_views.lending = None;
        let Some(row) = self.row_views.rows.get(name).copied() else {
            return;
        };
        let entry = entry.unwrap_or_else(|| self.builder.iconst(types::I64, 0));
        let table = self.builder.create_block();
        let regular = self.builder.create_block();
        let done = self.builder.create_block();
        for _ in 0..3 {
            self.builder.append_block_param(done, types::I64);
        }
        self.builder.brif(entry, table, &[], regular, &[]);
        self.builder.switch_to_block(table);
        self.builder.seal_block(table);
        let kind = self.builder.iconst(types::I64, row.table.access);
        let len = self.builder.load(
            types::I64,
            MemFlags::trusted(),
            entry,
            DIRECT_STR_VIEW_LEN_OFFSET,
        );
        let data = self.builder.load(
            types::I64,
            MemFlags::trusted(),
            entry,
            DIRECT_STR_VIEW_PTR_OFFSET,
        );
        self.builder.jump(done, &[kind, len, data]);
        self.builder.switch_to_block(regular);
        self.builder.seal_block(regular);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let words = self.snapshot_view_words(handle, &layout);
        self.builder.jump(done, &words);
        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        for (index, var) in row.words.into_iter().enumerate() {
            let word = self.builder.block_params(done)[index];
            self.builder.def_var(var, word);
        }
    }

    pub(super) fn row_handle(&mut self, name: &str, handle: Val) -> Option<Val> {
        let row = self.row_views.rows.get(name).copied()?;
        let own = self.builder.iadd_imm(handle, 0);
        self.row_views.handles.insert(own, row);
        Some(own)
    }

    pub(super) fn row_word(&mut self, handle: Val, word: ViewWord) -> Option<Val> {
        let row = self.row_views.handles.get(&handle)?;
        let index = match word {
            ViewWord::Access => 0,
            ViewWord::Len => 1,
            ViewWord::Elements => 2,
            ViewWord::Room => return None,
        };
        Some(self.builder.use_var(row.words[index]))
    }
}
