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
    needle: Operand,
    limit: Option<String>,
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

struct Comparison<'a> {
    list: &'a str,
    index: &'a str,
    needle: Operand,
    miss: &'a str,
}

/// A checked byte read and a test, in either operand order. A left-hand
/// needle is saved before the index. A literal can occur on either side.
fn comparison(block: &BasicBlock, op: BinaryOp) -> Option<Comparison<'_>> {
    let (test, inputs) = block.instructions.split_last()?;
    let (read, get, saved) = match inputs {
        [read, get] => (read, get, None),
        [read, get, load] if list_call(get).is_some() => (read, get, Some(load)),
        [load, read, get] => (read, get, Some(load)),
        _ => return None,
    };
    let (at, index) = copy(read)?;
    let (byte, ListOp::IndexScalar(ScalarElement::Uint8), list, [key, line, col]) = list_call(get)?
    else {
        return None;
    };
    if !matches!(&key.value, Operand::Place(i) if i == at)
        || !matches!(line.value, Operand::Int(_))
        || !matches!(col.value, Operand::Int(_))
    {
        return None;
    }
    let (flag, left, right) = binary(test, op)?;
    let other = if byte == left {
        right
    } else if byte == right {
        left
    } else {
        return None;
    };
    let needle = if let Some(saved) = saved {
        let (temp, Rvalue::Use(value)) = assigned(saved)? else {
            return None;
        };
        if temp != other {
            return None;
        }
        value.clone()
    } else {
        Operand::Place(other.to_owned())
    };
    let (yes, no) = branch(block, flag)?;
    Some(Comparison {
        list,
        index,
        needle,
        miss: if op == BinaryOp::Eq { no } else { yes },
    })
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

/// Only the index can change across the skipped iterations. A range
/// also binds its loop variable, which the next scalar step overwrites.
struct Loop<'a> {
    read: Comparison<'a>,
    header: &'a BasicBlock,
    body: Option<&'a BasicBlock>,
    step: &'a BasicBlock,
    cursor: &'a str,
    limit: Option<&'a str>,
}

fn while_loop<'a>(
    back: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<Loop<'a>> {
    let header = fills::next(back, blocks)?;
    let (read, body) = if let Some((index, list, body)) = bound(header) {
        let body = *blocks.get(body)?;
        let read = comparison(body, BinaryOp::Eq)?;
        if read.index != index || read.list != list {
            return None;
        }
        (read, Some(body))
    } else {
        // A sentinel search may run off the end. The scalar check at
        // length must still report the original bounds diagnostic.
        (comparison(header, BinaryOp::NotEq)?, None)
    };
    let mut step = *blocks.get(read.miss)?;
    if step.instructions.is_empty() {
        step = fills::next(step, blocks)?;
    }
    advances_one(step, read.index)?;
    if fills::next(step, blocks)?.label != back.label {
        return None;
    }
    Some(Loop {
        cursor: read.index,
        read,
        header,
        body,
        step,
        limit: None,
    })
}

fn counted_loop<'a>(
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
) -> Option<Loop<'a>> {
    let range = fills::range_head(entry, blocks)?;
    let read = comparison(range.body, BinaryOp::Eq)?;
    if read.index != range.binding
        || range.cursor == range.binding
        || range.limit == range.cursor
        || range.limit == range.binding
    {
        return None;
    }
    let mut back = *blocks.get(read.miss)?;
    // The false branch can cross a cleanup block and an if join.
    for _ in 0..2 {
        if !back.instructions.is_empty() {
            break;
        }
        back = fills::next(back, blocks)?;
    }
    if !matches!(back.instructions.as_slice(), [Instruction::Safepoint])
        || fills::next(back, blocks)?.label != range.header.label
    {
        return None;
    }
    Some(Loop {
        read,
        header: range.header,
        body: Some(range.body),
        step: range.step,
        cursor: range.cursor,
        limit: Some(range.limit),
    })
}

