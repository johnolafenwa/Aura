//! One range check for the lanes of a `simd` load or store.
//!
//! `simd.F32x8.load(xs, i)` is eight element reads, `xs[i]` to `xs[i + 7]`
//! (see `mir_simd`), and each checks its index and the list's form. LLVM
//! joins the lanes into one vector instruction only when no branch lies
//! between them, and a loop with that many branches is also too large for
//! it to copy without them. This pass tests all the lanes at once:
//!
//! ```text
//! head:       t = lanes xs[at], ..., xs[at + 7] are in place
//!             if t goto head%lanes else head%each
//! head%lanes: the accesses, with no check;   goto head%after
//! head%each:  the accesses, by runtime calls; goto head%after
//! ```
//!
//! The test holds when the list keeps its scalars unboxed, `at` is not
//! negative, and the last lane is inside the list. A store also needs
//! storage that no other list shares, and no caller that asked for each
//! write to be handed back. Between the accesses lie only copies of locals
//! and the sums `at + 1` and on, so nothing changes the list or `at` after
//! the test. Everything else, a negative `at` and a lane out of range among
//! it, runs each access as a runtime call, which traps at the same lane with
//! the same report.
//!
//! In a loop whose entry already proved every lane in range (see
//! `range_loops`), the test is true in the loop's copy and disappears.
//!
//! The pass runs on the module the emitter compiles, after validation, and
//! nothing else sees what it makes. The test is an `Index` call whose first
//! argument has a name no program can write, and so is the index of each
//! access that needs no check.

use super::range_loops::{assigned, changes};
use super::{
    list_snapshots, scalar_list_slot, types, DirectType, FunctionCompiler, IntCC, ScalarKind, Val,
    ValueRef,
};
use crate::ast::BinaryOp;
use crate::mir::{
    ArithmeticTrap, BasicBlock, CallTarget, Instruction, MirArg, MirFunction, MirLocalType,
    MirModule, Operand, Rvalue, Terminator,
};
use crate::runtime_ops::{ListOp, RuntimeOp, ScalarElement};
use crate::sema::Type;

/// The names of the first argument of a test for reads and for writes.
const TEST_READS: &str = "%lanes_read";
const TEST_WRITES: &str = "%lanes_written";

/// The name of the number of the lane in an access the test covers.
const TESTED: &str = "%lane";

/// The name of the index of an access the test found not in place.
const MISSED: &str = "%lane_missed";

/// What the name of the local that holds a test's result starts with.
const RESULT: &str = "%lanes_in_place";

/// The local that holds the address of the first lane where the test
/// `result` holds.
fn first_lane(result: &str) -> String {
    format!("{result}_first")
}

/// What the labels of the block with the tested accesses, the block with
/// the accesses as written, and the block after both end with.
const LANES: &str = "%lanes";
const EACH: &str = "%each";
const AFTER: &str = "%after";

/// Tests the lanes of each load and store of `module` once.
pub(super) fn check_lanes_once(module: &mut MirModule) {
    for function in &mut module.functions {
        check_lanes_in(function);
    }
}

pub(super) fn check_lanes_in(function: &mut MirFunction) {
    let mut tests = 0;
    let mut at = 0;
    while at < function.blocks.len() {
        let Some(group) = next_group(function, &function.blocks[at]) else {
            at += 1;
            continue;
        };
        split(function, at, &group, tests);
        tests += 1;
        // The block after the group may hold the next one.
        at += 3;
    }
}

/// What a lane test names besides its list.
pub(super) struct LaneTest<'f> {
    at: &'f MirArg,
    lanes: i64,
    writes: bool,
    /// The block with the same accesses as the program wrote them.
    label: &'f str,
    /// The local that takes the address of the first lane.
    first: &'f str,
}

/// The lane test that an `Index` call with `args` is.
pub(super) fn lane_test(args: &[MirArg]) -> Option<LaneTest<'_>> {
    let [at, lanes, first] = args else {
        return None;
    };
    let writes = match at.name.as_deref()? {
        TEST_READS => false,
        TEST_WRITES => true,
        _ => return None,
    };
    let Operand::Int(count) = lanes.value else {
        return None;
    };
    Some(LaneTest {
        at,
        lanes: i64::try_from(count).ok()?,
        writes,
        label: lanes.name.as_deref()?,
        first: first.name.as_deref()?,
    })
}

