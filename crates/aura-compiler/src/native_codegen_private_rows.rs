//! A local list of plain-record lists can own one table. Outer appends
//! add empty rows. Each mutation checks the row at the original loan,
//! then appends a complete record. A walk holds a pointer only until
//! its row temporary is released. All other uses keep ordinary lists.

use super::*;
#[path = "native_codegen_row_groups.rs"]
mod groups;
use crate::mir::terminator_place_mentions;
use list_snapshots::root;
use split_parts::named_places;

#[derive(Clone)]
struct Table {
    list: Type,
    element: DirectType,
    record: plain::PlainRecord,
}

#[derive(Default)]
pub(super) struct Rows {
    tables: HashMap<String, Table>,
    groups: HashMap<String, groups::Group>,
    empty: HashSet<String>,
    writes: HashMap<String, (String, Var)>,
    views: HashMap<String, (String, Var, Var)>,
}

impl Rows {
    pub(super) fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    fn claims(&self, name: &str) -> bool {
        self.tables.contains_key(name)
            || self.views.contains_key(name)
            || self.writes.contains_key(name)
            || self.empty.contains(name)
    }
}

#[derive(Default)]
struct Plan<'a> {
    empty: Vec<&'a str>,
    writes: Vec<&'a str>,
    views: Vec<&'a str>,
}

type Site<'a> = (usize, usize, &'a Instruction);

struct Uses<'a> {
    sites: HashMap<&'a str, Vec<Site<'a>>>,
    escapes: HashSet<&'a str>,
}

impl<'a> Uses<'a> {
    fn new(f: &'a MirFunction) -> Self {
        let mut sites = HashMap::<&str, Vec<Site<'_>>>::new();
        let mut escapes = HashSet::new();
        for (b, block) in f.blocks.iter().enumerate() {
            escapes.extend(
                terminator_place_mentions(&block.terminator)
                    .into_iter()
                    .map(root),
            );
            for (i, inst) in block.instructions.iter().enumerate() {
                for name in named_places(inst) {
                    let entries = sites.entry(root(name)).or_default();
                    if !entries
                        .last()
                        .is_some_and(|last| (last.0, last.1) == (b, i))
                    {
                        entries.push((b, i, inst));
                    }
                }
            }
        }
        Self { sites, escapes }
    }

    fn of(&self, name: &str) -> Option<&[Site<'a>]> {
        if self.escapes.contains(name) {
            return None;
        }
        self.sites.get(name).map(Vec::as_slice)
    }
}

fn list_call(inst: &Instruction) -> Option<(&str, ListOp, &str, &[MirArg])> {
    let (
        target,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(op),
                    receiver: Some(Operand::Place(receiver)),
                    receiver_place: Some(place),
                },
            args,
            ..
        },
    ) = range_loops::assigned(inst)?
    else {
        return None;
    };
    (place == receiver
        && root(target) != receiver
        && args
            .iter()
            .all(|a| a.writeback_place.is_none() && a.name.is_none()))
    .then_some((target, *op, receiver, args))
}

/// Only the iterator's own unchecked fetch follows the matching range
/// fact. A user index, copy, nested loan or escaping result disqualifies
/// the entire table.
fn walk(f: &MirFunction, uses: &Uses<'_>, at: Site<'_>, name: &str, table: &str) -> Option<()> {
    let mut fetched = false;
    for &(b, i, inst) in uses.of(name)? {
        if (b, i) == (at.0, at.1) {
            continue;
        }
        match inst {
            Instruction::Release { place } if place == name => continue,
            Instruction::IndexInRange { list, .. } if list == name => continue,
            _ => (),
        }
        match list_call(inst)? {
            (_, ListOp::Len, row, []) if row == name => (),
            (_, ListOp::IndexUnchecked, row, [arg, _, _]) if row == name => {
                let Operand::Place(index) = &arg.value else {
                    return None;
                };
                if !matches!(&f.blocks[b].instructions[i.checked_sub(1)?],
                    Instruction::IndexInRange { list, index: proved } if list == name && index == proved)
                {
                    return None;
                }
                fetched = true;
            }
            _ => return None,
        }
    }
    (fetched && source_stable_until_release(f, at.0, at.1 + 1, table, name)).then_some(())
}

