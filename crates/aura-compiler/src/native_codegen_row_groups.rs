//! Recognize a complete walk that groups plain records by an int64 field.
//! The body may copy adjacent fields into a new record, and do nothing
//! else. A runtime layout miss leaves the cursor at zero for the loop.

use super::*;
use fills::next;
use range_loops::assigned;

pub(super) struct Group {
    table: String,
    input: String,
    cursor: String,
    record: plain::PlainRecord,
    key: i64,
    start: i64,
    span: Span,
}

struct Walk<'a> {
    input: &'a str,
    cursor: &'a str,
    item: &'a str,
    body: &'a BasicBlock,
}

fn walk<'a>(pre: &BasicBlock, blocks: &HashMap<&str, &'a BasicBlock>) -> Option<Walk<'a>> {
    let [.., length, zero] = pre.instructions.as_slice() else {
        return None;
    };
    let (n, ListOp::Len, source, []) = list_call(length)? else {
        return None;
    };
    let (start, Rvalue::Use(Operand::Int(0))) = assigned(zero)? else {
        return None;
    };
    let header = next(pre, blocks)?;
    let [test] = header.instructions.as_slice() else {
        return None;
    };
    let (
        flag,
        Rvalue::Binary {
            op: BinaryOp::Less,
            left: Operand::Place(cursor),
            right: Operand::Place(limit),
            ..
        },
    ) = assigned(test)?
    else {
        return None;
    };
    let Terminator::Branch {
        condition: Operand::Place(cond),
        then_label,
        ..
    } = &header.terminator
    else {
        return None;
    };
    if flag != cond || cursor != start || limit != n || !cursor.starts_with("%t") {
        return None;
    }
    let fetch = *blocks.get(then_label.as_str())?;
    let [Instruction::IndexInRange { list, index }, read, advance] = fetch.instructions.as_slice()
    else {
        return None;
    };
    let (item, ListOp::IndexUnchecked, from, [arg, _, _]) = list_call(read)? else {
        return None;
    };
    let (
        to,
        Rvalue::Binary {
            op: BinaryOp::Add,
            left: Operand::Place(old),
            right: Operand::Int(1),
            ..
        },
    ) = assigned(advance)?
    else {
        return None;
    };
    if source != list
        || from != source
        || cursor != index
        || to != cursor
        || old != cursor
        || !matches!(&arg.value, Operand::Place(p) if p == cursor)
    {
        return None;
    }
    let body = next(fetch, blocks)?;
    let back = next(body, blocks)?;
    if !matches!(back.instructions.as_slice(), [Instruction::Safepoint])
        || next(back, blocks)?.label != header.label
    {
        return None;
    }
    Some(Walk {
        input: list,
        cursor,
        item,
        body,
    })
}

/// Return the word of a direct, full-width field read. This rules out
/// a narrowing conversion and any byte that might be padding.
fn field(
    inst: &Instruction,
    target: &str,
    item: &str,
    src: &PlainClassType,
    record: &plain::PlainRecord,
    expected: &DirectType,
) -> Option<i64> {
    let (temp, Rvalue::Use(Operand::Place(place))) = assigned(inst)? else {
        return None;
    };
    let (owner, name) = place.split_once('.')?;
    if temp != target
        || owner != item
        || !matches!(
            expected,
            DirectType::Scalar(ScalarKind::Int64 | ScalarKind::Uint64 | ScalarKind::Float64)
        )
    {
        return None;
    }
    let pos = src
        .fields
        .iter()
        .position(|f| f.name == name && &f.ty == expected)?;
    let leaf = record.leaves().get(pos)?;
    (leaf.offset % 8 == 0).then_some(i64::from(leaf.offset / 8))
}