/// An access that a lane test covers.
pub(super) struct TestedLane<'f> {
    /// The local that holds the address of the first lane.
    first: &'f str,
    /// How many lanes lie before this one.
    lane: i64,
    kind: ScalarElement,
    /// The value a store writes.
    stored: Option<&'f Operand>,
}

/// The access that a lane test covers and `value` makes, if it is one.
pub(super) fn tested_lane(value: &Rvalue) -> Option<TestedLane<'_>> {
    let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op: RuntimeOp::List(op),
                receiver: Some(Operand::Place(first)),
                ..
            },
        args,
        ..
    } = value
    else {
        return None;
    };
    let lane = args
        .first()
        .filter(|arg| arg.name.as_deref() == Some(TESTED))?;
    let Operand::Int(lane) = lane.value else {
        return None;
    };
    let (kind, stored) = match op {
        ListOp::IndexScalar(kind) => (*kind, None),
        ListOp::SetIndexScalar(kind) => (*kind, Some(&args.get(1)?.value)),
        _ => return None,
    };
    Some(TestedLane {
        first,
        lane: i64::try_from(lane).ok()?,
        kind,
        stored,
    })
}

/// Whether `args` are those of an access that runs after a lane test
/// failed. It calls the runtime without looking for the element in place
/// first: these accesses seldom run, and their checks would make the loop
/// around them too large for LLVM to copy.
pub(super) fn is_missed(args: &[MirArg]) -> bool {
    args.first()
        .is_some_and(|arg| arg.name.as_deref() == Some(MISSED))
}

/// Whether `args` hold a mark of this pass, which names no parameter.
pub(super) fn is_marked(args: &[MirArg]) -> bool {
    lane_test(args).is_some() || is_missed(args)
}

/// The accesses of one load or store.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Group {
    /// The first and the last instruction of the accesses.
    first: usize,
    last: usize,
    /// The local that holds the index of the first lane.
    at: String,
    /// The operation and list of the first access.
    kind: ScalarElement,
    writes: bool,
    list: String,
    /// The field each access lends to `list`, when the list is in one.
    field: Option<String>,
    lanes: i64,
}

/// A scalar element access: its position, list, index, kind, and whether it
/// writes.
struct Lane<'f> {
    position: usize,
    list: &'f str,
    index: &'f str,
    kind: ScalarElement,
    writes: bool,
}

fn lane(block: &BasicBlock, position: usize) -> Option<Lane<'_>> {
    let (
        _,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(op),
                    receiver: Some(Operand::Place(list)),
                    receiver_place: Some(place),
                },
            args,
            ..
        },
    ) = assigned(&block.instructions[position])?
    else {
        return None;
    };
    let (kind, writes) = match op {
        ListOp::IndexScalar(kind) => (*kind, false),
        ListOp::SetIndexScalar(kind) => (*kind, true),
        _ => return None,
    };
    let index = args.first().filter(|arg| arg.name.is_none())?;
    let Operand::Place(index) = &index.value else {
        return None;
    };
    (list == place && !list.contains(['.', '[']) && !super::row_loops::is_row_local(list))
        .then_some(Lane {
            position,
            list,
            index,
            kind,
            writes,
        })
}

/// The field that is lent to the access at `position` alone.
fn lent_field<'f>(block: &'f BasicBlock, access: &Lane<'_>) -> Option<&'f str> {
    let before = block.instructions.get(access.position.checked_sub(1)?)?;
    let after = block.instructions.get(access.position + 1)?;
    match (before, after) {
        (Instruction::Lend { place, temp, .. }, Instruction::EndLend { temp: ended, .. })
            if temp == access.list && ended == temp =>
        {
            Some(place)
        }
        _ => None,
    }
}

