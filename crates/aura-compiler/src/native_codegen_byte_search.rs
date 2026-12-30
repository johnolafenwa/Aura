//! Skip runs of nonmatching bytes at the head of a search loop.
//!
//! Each skipped iteration only compares a byte, advances one local
//! index and crosses a safepoint. The original loop handles the first
//! match, short inputs, negative indices and any yielding iteration.

use super::*;
use super::{private_lists::list_call, range_loops::assigned};
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

pub(super) struct Search {
    list: String,
    index: String,
    needle: String,
}

fn copy(inst: &Instruction) -> Option<(&str, &str)> {
    let (temp, Rvalue::Use(Operand::Place(name))) = assigned(inst)? else {
        return None;
    };
    Some((temp, name))
}

fn branch<'a>(block: &'a BasicBlock, flag: &str) -> Option<(&'a str, &'a str)> {
    let Terminator::Branch {
        condition: Operand::Place(test),
        then_label,
        else_label,
    } = &block.terminator
    else {
        return None;
    };
    (flag == test).then_some((then_label, else_label))
}

fn binary(inst: &Instruction, expected: BinaryOp) -> Option<(&str, &str, &str)> {
    let (
        name,
        Rvalue::Binary {
            op,
            left: Operand::Place(left),
            right: Operand::Place(right),
            ..
        },
    ) = assigned(inst)?
    else {
        return None;
    };
    (*op == expected).then_some((name, left, right))
}

/// The test must read the length of the very list being searched.
fn bound(header: &BasicBlock) -> Option<(&str, &str, &str)> {
    let [read, len, test] = header.instructions.as_slice() else {
        return None;
    };
    let (at, index) = copy(read)?;
    let (length, ListOp::Len, list, []) = list_call(len)? else {
        return None;
    };
    let (flag, left, right) = binary(test, BinaryOp::Less)?;
    if left != at || right != length {
        return None;
    }
    Some((index, list, branch(header, flag)?.0))
}

/// A single checked read and an equality test, in either operand order.
fn comparison<'a>(body: &'a BasicBlock, list: &str, index: &str) -> Option<(&'a str, &'a str)> {
    let [prefix @ .., read, get, test] = body.instructions.as_slice() else {
        return None;
    };
    let (at, name) = copy(read)?;
    let (byte, ListOp::IndexScalar(ScalarElement::Uint8), source, [key, line, col]) =
        list_call(get)?
    else {
        return None;
    };
    if name != index
        || list != source
        || !matches!(&key.value, Operand::Place(i) if i == at)
        || !matches!(line.value, Operand::Int(_))
        || !matches!(col.value, Operand::Int(_))
    {
        return None;
    }
    let (flag, left, right) = binary(test, BinaryOp::Eq)?;
    let needle = if byte == left {
        right
    } else if byte == right {
        left
    } else {
        return None;
    };
    // MIR saves a left-hand needle before evaluating the index.
    let needle = match prefix {
        [] => needle,
        [save] => {
            let (temp, name) = copy(save)?;
            if temp != needle {
                return None;
            }
            name
        }
        _ => return None,
    };
    Some((needle, branch(body, flag)?.1))
}

fn advances_one(step: &BasicBlock, index: &str) -> Option<()> {
    let [read, unit, add, write] = step.instructions.as_slice() else {
        return None;
    };
    let (at, name) = copy(read)?;
    let (one, Rvalue::Use(Operand::Int(1))) = assigned(unit)? else {
        return None;
    };
    let (sum, left, right) = binary(add, BinaryOp::Add)?;
    let (target, value) = copy(write)?;
    (name == index && left == at && right == one && target == index && value == sum).then_some(())
}

fn plan(
    function: &MirFunction,
    blocks: &HashMap<&str, &BasicBlock>,
    back: &BasicBlock,
) -> Option<Search> {
    let header = fills::next(back, blocks)?;
    let (index, list, body) = bound(header)?;
    let body = *blocks.get(body)?;
    let (needle, miss) = comparison(body, list, index)?;
    let mut step = *blocks.get(miss)?;
    if step.instructions.is_empty() {
        step = fills::next(step, blocks)?;
    }
    advances_one(step, index)?;
    if fills::next(step, blocks)?.label != back.label {
        return None;
    }
    let ty = |name: &str| {
        function
            .local_types
            .iter()
            .find(|l| l.name == name)
            .map(|l| &l.ty)
            .or_else(|| {
                function
                    .params
                    .iter()
                    .find(|p| p.name == name)
                    .map(|p| &p.ty)
            })
    };
    if ty(index)? != &Type::named("int64")
        || ty(needle)? != &Type::named("uint8")
        || !matches!(ty(list)?, Type::Named(name, args) if name == "list" && args == &[Type::named("uint8")])
        || function.params.iter().any(|p| p.name == index)
        || [index, list, needle].iter().any(|s| s.contains(['.', '[']))
    {
        return None;
    }

    // The index is the only visible write. A temporary cannot be an
    // input to the next iteration or be read after leaving the loop.
    let mut temps = HashSet::new();
    let (_, arithmetic) = step.instructions.split_last()?;
    for inst in header
        .instructions
        .iter()
        .chain(&body.instructions)
        .chain(arithmetic)
    {
        let (name, _) = assigned(inst)?;
        if !name.starts_with("%t") || [index, list, needle].contains(&name) || !temps.insert(name) {
            return None;
        }
    }
    let mut mentions = vec![];
    for block in &function.blocks {
        if [header, body, step].iter().any(|b| std::ptr::eq(*b, block)) {
            continue;
        }
        mentions.clear();
        for inst in &block.instructions {
            instruction_place_mentions(inst, &mut mentions);
        }
        mentions.extend(terminator_place_mentions(&block.terminator));
        if mentions
            .iter()
            .any(|name| temps.contains(list_snapshots::root(name)))
        {
            return None;
        }
    }
    Some(Search {
        index: index.into(),
        list: list.into(),
        needle: needle.into(),
    })
}