fn plan<'a>(
    f: &'a MirFunction,
    uses: &Uses<'a>,
    init: &Instruction,
    name: &str,
    ty: &Type,
) -> Option<Plan<'a>> {
    let mut plan = Plan::default();
    for &(b, i, inst) in uses.of(name)? {
        if std::ptr::eq(init, inst)
            || matches!(inst, Instruction::Release { place } if place == name)
        {
            continue;
        }
        if let Instruction::BeginElementLoan {
            source,
            loan,
            mutable: true,
            projection,
            ..
        } = inst
        {
            if source != name || !projection.is_empty() {
                return None;
            }
            let [(_, _, open), (body, _, push), (end, last, Instruction::EndLoan { loan: closed })] =
                uses.of(loan)?
            else {
                return None;
            };
            if !std::ptr::eq(*open, inst)
                || *body != b
                || *end != b
                || closed != loan
                || !matches!(list_call(push)?, (_, ListOp::Push, p, [arg]) if p == loan &&
                    matches!(&arg.value, Operand::Place(record) if root(record) != loan && root(record) != name))
                || f.blocks[b].instructions[i + 1..*last]
                    .iter()
                    .any(|step| named_places(step).iter().any(|p| root(p) == name))
            {
                return None;
            }
            plan.writes.push(loan);
            continue;
        }
        let (target, op, receiver, args) = list_call(inst)?;
        if receiver != name {
            return None;
        }
        match (op, args) {
            (ListOp::Push, [arg]) => {
                let Operand::MovePlace(empty) = &arg.value else {
                    return None;
                };
                let [(
                    block,
                    start,
                    Instruction::Assign {
                        target,
                        value:
                            Rvalue::VecLiteral {
                                elements,
                                element_type,
                            },
                    },
                ), (_, _, push)] = uses.of(empty)?
                else {
                    return None;
                };
                if !empty.starts_with("%t")
                    || empty != target
                    || *block != b
                    || *start + 1 != i
                    || !elements.is_empty()
                    || element_type != ty
                    || !std::ptr::eq(*push, inst)
                {
                    return None;
                }
                plan.empty.push(empty);
            }
            (ListOp::Len, []) => (),
            (ListOp::Index | ListOp::IndexUnchecked, [_, _, _])
                if target.starts_with("%t") && !target.contains(['.', '[']) =>
            {
                walk(f, uses, (b, i, inst), target, name)?;
                plan.views.push(target);
            }
            _ => return None,
        }
    }
    (!plan.empty.is_empty() && !plan.writes.is_empty() && !plan.views.is_empty()).then_some(plan)
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_private_rows(&mut self, f: &MirFunction) -> Result<(), String> {
        let mut uses = None;
        for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
            let Some((
                name,
                Rvalue::VecLiteral {
                    elements,
                    element_type: Type::Named(list, row),
                },
            )) = range_loops::assigned(inst)
            else {
                continue;
            };
            let [ty] = row.as_slice() else {
                continue;
            };
            if !elements.is_empty()
                || list != "list"
                || name.contains(['.', '['])
                || f.params.iter().any(|p| p.name == name)
                || !self.owns_counted_handle(name)
            {
                continue;
            }
            let Some(element @ DirectType::PlainClass(_)) = direct_type(ty, &self.classes) else {
                continue;
            };
            let Some(plan) = plan(f, uses.get_or_insert_with(|| Uses::new(f)), inst, name, ty)
            else {
                continue;
            };
            if plan.views.iter().any(|&v| {
                !self.lent_elements.contains_key(v)
                    || self.element_promotions.values().flatten().any(|p| p == v)
            }) {
                continue;
            }
            let Some(record) = self.plain_record(&element)? else {
                continue;
            };
            if record.stride() == 0 {
                continue;
            }
            let DirectType::Opaque(list) = self.local_type(name)? else {
                continue;
            };
            self.private_rows.tables.insert(
                name.into(),
                Table {
                    list,
                    element,
                    record,
                },
            );
            self.private_rows
                .empty
                .extend(plan.empty.into_iter().map(String::from));
            for loan in plan.writes {
                let at = self.declare_word_var();
                self.private_rows
                    .writes
                    .insert(loan.into(), (name.into(), at));
            }
            for view in plan.views {
                let data = self.declare_word_var();
                let len = self.declare_word_var();
                self.private_rows
                    .views
                    .insert(view.into(), (name.into(), data, len));
            }
        }
        // Snapshots read ordinary list headers. Row views already hold
        // the only two words needed for their entire lifetime.
        if !self.private_rows.is_empty() {
            self.list_snapshots
                .retain(|s| !self.private_rows.claims(&s.region.list));
            if let Some(uses) = &uses {
                self.plan_row_groups(f, uses)?;
            }
        }
        Ok(())
    }

    fn table_word(&mut self, table: &str) -> Result<Val, String> {
        let var = self.local_vars(table)?[0];
        Ok(self.builder.use_var(var))
    }

    pub(super) fn compile_private_row(&mut self, inst: &Instruction) -> Result<bool, String> {
        if let Instruction::BeginElementLoan {
            source,
            selector,
            loan,
            span,
            ..
        } = inst
        {
            if let Some((_, at)) = self.private_rows.writes.get(loan) {
                let at = *at;
                let table = self.table_word(source)?;
                let index = self.load_operand(selector)?.values[0];
                let (line, col) = self.span_operands(*span);
                let call = self.builder.call(
                    self.runtime[RuntimeFn::RowsIndex],
                    &[table, index, line, col],
                );
                self.builder.def_var(at, call.results[0]);
                return Ok(true);
            }
        }
        if let Instruction::EndLoan { loan } = inst {
            return Ok(self.private_rows.writes.contains_key(loan));
        }
        if let Instruction::Release { place } = inst {
            // The table owns the row. No separate handle was installed.
            return Ok(self.private_rows.views.contains_key(place));
        }
        if let Instruction::Assign {
            target,
            value: Rvalue::VecLiteral { .. },
        } = inst
        {
            if let Some(table) = self.private_rows.tables.get(target) {
                let width = self.builder.iconst(types::I64, table.record.stride() / 8);
                let call = self
                    .builder
                    .call(self.runtime[RuntimeFn::RowsNew], &[width]);
                let value = self.owned_opaque_result(call.results, table.list.clone());
                self.store_root(target, value)?;
                return Ok(true);
            }
            return Ok(self.private_rows.empty.contains(target));
        }
        let Some((target, op, receiver, args)) = list_call(inst) else {
            return Ok(false);
        };
        let length = |word| ValueRef {
            values: vec![word],
            ty: DirectType::Scalar(ScalarKind::Int64),
        };
        let result = if self.private_rows.tables.contains_key(receiver) {
            let table = self.table_word(receiver)?;
            match op {
                ListOp::Len => {
                    let call = self
                        .builder
                        .call(self.runtime[RuntimeFn::RowsLen], &[table]);
                    length(call.results[0])
                }
                ListOp::Push => {
                    self.builder
                        .call(self.runtime[RuntimeFn::RowsAdd], &[table]);
                    unit_value(&mut *self.builder)
                }
                ListOp::Index | ListOp::IndexUnchecked => {
                    let (_, data, len) = self.private_rows.views[target];
                    let index = self.load_word(&args[0], ScalarKind::Int64, true)?;
                    let line = self.load_word(&args[1], ScalarKind::Int64, true)?;
                    let col = self.load_word(&args[2], ScalarKind::Int64, true)?;
                    let slot = self.builder.create_sized_stack_slot(8, 3);
                    let out = self.builder.stack_addr(types::I64, slot, 0);
                    let call = self.builder.call(
                        self.runtime[RuntimeFn::RowsView],
                        &[table, index, line, col, out],
                    );
                    self.builder.def_var(data, call.results[0]);
                    let size = self.builder.load(types::I64, MemFlags::trusted(), out, 0);
                    self.builder.def_var(len, size);
                    return Ok(true);
                }
                _ => return Err("unexpected operation on a private table".into()),
            }
        } else if let Some((name, at)) = self.private_rows.writes.get(receiver).cloned() {
            let table = self.table_word(&name)?;
            let at = self.builder.use_var(at);
            let layout = self.private_rows.tables[&name].clone();
            let value = self.load_operand_for_target(&args[0].value, &layout.element)?;
            let value = self.coerce_value(value, &layout.element)?;
            let slot = self.plain_slot(&layout.record);
            self.store_plain_record(&layout.record, &value.values, slot, true);
            self.builder
                .call(self.runtime[RuntimeFn::RowsPush], &[table, at, slot]);
            unit_value(&mut *self.builder)
        } else if let Some((name, data, len)) = self.private_rows.views.get(receiver).cloned() {
            match op {
                ListOp::Len => length(self.builder.use_var(len)),
                ListOp::IndexUnchecked => {
                    let table = self.private_rows.tables[&name].clone();
                    let data = self.builder.use_var(data);
                    let index = self.load_word(&args[0], ScalarKind::Int64, true)?;
                    let offset = self.builder.imul_imm(index, table.record.stride());
                    let address = self.builder.iadd(data, offset);
                    self.load_plain_record(&table.record, address, &table.element)
                }
                _ => return Err("unexpected operation on a private row".into()),
            }
        } else {
            return Ok(false);
        };
        self.store_place(target, result)?;
        Ok(true)
    }
}