/// The local and the constant that `index` holds the sum of at `position`:
/// `(at, 3)` after `x = at; y = 3; index = x + y`. No chain is followed
/// further, so the local is the one the lowering keeps the index in.
fn lane_index<'f>(
    block: &'f BasicBlock,
    position: usize,
    index: &str,
) -> Option<(usize, &'f str, i64)> {
    let written = |before: usize, name: &str| {
        let at = block.instructions[..before]
            .iter()
            .rposition(|instruction| changes(instruction, name))?;
        let (target, value) = assigned(&block.instructions[at])?;
        (target == name).then_some((at, value))
    };
    let copied = |before: usize, operand: &'f Operand| match operand {
        Operand::Place(place) => match written(before, place)? {
            (at, Rvalue::Use(value)) => Some((at, value)),
            _ => None,
        },
        _ => None,
    };
    let (at, value) = written(position, index)?;
    match value {
        Rvalue::Use(Operand::Place(base)) => Some((at, base, 0)),
        Rvalue::Binary {
            op: BinaryOp::Add,
            left,
            right,
            ..
        } => {
            let (start, base) = copied(at, left)?;
            let distance = match right {
                Operand::Int(distance) => *distance,
                _ => match copied(at, right)? {
                    (_, Operand::Int(distance)) => *distance,
                    _ => return None,
                },
            };
            let Operand::Place(base) = base else {
                return None;
            };
            Some((start, base, i64::try_from(distance).ok()?))
        }
        _ => None,
    }
}

/// Whether `instruction` may lie between two lanes of a group: it copies a
/// scalar or a number to a temporary, or adds to the index, and changes
/// neither the list nor the index.
fn lies_between(instruction: &Instruction, group: &Group) -> bool {
    let quiet = match instruction {
        Instruction::Assign {
            target,
            value: Rvalue::Use(Operand::Place(_) | Operand::Int(_)),
        }
        | Instruction::Assign {
            target,
            value:
                Rvalue::Binary {
                    op: BinaryOp::Add,
                    trap: ArithmeticTrap::Overflow | ArithmeticTrap::Proved,
                    ..
                },
        } => target.starts_with("%t") && !target.contains(['.', '[']),
        Instruction::Lend { place, temp, .. } | Instruction::EndLend { place, temp, .. } => {
            *temp != group.at && group.field.as_ref() == Some(place)
        }
        _ => false,
    };
    quiet
        && !changes(instruction, &group.at)
        && !matches!(assigned(instruction), Some((target, _)) if target == group.list)
}

/// The first load or store in `block` whose lanes are not tested yet.
fn next_group(function: &MirFunction, block: &BasicBlock) -> Option<Group> {
    if [LANES, EACH].iter().any(|end| block.label.ends_with(end)) {
        return None;
    }
    let accesses = (0..block.instructions.len())
        .filter_map(|position| lane(block, position))
        .collect::<Vec<_>>();
    let mut next = 0;
    while next < accesses.len() {
        match group_from(function, block, &accesses[next..]) {
            Some(group) => return Some(group),
            None => next += 1,
        }
    }
    None
}