pub(super) fn plans(f: &MirFunction) -> HashMap<String, Search> {
    let mut searches = HashMap::new();
    let mut blocks = None;
    for back in &f.blocks {
        if !matches!(back.instructions.as_slice(), [Instruction::Safepoint]) {
            continue;
        }
        let blocks =
            blocks.get_or_insert_with(|| f.blocks.iter().map(|b| (b.label.as_str(), b)).collect());
        if let Some(search) = plan(f, blocks, back) {
            let header = fills::next(back, blocks).expect("a search has a header");
            searches.insert(header.label.clone(), search);
        }
    }
    searches
}

impl FunctionCompiler<'_> {
    pub(super) fn emit_byte_search(&mut self, search: Search) -> Result<(), String> {
        for name in [&search.list, &search.index, &search.needle] {
            if !self.variables.contains_key(name)
                || self.view_places.contains_key(name)
                || self.loan_locals.contains(name)
                || self.scalar_stacks.contains_key(name)
                || self.private_lists.contains_key(name)
            {
                return Ok(());
            }
        }
        let list = self.load_place(&search.list)?.values[0];
        let start = self.load_place(&search.index)?.values[0];
        let needle = self.load_place(&search.needle)?.values[0];
        let bound = self.builder.create_block();
        let scan = self.builder.create_block();
        let advance = self.builder.create_block();
        let found = self.builder.create_block();
        let scalar = self.builder.create_block();
        self.builder.append_block_param(scan, types::I64);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        self.emit_list_access_check(
            list,
            aura_runtime::native_runtime::DirectListAccess::Uint8,
            &layout,
            scalar,
            bound,
        );

        self.builder.switch_to_block(bound);
        self.builder.seal_block(bound);
        let length = self.list_view_word(list, list_snapshots::ViewWord::Len);
        let base = self.list_view_word(list, list_snapshots::ViewWord::Elements);
        let available = self.builder.isub(length, start);
        // Each miss traverses one safepoint. Leave the yielding iteration
        // to the original loop, including the call that refreshes its fuel.
        let budget = self
            .safepoint_fuel
            .map(|var| (var, self.builder.use_var(var)));
        let count = if let Some((_, fuel)) = budget {
            let limit = self.builder.iadd_imm(fuel, -1);
            let shorter = self.builder.icmp(IntCC::SignedLessThan, available, limit);
            self.builder.select(shorter, available, limit)
        } else {
            available
        };
        let ordinary = self
            .builder
            .icmp_imm(IntCC::SignedGreaterThanOrEqual, start, 0);
        let fits = self
            .builder
            .icmp_imm(IntCC::SignedGreaterThanOrEqual, length, 0);
        let valid = self.builder.band(ordinary, fits);
        let wide = self
            .builder
            .icmp_imm(IntCC::SignedGreaterThanOrEqual, count, 16);
        let ready = self.builder.band(valid, wide);
        let end = self.builder.iadd(start, count);
        let last = self.builder.iadd_imm(end, -16);
        self.builder.brif(ready, scan, &[start], scalar, &[]);

        // The final load may overlap the preceding load. The overlap is
        // known to contain no match. Every load stays in [start, end).
        self.builder.switch_to_block(scan);
        let pos = self.builder.block_params(scan)[0];
        let address = self.builder.iadd(base, pos);
        let lane = self
            .builder
            .memory_access(
                crate::native_backend::MemoryAccess::FindByte16,
                types::I64,
                &[address, needle],
            )
            .expect("a byte search returns a lane");
        let hit = self.builder.icmp_imm(IntCC::NotEqual, lane, 16);
        let done = self.builder.icmp(IntCC::Equal, pos, last);
        let leave = self.builder.bor(hit, done);
        self.builder.brif(leave, found, &[], advance, &[]);

        self.builder.switch_to_block(advance);
        self.builder.seal_block(advance);
        let next = self.builder.iadd_imm(pos, 16);
        let full = self.builder.icmp(IntCC::SignedLessThan, next, last);
        let next = self.builder.select(full, next, last);
        self.builder.jump(scan, &[next]);
        self.builder.seal_block(scan);

        self.builder.switch_to_block(found);
        self.builder.seal_block(found);
        let next = self.builder.iadd(pos, lane);
        if let Some((var, fuel)) = budget {
            let skipped = self.builder.isub(next, start);
            let left = self.builder.isub(fuel, skipped);
            self.builder.def_var(var, left);
        }
        self.store_place(
            &search.index,
            ValueRef {
                values: vec![next],
                ty: DirectType::Scalar(ScalarKind::Int64),
            },
        )?;
        self.builder.jump(scalar, &[]);
        self.builder.switch_to_block(scalar);
        self.builder.seal_block(scalar);
        Ok(())
    }
}
