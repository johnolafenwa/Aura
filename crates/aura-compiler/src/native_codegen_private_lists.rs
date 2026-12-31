//! Storage for small private lists. A nonempty literal of int64 with
//! only indexed reads, updates and length queries can live in the frame.
//! A new execution of the literal writes every element before any read.
//! The same use index also checks the private rows transformation.

use super::*;
use crate::mir::terminator_place_mentions;
use list_snapshots::root;
use split_parts::named_places;

pub(super) type Site<'a> = (usize, usize, &'a Instruction);

pub(super) struct Uses<'a> {
    sites: HashMap<&'a str, Vec<Site<'a>>>,
    escapes: HashSet<&'a str>,
}

impl<'a> Uses<'a> {
    pub(super) fn new(f: &'a MirFunction) -> Self {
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
                    if entries.last().is_none_or(|last| (last.0, last.1) != (b, i)) {
                        entries.push((b, i, inst));
                    }
                }
            }
        }
        Self { sites, escapes }
    }

    pub(super) fn of(&self, name: &str) -> Option<&[Site<'a>]> {
        if self.escapes.contains(name) {
            return None;
        }
        self.sites.get(name).map(Vec::as_slice)
    }
}

pub(super) fn list_call(inst: &Instruction) -> Option<(&str, ListOp, &str, &[MirArg])> {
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
        && args.iter().all(|a| a.writeback_place.is_none())
        && (args.iter().all(|a| a.name.is_none())
            || matches!(
                op,
                ListOp::IndexScalar(_) | ListOp::Index | ListOp::IndexUnchecked
            ) && crate::mir::checks::is_proved_read(args)))
    .then_some((target, *op, receiver, args))
}

#[derive(Clone, Copy)]
pub(super) struct Fixed {
    slot: crate::native_backend::Slot,
    len: i64,
}