fn projection(
    walk: &Walk<'_>,
    f: &MirFunction,
    uses: &Uses<'_>,
    rows: &Rows,
    src: &PlainClassType,
    record: plain::PlainRecord,
) -> Option<Group> {
    let [key_read, Instruction::BeginElementLoan {
        source,
        loan,
        selector: Operand::Place(key),
        span,
        ..
    }, reads @ .., build, push, Instruction::Eval {
        value: Operand::Place(evaluated),
    }, Instruction::EndLoan { loan: end }] = walk.body.instructions.as_slice()
    else {
        return None;
    };
    let table = rows.tables.get(source)?;
    let DirectType::PlainClass(dest) = &table.element else {
        return None;
    };
    let (value, Rvalue::Construct { class_name, fields }) = assigned(build)? else {
        return None;
    };
    let (result, ListOp::Push, receiver, [arg]) = list_call(push)? else {
        return None;
    };
    if end != loan
        || receiver != loan
        || result != evaluated
        || class_name != &dest.class_name
        || fields.is_empty()
        || fields.len() != reads.len()
        || fields.len() != dest.fields.len()
        || table.record.stride() != fields.len() as i64 * 8
        || src
            .fields
            .iter()
            .any(|f| !matches!(f.ty, DirectType::Scalar(_)))
        || !matches!(&arg.value, Operand::Place(p) if p == value)
    {
        return None;
    }
    // The skipped loop cannot define anything observed on exit.
    for name in std::iter::once(walk.item).chain(
        walk.body
            .instructions
            .iter()
            .filter_map(|i| assigned(i).map(|v| v.0)),
    ) {
        if !name.starts_with("%t") || name.contains(['.', '[']) {
            return None;
        }
        for &(b, _, inst) in uses.of(name)? {
            if f.blocks[b].label != walk.body.label
                && !(name == walk.item && matches!(assigned(inst), Some((p,_)) if p == walk.item))
            {
                return None;
            }
        }
    }
    let key = field(
        key_read,
        key,
        walk.item,
        src,
        &record,
        &DirectType::Scalar(ScalarKind::Int64),
    )?;
    let mut first = None;
    for (i, ((init, read), out)) in fields.iter().zip(reads).zip(&dest.fields).enumerate() {
        let Operand::Place(temp) = &init.value else {
            return None;
        };
        let word = field(read, temp, walk.item, src, &record, &out.ty)?;
        if init.name != out.name
            || table.record.leaves().get(i)?.offset as usize != 8 * i
            || word != *first.get_or_insert(word) + i as i64
        {
            return None;
        }
    }
    Some(Group {
        table: source.clone(),
        input: walk.input.into(),
        cursor: walk.cursor.into(),
        record,
        key,
        start: first?,
        span: *span,
    })
}

impl FunctionCompiler<'_> {
    pub(super) fn plan_row_groups(
        &mut self,
        f: &MirFunction,
        uses: &Uses<'_>,
    ) -> Result<(), String> {
        let blocks = f.blocks.iter().map(|b| (b.label.as_str(), b)).collect();
        for pre in &f.blocks {
            let Some(walk) = walk(pre, &blocks) else {
                continue;
            };
            if !self.owns_counted_handle(walk.input) {
                continue;
            }
            let DirectType::Opaque(list) = self.local_type(walk.input)? else {
                continue;
            };
            let Some(ty) = first_type_arg(Some(&list)) else {
                continue;
            };
            let Some(element @ DirectType::PlainClass(_)) = direct_type(&ty, &self.classes) else {
                continue;
            };
            let Some(record) = self.plain_record(&element)? else {
                continue;
            };
            let DirectType::PlainClass(src) = element else {
                unreachable!()
            };
            if let Some(group) = projection(&walk, f, uses, &self.private_rows, &src, record) {
                self.private_rows.groups.insert(pre.label.clone(), group);
            }
        }
        Ok(())
    }

    pub(in super::super) fn emit_row_group(&mut self, label: &str) -> Result<(), String> {
        let Some(group) = self.private_rows.groups.remove(label) else {
            return Ok(());
        };
        let table = self.table_word(&group.table)?;
        let list = self.table_word(&group.input)?;
        let cell = self.plain_cell(&group.record);
        let key = self.builder.iconst(types::I64, group.key);
        let start = self.builder.iconst(types::I64, group.start);
        let (line, column) = self.span_operands(group.span);
        let call = self.builder.call(
            self.runtime[RuntimeFn::RowsGroup],
            &[table, list, cell, key, start, line, column],
        );
        self.forget_row_window(&group.table);
        self.store_place(
            &group.cursor,
            ValueRef {
                values: call.results,
                ty: DirectType::Scalar(ScalarKind::Int64),
            },
        )
    }
}