fn plan(function: &MirFunction, shape: Loop<'_>) -> Option<Search> {
    let Loop {
        read,
        header,
        body,
        step,
        cursor: index,
        limit,
    } = shape;
    let Comparison {
        list,
        index: binding,
        needle,
        ..
    } = read;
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
    let key = match &needle {
        Operand::Place(key) if ty(key)? == &Type::named("uint8") => Some(key.as_str()),
        Operand::Int(0..=255) => None,
        _ => return None,
    };
    let inputs = [Some(index), Some(list), Some(binding), key, limit];
    if ty(index)? != &Type::named("int64")
        || ty(binding)? != &Type::named("int64")
        || limit.is_some_and(|name| ty(name) != Some(&Type::named("int64")))
        || !matches!(ty(list)?, Type::Named(name, args) if name == "list" && args == &[Type::named("uint8")])
        || function
            .params
            .iter()
            .any(|p| p.name == index || p.name == binding)
        || inputs.iter().flatten().any(|s| s.contains(['.', '[']))
    {
        return None;
    }
    // The header and comparison can only write private temporaries.
    // The step ends with the cursor write. Only a range starts its
    // step by assigning the loop binding.
    let mut temps = HashSet::new();
    let (_, arithmetic) = step.instructions.split_last()?;
    let updates = if limit.is_some() { &[][..] } else { arithmetic };
    for inst in header
        .instructions
        .iter()
        .chain(body.into_iter().flat_map(|b| &b.instructions))
        .chain(updates)
    {
        let (name, _) = assigned(inst)?;
        if !name.starts_with("%t") || inputs.contains(&Some(name)) || !temps.insert(name) {
            return None;
        }
    }
    let mut mentions = vec![];
    for block in &function.blocks {
        if [Some(header), body, Some(step)]
            .into_iter()
            .flatten()
            .any(|b| std::ptr::eq(b, block))
        {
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
        needle,
        limit: limit.map(str::to_owned),
    })
}

pub(super) fn plans(f: &MirFunction) -> HashMap<String, Search> {
    let mut searches = HashMap::new();
    if !f.blocks.iter().flat_map(|b| &b.instructions).any(|inst| {
        matches!(
            list_call(inst),
            Some((_, ListOp::IndexScalar(ScalarElement::Uint8), _, _))
        )
    }) {
        return searches;
    }
    let blocks = f.blocks.iter().map(|b| (b.label.as_str(), b)).collect();
    for block in &f.blocks {
        let shape = if matches!(block.instructions.as_slice(), [Instruction::Safepoint]) {
            while_loop(block, &blocks)
        } else {
            counted_loop(block, &blocks)
        };
        if let Some(shape) = shape {
            let header = shape.header;
            if let Some(search) = plan(f, shape) {
                searches.insert(header.label.clone(), search);
            }
        }
    }
    searches
}

impl FunctionCompiler<'_> {
    pub(super) fn emit_byte_search(&mut self, search: Search) -> Result<(), String> {
        let key = match &search.needle {
            Operand::Place(name) => Some(name),
            _ => None,
        };
        for name in [
            Some(&search.list),
            Some(&search.index),
            key,
            search.limit.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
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
        let needle = self.load_operand(&search.needle)?.values[0];
        let limit = search
            .limit
            .as_deref()
            .map(|place| self.load_place(place))
            .transpose()?;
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
        // Leave the final range binding to the scalar loop. For an
        // end beyond the list, stop at length to preserve the failed read.
        let stop = if let Some(limit) = limit {
            let end = limit.values[0];
            let positive = self.builder.icmp_imm(IntCC::SignedGreaterThan, end, 0);
            let last = self.builder.iadd_imm(end, -1);
            let zero = self.builder.iconst(types::I64, 0);
            let last = self.builder.select(positive, last, zero);
            let shorter = self.builder.icmp(IntCC::SignedLessThan, last, length);
            self.builder.select(shorter, last, length)
        } else {
            length
        };
        let available = self.builder.isub(stop, start);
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