/// Require a single definition, no alias and at least one update.
/// Unchecked iteration carries other uses and keeps its normal storage.
fn indexed_only(uses: &Uses<'_>, init: &Instruction, name: &str) -> bool {
    let Some(sites) = uses.of(name) else {
        return false;
    };
    let mut written = false;
    for &(_, _, inst) in sites {
        if std::ptr::eq(inst, init)
            || matches!(inst, Instruction::Release { place } if place == name)
        {
            continue;
        }
        let Some((target, op, receiver, args)) = list_call(inst) else {
            return false;
        };
        // The two mentions are the receiver and its write-back place.
        if receiver != name
            || target.contains(['.', '['])
            || named_places(inst)
                .iter()
                .filter(|p| root(p) == name)
                .count()
                != 2
        {
            return false;
        }
        match (op, args) {
            (ListOp::Len | ListOp::IsEmpty, []) => {}
            (ListOp::IndexScalar(ScalarElement::Int64), [_, _, _]) => {}
            (ListOp::SetIndexScalar(ScalarElement::Int64), [_, _, _, _]) => written = true,
            _ => return false,
        }
    }
    written
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_private_lists(&mut self, f: &MirFunction) {
        // Limit the aggregate increase in frame size to 512 bytes.
        let mut remaining = 64;
        let mut uses = None;
        for inst in f.blocks.iter().flat_map(|b| &b.instructions) {
            let Some((
                name,
                Rvalue::VecLiteral {
                    elements,
                    element_type,
                },
            )) = range_loops::assigned(inst)
            else {
                continue;
            };
            let len = elements.len();
            if len == 0
                || len > remaining
                || *element_type != Type::named("int64")
                || name.contains(['.', '['])
                || f.params.iter().any(|p| p.name == name)
                || !self.owns_counted_handle(name)
                || !matches!(self.variable_types.get(name),
                    Some(DirectType::Opaque(Type::Named(n, a))) if n == "list" && a.as_slice() == std::slice::from_ref(element_type))
                || !indexed_only(uses.get_or_insert_with(|| Uses::new(f)), inst, name)
            {
                continue;
            }
            let slot = self.builder.create_sized_stack_slot(8 * len as u32, 3);
            self.private_lists.insert(
                name.into(),
                Fixed {
                    slot,
                    len: len as i64,
                },
            );
            remaining -= len;
        }
        // A frame slot has no list header for a loop to snapshot.
        if !self.private_lists.is_empty() {
            self.list_snapshots
                .retain(|s| !self.private_lists.contains_key(&s.region.list));
        }
    }

    fn private_list_address(
        &mut self,
        list: Fixed,
        index: Val,
        line: &MirArg,
        column: &MirArg,
    ) -> Result<Val, String> {
        let len = self.builder.iconst(types::I64, list.len);
        let negative = self.builder.icmp_imm(IntCC::SignedLessThan, index, 0);
        let from_end = self.builder.iadd(index, len);
        let position = self.builder.select(negative, from_end, index);
        // The unsigned comparison also catches a still-negative index.
        let bad = self
            .builder
            .icmp(IntCC::UnsignedGreaterThanOrEqual, position, len);
        let fail = self.builder.create_block();
        let valid = self.builder.create_block();
        self.builder.set_cold_block(fail);
        self.builder.brif(bad, fail, &[], valid, &[]);
        self.builder.switch_to_block(fail);
        self.builder.seal_block(fail);
        let line = self.load_word(line, ScalarKind::Int32, false)?;
        let column = self.load_word(column, ScalarKind::Int32, false)?;
        self.builder.call(
            self.runtime[RuntimeFn::VecBounds],
            &[index, len, line, column],
        );
        self.builder.trap(TrapCode::User(2));
        self.builder.switch_to_block(valid);
        self.builder.seal_block(valid);
        let offset = self.builder.imul_imm(position, 8);
        let base = self.builder.stack_addr(types::I64, list.slot, 0);
        Ok(self.builder.iadd(base, offset))
    }

    pub(super) fn compile_private_list(&mut self, inst: &Instruction) -> Result<bool, String> {
        let int64 = ScalarKind::Int64;
        if let Some((name, Rvalue::VecLiteral { elements, .. })) = range_loops::assigned(inst) {
            let Some(&list) = self.private_lists.get(name) else {
                return Ok(false);
            };
            let base = self.builder.stack_addr(types::I64, list.slot, 0);
            for (i, element) in elements.iter().enumerate() {
                let loaded = self.load_operand_with_integer_hint(element, Some(int64))?;
                let word = self
                    .coerce_value(loaded, &DirectType::Scalar(int64))?
                    .values[0];
                self.builder
                    .store(MemFlags::trusted(), word, base, 8 * i as i32);
            }
            return Ok(true);
        }
        let Some((target, op, receiver, args)) = list_call(inst) else {
            return Ok(false);
        };
        let Some(&list) = self.private_lists.get(receiver) else {
            return Ok(false);
        };
        let integer = |v| ValueRef {
            ty: DirectType::Scalar(int64),
            values: vec![v],
        };
        let result = match op {
            ListOp::Len => integer(self.builder.iconst(types::I64, list.len)),
            ListOp::IsEmpty => ValueRef {
                ty: DirectType::Scalar(ScalarKind::Bool),
                values: vec![self.builder.iconst(types::I64, 0)],
            },
            ListOp::IndexScalar(_) => {
                let index = self.load_word(&args[0], int64, false)?;
                let ptr = self.private_list_address(list, index, &args[1], &args[2])?;
                integer(self.builder.load(types::I64, MemFlags::trusted(), ptr, 0))
            }
            ListOp::SetIndexScalar(_) => {
                let index = self.load_word(&args[0], int64, false)?;
                let value = self.load_word(&args[1], int64, true)?;
                let ptr = self.private_list_address(list, index, &args[2], &args[3])?;
                self.builder.store(MemFlags::trusted(), value, ptr, 0);
                unit_value(&mut *self.builder)
            }
            _ => unreachable!(),
        };
        self.store_root(target, result)?;
        Ok(true)
    }
}