fn group_from(function: &MirFunction, block: &BasicBlock, accesses: &[Lane<'_>]) -> Option<Group> {
    let access = accesses.first()?;
    let (first, at, 0) = lane_index(block, access.position, access.index)? else {
        return None;
    };
    // The lowering of a load or store holds the index in a temporary it
    // sets just before, and a lane method in its parameter. Two reads that
    // only happen to be neighbors, such as `xs[i]` and `xs[i + 1]`, name
    // the program's own local.
    let own = at.starts_with("%t")
        && block.instructions[..first].iter().any(
            |instruction| matches!(assigned(instruction), Some((target, Rvalue::Use(_))) if target == at),
        );
    let parameter = function.module_name == super::SIMD_MODULE
        && function.params.iter().any(|param| param.name == at);
    if !own && !parameter {
        return None;
    }
    let field = lent_field(block, access);
    let mut group = Group {
        first,
        last: access.position + usize::from(field.is_some()),
        at: at.to_string(),
        kind: access.kind,
        writes: access.writes,
        list: access.list.to_string(),
        field: field.map(str::to_string),
        lanes: 1,
    };
    let between = |from: usize, to: usize, group: &Group| {
        block.instructions[from..to]
            .iter()
            .all(|instruction| lies_between(instruction, group))
    };
    if !between(first, access.position, &group) {
        return None;
    }
    for access in &accesses[1..] {
        if group.lanes == 8 {
            break;
        }
        let field = lent_field(block, access);
        // A field is lent to each access through a temporary of its own.
        let same_list = match &group.field {
            Some(_) => field == group.field.as_deref(),
            None => access.list == group.list && field.is_none(),
        };
        if !same_list
            || access.kind != group.kind
            || access.writes != group.writes
            || !between(group.last + 1, access.position, &group)
            || !lane_index(block, access.position, access.index)
                .is_some_and(|(_, at, distance)| at == group.at && distance == group.lanes)
        {
            break;
        }
        group.last = access.position + usize::from(field.is_some());
        group.lanes += 1;
    }
    matches!(group.lanes, 2 | 4 | 8).then_some(group)
}

/// Splits block `at` of `function` around `group`.
fn split(function: &mut MirFunction, at: usize, group: &Group, number: usize) {
    let result = format!("{RESULT}{number}");
    function.local_types.push(MirLocalType {
        name: result.clone(),
        ty: Type::named("bool"),
    });
    let address = first_lane(&result);
    function.local_types.push(MirLocalType {
        name: address.clone(),
        ty: Type::named("int64"),
    });
    let block = &mut function.blocks[at];
    let label = block.label.clone();
    let [lanes, each, after] = [LANES, EACH, AFTER].map(|end| format!("{label}{number}{end}"));
    let rest = block.instructions.split_off(group.last + 1);
    let written = block.instructions.split_off(group.first);
    let argument = |name: Option<&str>, value: Operand| MirArg {
        name: name.map(str::to_string),
        value,
        writeback_place: None,
    };
    let name = if group.writes {
        TEST_WRITES
    } else {
        TEST_READS
    };
    let test = Instruction::Assign {
        target: result.clone(),
        value: Rvalue::Call {
            callee: CallTarget::Runtime {
                op: RuntimeOp::List(ListOp::Index),
                receiver: Some(Operand::Place(group.list.clone())),
                receiver_place: Some(group.list.clone()),
            },
            args: vec![
                argument(Some(name), Operand::Place(group.at.clone())),
                argument(Some(&each), Operand::Int(group.lanes.unsigned_abs().into())),
                argument(Some(&address), Operand::Int(0)),
            ],
            type_args: Default::default(),
        },
    };
    // The first access's own lend of the field, around the test.
    let lends = written
        .iter()
        .find(|instruction| matches!(instruction, Instruction::Lend { .. }))
        .cloned();
    let ends = written
        .iter()
        .find(|instruction| matches!(instruction, Instruction::EndLend { .. }))
        .cloned();
    block.instructions.extend(lends);
    block.instructions.push(test);
    block.instructions.extend(ends);
    let terminator = std::mem::replace(
        &mut block.terminator,
        Terminator::Branch {
            condition: Operand::Place(result),
            then_label: lanes.clone(),
            else_label: each.clone(),
        },
    );
    let mut tested = written.clone();
    // The accesses reach the elements by address, not through the list.
    tested.retain(|instruction| {
        !matches!(
            instruction,
            Instruction::Lend { .. } | Instruction::EndLend { .. }
        )
    });
    let mut number = 0;
    for instruction in &mut tested {
        match instruction {
            Instruction::Assign {
                value: Rvalue::Call { callee, args, .. },
                ..
            } => {
                if let CallTarget::Runtime {
                    receiver,
                    receiver_place,
                    ..
                } = callee
                {
                    *receiver = Some(Operand::Place(address.clone()));
                    *receiver_place = None;
                }
                args[0].name = Some(TESTED.to_string());
                args[0].value = Operand::Int(number);
                number += 1;
            }
            // The last lane is inside the list, so no sum up to it
            // overflows.
            Instruction::Assign {
                value: Rvalue::Binary { trap, .. },
                ..
            } => *trap = ArithmeticTrap::None,
            _ => {}
        }
    }
    let mut missed = written;
    for instruction in &mut missed {
        if let Instruction::Assign {
            value: Rvalue::Call { args, .. },
            ..
        } = instruction
        {
            args[0].name = Some(MISSED.to_string());
        }
    }
    let block = |label: String, instructions, terminator| BasicBlock {
        label,
        instructions,
        terminator,
    };
    function.blocks.splice(
        at + 1..at + 1,
        [
            block(lanes, tested, Terminator::Goto(after.clone())),
            block(each, missed, Terminator::Goto(after.clone())),
            block(after, rest, terminator),
        ],
    );
}

impl FunctionCompiler<'_> {
    /// The value of the lane test `test` of `list` (see the module
    /// documentation): whether the elements it names are in place. It
    /// leaves the address of the first in the local `test` names. `sink` is
    /// the write-through sink of a list that is a `mut` parameter.
    pub(super) fn emit_lane_test(
        &mut self,
        list: Val,
        test: &LaneTest<'_>,
        kind: ScalarElement,
        sink: Option<usize>,
    ) -> std::result::Result<Val, String> {
        let at = self.load_word(test.at, ScalarKind::Int64, false)?;
        let lanes = test.lanes;
        let (access, stride) = scalar_list_slot(kind);
        self.expect_list_access(list, access as i64);
        let form = self.list_view_word(list, list_snapshots::ViewWord::Access);
        let mut holds = self.builder.icmp_imm(IntCC::Equal, form, access as i64);
        let len = self.list_view_word(list, list_snapshots::ViewWord::Len);
        let long = self
            .builder
            .icmp_imm(IntCC::SignedGreaterThanOrEqual, len, lanes);
        let last = self.builder.iadd_imm(len, -lanes);
        // A negative index is past the last start, taken as unsigned.
        let inside = self.builder.icmp(IntCC::UnsignedLessThanOrEqual, at, last);
        let mut ranged = self.builder.band(long, inside);
        if let Some(snapshot) = self.lanes_covered(list, test) {
            let one = self.builder.iconst(types::I64, 1);
            let word = self.builder.uextend(types::I64, ranged);
            let word = self.keep_in_copy(snapshot, one, word);
            ranged = self.builder.icmp_imm(IntCC::NotEqual, word, 0);
        }
        holds = self.builder.band(holds, ranged);
        if test.writes {
            // Unshared storage has room for every element, and shared
            // storage has none.
            let room = self.list_view_word(list, list_snapshots::ViewWord::Room);
            let own = self.builder.icmp_imm(IntCC::NotEqual, room, 0);
            holds = self.builder.band(holds, own);
            if let Some(slot) = sink {
                let sink = self.current_mutable_sink(slot);
                let direct = self.builder.icmp_imm(IntCC::Equal, sink, 0);
                holds = self.builder.band(holds, direct);
            }
        }
        let elements = self.list_view_word(list, list_snapshots::ViewWord::Elements);
        let first = self.scalar_list_element(elements, at, stride);
        let address = self.local_vars(test.first)?[0];
        self.builder.def_var(address, first);
        Ok(holds)
    }

    /// The loop whose copy found every access of `test` in range where it
    /// was entered.
    fn lanes_covered(&self, list: Val, test: &LaneTest<'_>) -> Option<usize> {
        let index = *self.snapshot_vals.get(&list)?;
        let snapshot = &self.list_snapshots[index];
        let counted = snapshot.range.as_ref().map(|proof| &proof.covered);
        let tested = snapshot.bounded.as_ref().map(|proof| &proof.covered);
        counted
            .into_iter()
            .chain(tested)
            .any(|covered| {
                let lanes = covered.iter().filter(|(label, _)| label == test.label);
                i64::try_from(lanes.count()).is_ok_and(|lanes| lanes == test.lanes)
            })
            .then_some(index)
    }

    /// Compiles an access that a lane test covers, by the address the test
    /// left, and puts what a read finds in `target`.
    pub(super) fn compile_tested_lane(
        &mut self,
        target: &str,
        access: &TestedLane<'_>,
    ) -> std::result::Result<(), String> {
        let (_, stride) = scalar_list_slot(access.kind);
        let scalar = ScalarKind::of_element(access.kind);
        let first = self.local_vars(access.first)?[0];
        let first = self.builder.use_var(first);
        let offset = self.builder.iconst(types::I64, access.lane * stride);
        let element = self.builder.element_address(first, offset);
        let value = match access.stored {
            Some(stored) => {
                let loaded = self.load_operand_with_integer_hint(stored, Some(scalar))?;
                let value = self
                    .coerce_value(loaded, &DirectType::Scalar(scalar))?
                    .values[0];
                let bits = match scalar.is_float() {
                    true => self.builder.bitcast(types::I64, value),
                    false => value,
                };
                self.store_list_element(access.kind, bits, element);
                super::unit_value(&mut *self.builder)
            }
            None => {
                let bits = self.load_list_element(access.kind, element);
                let value = match scalar.is_float() {
                    true => self.builder.bitcast(types::F64, bits),
                    false => bits,
                };
                ValueRef {
                    values: vec![value],
                    ty: DirectType::Scalar(scalar),
                }
            }
        };
        self.store_place(target, value)
    }
}

#[cfg(test)]
#[path = "native_codegen_lane_checks_tests.rs"]
mod lane_checks_tests;
