//! Finds each row of a nested list once in a loop that keeps to it.
//!
//! The inner loop of an elimination, `a[i][j] = a[i][j] - m * a[k][j]`,
//! names two rows of `a` whose places the loop never changes. Written as it
//! stands, every pass finds both rows in `a` again, checks their form, their
//! bounds, and their holders, and reads the address and length of their
//! elements from memory, so LLVM neither keeps those in registers nor
//! vectorizes the loop. A loop over flat lists has none of that: it reads
//! each list's view once where it is entered (see `list_snapshots`).
//!
//! This pass, which runs on native code's copy of the module, gives such a
//! loop a copy that works on flat lists. Before the loop, each row the loop
//! reaches at an index it does not change is found once and held in a local
//! of its own, a *row local*. The copy names the row local where the loop
//! finds the row. A row local holds the row's box as the outer list does,
//! with no reference of its own, and nothing releases it.
//!
//! A view of a row begun before the loop, `view mut row = a[i]`, is such a
//! row, at the index the view was begun at.
//!
//! The copy runs only when every row is *ready* where the loop is entered:
//!
//! - the index lies in the outer list, and is not negative;
//! - the outer list keeps its rows in boxes, and the row keeps its elements
//!   as scalars;
//! - when the loop writes the row, nothing shares the outer list's storage,
//!   the row's box, or the row's storage, so a write lands in place.
//!
//! Otherwise the loop runs as it was written, so an index out of range stops
//! the program where it did, after the same work, and a shared row is copied
//! when it is first written.
//!
//! Nothing in the copy can make a row local wrong. The loop reaches the
//! outer list only to find rows: when it writes any row, every use of the
//! list is a row the copy holds, and when it writes none, the other uses
//! only read. No closure, task, or loan of the whole list reaches it
//! anywhere in the function. A write to a ready row changes one scalar
//! where it lies, so no row's box, address, or length changes. Two indexes
//! may name the same row: both row locals then hold the same box, and the
//! reads and writes meet in memory as they do in the loop.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::inline_lends::Program;
use super::list_snapshots::{mentioned_roots, reaches_list, root, strongly_connected};
use super::peeled_loops::{own_temporaries, rename_instruction, rename_operand, retarget};
use super::range_loops::{affine, assigned, changes, MAX_CHAIN};
use super::{types, FunctionCompiler, IntCC, MemFlags, Val};
use crate::ast::BinaryOp;
use crate::mir::ownership::{instruction_accesses, Access};
use crate::mir::{
    instruction_place_mentions, mir_place_paths_overlap, terminator_place_mentions, ArithmeticTrap,
    BasicBlock, CallTarget, Instruction, MirArg, MirFunction, MirLocalType, MirModule, Operand,
    Rvalue, Terminator,
};
use crate::runtime_ops::{ListOp, RuntimeOp, ScalarElement};
use crate::sema::Type;

/// What the name of each row local starts with.
const ROW: &str = "%loop_row";

/// The argument name that marks the read of a row local's box, as
/// [`row_find`] tells them.
const FINDS_READ: &str = "%row_read";
const FINDS_WRITTEN: &str = "%row_written";

/// The most instructions of a loop that is copied.
const MOST_INSTRUCTIONS: usize = 256;

/// The most rows one loop holds.
const MOST_ROWS: usize = 8;

/// A row a loop names: its list, and its index as a local's value plus a
/// constant.
type RowKey = (String, Option<String>, i64);

/// Copies the loops of every function of `module` that keep to rows.
pub(super) fn hold_rows(module: &mut MirModule) {
    let program = Program::of(module);
    let lists = module
        .functions
        .iter()
        .map(|function| nested_lists(function, &program))
        .collect::<Vec<_>>();
    drop(program);
    for (function, lists) in module.functions.iter_mut().zip(lists) {
        hold_rows_in(function, &lists);
    }
}

pub(super) fn hold_rows_in(function: &mut MirFunction, nested: &Nested) {
    let lists = &nested.lists;
    if lists.is_empty() {
        return;
    }
    let mut rows = 0;
    for blocks in innermost_loops(function) {
        if let Some(plan) = plan(function, nested, blocks) {
            copy_loop(function, lists, plan, &mut rows);
        }
    }
}

/// Whether `local` holds a row for a loop's copy.
pub(super) fn is_row_local(local: &str) -> bool {
    local.starts_with(ROW)
}

/// Whether `value` finds a row for a row local, and whether the loop
/// writes that row.
pub(super) fn row_find(value: &Rvalue) -> Option<(&str, &Operand, bool)> {
    let Rvalue::Call {
        callee:
            CallTarget::Runtime {
                op: RuntimeOp::List(ListOp::Index),
                receiver: Some(Operand::Place(list)),
                ..
            },
        args,
        ..
    } = value
    else {
        return None;
    };
    match args.first()?.name.as_deref()? {
        FINDS_READ => Some((list, &args[0].value, false)),
        FINDS_WRITTEN => Some((list, &args[0].value, true)),
        _ => None,
    }
}

/// What a function names that this pass follows.
pub(super) struct Nested {
    /// The locals, parameters, and fields of either that hold a list of
    /// lists of scalars and that only this function's own instructions
    /// reach, each with the type of a row.
    lists: HashMap<String, Type>,
    /// The scalar fields the function assigns, such as `self.total`.
    scalars: HashSet<String>,
}

pub(super) fn nested_lists(function: &MirFunction, program: &Program<'_>) -> Nested {
    let mut lists = function
        .params
        .iter()
        .map(|param| (&param.name, &param.ty))
        .chain(
            function
                .local_types
                .iter()
                .map(|typed| (&typed.name, &typed.ty)),
        )
        .filter_map(|(name, ty)| row_kind(ty).map(|(row, _)| (name.clone(), row.clone())))
        .collect::<HashMap<_, _>>();
    for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
        let (Instruction::Lend { place, .. } | Instruction::BeginElementLoan { source: place, .. }) =
            instruction
        else {
            continue;
        };
        if !lists.contains_key(place) {
            let ty = field_type(function, program, place);
            if let Some((row, _)) = ty.as_ref().and_then(row_kind) {
                lists.insert(place.clone(), row.clone());
            }
        }
    }
    if !lists.is_empty() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            lists.retain(|list, _| {
                let root = root(list);
                // A field of what a view shows is the viewed place's.
                let viewed = matches!(
                    instruction,
                    Instruction::BeginLoan { loan, .. }
                    | Instruction::BeginElementLoan { loan, .. }
                    | Instruction::BeginReturnedLoan { loan, .. }
                    | Instruction::Reborrow { loan, .. }
                    | Instruction::ReborrowElement { loan, .. } if loan == root
                );
                !viewed && !reaches_list(instruction, root)
            });
        }
    }
    let scalars = if lists.is_empty() {
        HashSet::new()
    } else {
        function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .filter_map(assigned)
            .map(|(target, _)| target)
            .filter(|target| {
                field_type(function, program, target)
                    .is_some_and(|ty| ScalarElement::of(&ty).is_some())
            })
            .map(str::to_string)
            .collect()
    };
    Nested { lists, scalars }
}

/// The type of the field `place` names, such as `self.rows`, when each step
/// to it is a field of an object that native code may keep in place.
fn field_type(function: &MirFunction, program: &Program<'_>, place: &str) -> Option<Type> {
    let (root, path) = place.split_once('.')?;
    let mut ty = program.root_type(function, root)?;
    for name in path.split('.') {
        let class = program.inline_class(&ty)?;
        let field = class.fields.iter().find(|field| field.name == name)?;
        ty = field.ty.clone();
    }
    Some(ty)
}

/// Whether `mention`, a place an instruction names, is the list `list`, holds
/// it, or lies in it.
fn overlaps(mention: &str, list: &str) -> bool {
    let mention = mention.split('[').next().unwrap_or(mention);
    mir_place_paths_overlap(mention, list)
}

/// The places `instruction` names, the ones it assigns among them.
fn named_places(instruction: &Instruction) -> Vec<&str> {
    let mut places = Vec::new();
    instruction_place_mentions(instruction, &mut places);
    places.extend(
        instruction_accesses(instruction)
            .into_iter()
            .map(|(place, _)| place),
    );
    if let Instruction::Assign { target, .. } = instruction {
        places.push(target);
    }
    places
}

/// The fields that `blocks` lend to one operation each, by the temporary
/// that takes the field: `self.rows[i]` reads its row through one.
fn lent_fields<'f>(
    function: &'f MirFunction,
    blocks: &HashSet<String>,
) -> HashMap<&'f str, &'f str> {
    let mut lent = HashMap::new();
    for block in function
        .blocks
        .iter()
        .filter(|block| blocks.contains(&block.label))
    {
        for (at, window) in block.instructions.windows(3).enumerate() {
            let [Instruction::Lend { place, temp, .. }, operation, Instruction::EndLend { temp: ended, .. }] =
                window
            else {
                continue;
            };
            if place.contains('.')
                && ended == temp
                && temp.starts_with("%t")
                && receiver(operation) == Some(temp)
                && named_only_in(function, block, temp, at..at + 3)
            {
                lent.insert(temp.as_str(), place.as_str());
            }
        }
    }
    lent
}

/// The place `instruction` calls a runtime operation on.
fn receiver(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            receiver: Some(Operand::Place(receiver)),
                            ..
                        },
                    ..
                },
            ..
        } => Some(receiver),
        _ => None,
    }
}

/// The type of a row of `ty` and the kind of its elements, when `ty` is a
/// list of lists of scalars.
pub(super) fn row_kind(ty: &Type) -> Option<(&Type, ScalarElement)> {
    let row = list_element(ty)?;
    Some((row, ScalarElement::of(list_element(row)?)?))
}

fn list_element(ty: &Type) -> Option<&Type> {
    match ty {
        Type::Named(name, args) if name == "list" => args.first(),
        _ => None,
    }
}

/// The blocks of each loop with no loop in it that is entered at one block,
/// with that block.
fn innermost_loops(function: &MirFunction) -> Vec<(String, HashSet<String>)> {
    let successors = function
        .blocks
        .iter()
        .map(|block| {
            (
                block.label.as_str(),
                super::direct_terminator_successors(&block.terminator),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut found = Vec::new();
    let mut work = vec![successors
        .keys()
        .map(|label| (*label, ()))
        .collect::<HashMap<_, _>>()];
    while let Some(nodes) = work.pop() {
        for component in strongly_connected(&nodes, &successors) {
            let cyclic = component.len() > 1
                || component
                    .iter()
                    .any(|label| successors[label].contains(label));
            if !cyclic {
                continue;
            }
            let entered = component
                .iter()
                .copied()
                .filter(|label| {
                    *label == function.entry
                        || successors
                            .iter()
                            .any(|(from, next)| !component.contains(from) && next.contains(label))
                })
                .collect::<Vec<_>>();
            let [header] = entered[..] else {
                continue;
            };
            let inner = component
                .iter()
                .filter(|label| **label != header)
                .map(|label| (*label, ()))
                .collect::<HashMap<_, _>>();
            let holds_loop = strongly_connected(&inner, &successors).iter().any(|part| {
                part.len() > 1 || part.iter().any(|label| successors[label].contains(label))
            });
            if holds_loop {
                work.push(inner);
            } else if header != function.entry {
                found.push((
                    header.to_string(),
                    component.iter().map(|label| label.to_string()).collect(),
                ));
            }
        }
    }
    // The order a set yields its members in must not reach the program.
    found.sort_by(|left: &(String, _), right| left.0.cmp(&right.0));
    found
}

/// A loop to copy.
struct RowLoop {
    header: String,
    blocks: HashSet<String>,
    /// Each row the copy holds, with whether the loop writes it.
    rows: BTreeMap<RowKey, bool>,
    /// What the copy holds in place of an instruction that finds a row, ends
    /// its use, or reaches it through a view: nothing, or accesses of it.
    replaced: HashMap<(String, usize), Vec<Instruction>>,
    /// Each temporary that names a row in the loop, with the row.
    named: HashMap<String, RowKey>,
    /// The views begun before the loop that the copy reads as rows.
    views: HashSet<String>,
}

/// The loop at `header` made of `blocks`, when it can be copied and names
/// a row at an index it does not change.
fn plan(
    function: &MirFunction,
    nested: &Nested,
    (header, blocks): (String, HashSet<String>),
) -> Option<RowLoop> {
    let lists = &nested.lists;
    let inside = || {
        function
            .blocks
            .iter()
            .filter(|block| blocks.contains(&block.label))
    };
    if inside()
        .map(|block| block.instructions.len())
        .sum::<usize>()
        > MOST_INSTRUCTIONS
        || !inside().all(|block| {
            matches!(
                block.terminator,
                Terminator::Goto(_) | Terminator::Branch { .. }
            )
        })
    {
        return None;
    }
    let mut plan = RowLoop {
        header,
        blocks: blocks.clone(),
        rows: BTreeMap::new(),
        replaced: HashMap::new(),
        named: HashMap::new(),
        views: HashSet::new(),
    };
    let lent = lent_fields(function, &blocks);
    for block in inside() {
        for (position, instruction) in block.instructions.iter().enumerate() {
            let use_ = match instruction {
                Instruction::Assign {
                    target,
                    value:
                        Rvalue::Call {
                            callee:
                                CallTarget::Runtime {
                                    op: RuntimeOp::List(ListOp::Index | ListOp::IndexUnchecked),
                                    receiver: Some(Operand::Place(list)),
                                    ..
                                },
                            args,
                            ..
                        },
                } => {
                    let field = lent.get(list.as_str()).copied();
                    let list = field.unwrap_or(list);
                    lists
                        .contains_key(list)
                        .then(|| read_row(function, block, position, target))
                        .flatten()
                        .map(|mut omitted| {
                            if field.is_some() {
                                omitted.extend([position - 1, position + 1]);
                            }
                            let replaced = omitted.into_iter().map(|at| (at, Vec::new())).collect();
                            (target, list, &args[0].value, false, replaced)
                        })
                }
                Instruction::BeginElementLoan {
                    loan,
                    source,
                    selector,
                    projection,
                    ..
                } if lists.contains_key(source) && projection.is_empty() => loaned_row(
                    function,
                    block,
                    position,
                    loan,
                    list_element(&lists[source]).and_then(ScalarElement::of),
                )
                .map(|loaned| {
                    for temp in &loaned.temps {
                        plan.named.insert(temp.clone(), RowKey::default());
                    }
                    (
                        loan,
                        source.as_str(),
                        selector,
                        loaned.written,
                        loaned.replaced,
                    )
                }),
                _ => None,
            };
            let Some((name, list, index, written, replaced)) = use_ else {
                continue;
            };
            let key = affine(block, position, index, MAX_CHAIN)
                .filter(|(base, offset)| {
                    // A sum outside `int64` stops the program in the loop.
                    // Before it, one wraps to an index no list has.
                    offset.unsigned_abs() <= 1 << 31
                        && (base.is_some() || *offset >= 0)
                        && base.is_none_or(|base| {
                            !inside()
                                .flat_map(|block| &block.instructions)
                                .any(|instruction| changes(instruction, base))
                        })
                })
                .map(|(base, offset)| (list.to_string(), base.map(str::to_string), offset));
            let Some(key) = key else {
                plan.named.retain(|_, key| !key.0.is_empty());
                continue;
            };
            *plan.rows.entry(key.clone()).or_default() |= written;
            for (_, held) in plan.named.iter_mut().filter(|(_, held)| held.0.is_empty()) {
                held.clone_from(&key);
            }
            plan.named.insert(name.clone(), key);
            plan.replaced.extend(
                replaced
                    .into_iter()
                    .map(|(at, instead)| ((block.label.clone(), at), instead)),
            );
        }
    }
    follow_views(function, lists, &mut plan);
    if plan.rows.is_empty() || plan.rows.len() > MOST_ROWS {
        return None;
    }
    // A list the loop writes a row of is reached only through rows the
    // copy holds, and every other list that holds one is only read.
    let written = plan
        .rows
        .iter()
        .filter(|(_, written)| **written)
        .map(|((list, _, _), _)| list.as_str())
        .collect::<HashSet<_>>();
    let held = plan
        .rows
        .keys()
        .map(|(list, _, _)| list.as_str())
        .collect::<HashSet<_>>();
    for block in inside() {
        for (position, instruction) in block.instructions.iter().enumerate() {
            if plan.replaced.contains_key(&(block.label.clone(), position)) {
                continue;
            }
            if let Instruction::IndexInRange { list, .. } = instruction {
                if held.contains(list.as_str()) {
                    // A fact about the list the copy does not use.
                    if written.contains(list.as_str()) {
                        plan.replaced
                            .insert((block.label.clone(), position), Vec::new());
                    }
                    continue;
                }
            }
            // The field an instruction reaches through a temporary.
            let field = match instruction {
                Instruction::Lend { temp, .. } | Instruction::EndLend { temp, .. } => {
                    Some(*lent.get(temp.as_str())?)
                }
                _ if copied_instruction(instruction) => {
                    receiver(instruction).and_then(|temp| lent.get(temp).copied())
                }
                _ => return None,
            };
            let mentioned = mentioned_roots(instruction);
            // A view the copy reads as a row is used in no other way.
            if plan
                .views
                .iter()
                .any(|view| mentioned.contains(view.as_str()))
            {
                return None;
            }
            let places = named_places(instruction);
            for list in &held {
                let through = field == Some(*list);
                let named = through || places.iter().any(|place| overlaps(place, list));
                let reads = match instruction {
                    // What lies between the two is judged on its own.
                    Instruction::Lend { .. } | Instruction::EndLend { .. } => true,
                    _ if through => reads_list(instruction, receiver(instruction)?),
                    _ => reads_list(instruction, list),
                };
                if named && (written.contains(list) || !reads) {
                    return None;
                }
                // A write to an object may give it another box, except one of
                // a scalar: that field lies in the object, which a ready
                // list shows to be in place.
                if list.contains('.')
                    && changes(instruction, root(list))
                    && !stores_scalar(instruction, &nested.scalars)
                {
                    return None;
                }
            }
        }
        if terminator_place_mentions(&block.terminator)
            .into_iter()
            .any(|place| held.iter().any(|list| overlaps(place, list)))
        {
            return None;
        }
    }
    Some(plan)
}

/// The local that keeps the index the view `loan` of a row was begun at.
fn view_index(loan: &str) -> String {
    format!("{ROW}_at#{loan}")
}

/// Adds to `plan` the rows its loop reaches through views begun before it,
/// as `view mut row = a[i]` begins one: a view's row stays where it is while
/// the view lives. A read or write of an element through the view becomes
/// one of the row. A view the loop uses in any other way is left out, and
/// the loop then has no copy.
fn follow_views(function: &MirFunction, lists: &HashMap<String, Type>, plan: &mut RowLoop) {
    let mut views = HashMap::<&str, (&str, usize)>::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            if let Instruction::BeginElementLoan {
                loan,
                source,
                projection,
                ..
            } = instruction
            {
                let begun = views.entry(loan).or_insert((source, 0));
                begun.1 += 1;
                if plan.blocks.contains(&block.label)
                    || !lists.contains_key(source)
                    || !projection.is_empty()
                {
                    begun.1 += 1;
                }
            }
        }
    }
    views.retain(|_, (_, begun)| *begun == 1);
    if views.is_empty() {
        return;
    }
    for block in function
        .blocks
        .iter()
        .filter(|block| plan.blocks.contains(&block.label))
    {
        for (position, instruction) in block.instructions.iter().enumerate() {
            let (loan, written, replaced) = match instruction {
                Instruction::ReadLoan { target, loan } if views.contains_key(loan.as_str()) => {
                    let Some(omitted) = read_row(function, block, position, target) else {
                        continue;
                    };
                    let key = view_key(&views, loan);
                    plan.named.insert(target.clone(), key);
                    let replaced = omitted.into_iter().map(|at| (at, Vec::new())).collect();
                    (loan, false, replaced)
                }
                Instruction::ReborrowElement { loan, parent, .. }
                    if views.contains_key(parent.as_str()) =>
                {
                    let Some(element) = ScalarElement::of(match &lists[views[parent.as_str()].0] {
                        Type::Named(_, args) => &args[0],
                        _ => continue,
                    }) else {
                        continue;
                    };
                    let Some((written, replaced)) =
                        viewed_element(function, block, position, loan, parent, element)
                    else {
                        continue;
                    };
                    (parent, written, replaced)
                }
                _ => continue,
            };
            let key = view_key(&views, loan);
            *plan.rows.entry(key.clone()).or_default() |= written;
            plan.named.insert(loan.clone(), key);
            plan.views.insert(loan.clone());
            plan.replaced.extend(
                replaced
                    .into_iter()
                    .map(|(at, instead)| ((block.label.clone(), at), instead)),
            );
        }
    }
}

fn view_key(views: &HashMap<&str, (&str, usize)>, loan: &str) -> RowKey {
    (views[loan].0.to_string(), Some(view_index(loan)), 0)
}

/// What stands in the copy for the loan `loan` of one element of the row
/// `row`, which `block` begins at `position` and ends: accesses of the
/// element, with whether one writes it. The loan checks its index where it
/// begins. The first access checks it here, so nothing that can stop the
/// program may lie between.
#[allow(clippy::type_complexity)]
fn viewed_element(
    function: &MirFunction,
    block: &BasicBlock,
    position: usize,
    loan: &str,
    row: &str,
    element: ScalarElement,
) -> Option<(bool, Vec<(usize, Vec<Instruction>)>)> {
    let Instruction::ReborrowElement {
        selector,
        projection,
        span,
        ..
    } = &block.instructions[position]
    else {
        return None;
    };
    let ended = position
        + block.instructions[position..]
            .iter()
            .position(|instruction| {
                matches!(instruction, Instruction::EndLoan { loan: ended } if ended == loan)
            })?;
    if !projection.is_empty() || !named_only_in(function, block, loan, position..ended + 1) {
        return None;
    }
    let argument = |value| MirArg {
        name: None,
        value,
        writeback_place: None,
    };
    let access = |target: String, op, value: Option<Operand>| Instruction::Assign {
        target,
        value: Rvalue::Call {
            callee: CallTarget::Runtime {
                op: RuntimeOp::List(op),
                receiver: Some(Operand::Place(row.to_string())),
                receiver_place: Some(row.to_string()),
            },
            args: std::iter::once(selector.clone())
                .chain(value)
                .chain([
                    Operand::Int(span.line as u128),
                    Operand::Int(span.column as u128),
                ])
                .map(argument)
                .collect(),
            type_args: Default::default(),
        },
    };
    let mut replaced = vec![(position, Vec::new()), (ended, Vec::new())];
    let mut written = false;
    let mut checked = false;
    for at in position + 1..ended {
        let instruction = &block.instructions[at];
        if let Operand::Place(place) | Operand::MovePlace(place) = selector {
            if changes(instruction, root(place)) {
                return None;
            }
        }
        match instruction {
            Instruction::ReadLoan { target, loan: read } if read == loan => {
                replaced.push((
                    at,
                    vec![access(target.clone(), ListOp::IndexScalar(element), None)],
                ));
                checked = true;
            }
            Instruction::WriteLoan {
                loan: stored,
                value: Rvalue::Use(value),
            } if stored == loan => {
                replaced.push((
                    at,
                    vec![access(
                        format!("{loan}#stored"),
                        ListOp::SetIndexScalar(element),
                        Some(value.clone()),
                    )],
                ));
                written = true;
                checked = true;
            }
            _ if mentioned_roots(instruction).contains(loan) => return None,
            _ if checked => {}
            Instruction::Assign {
                value:
                    Rvalue::Use(_)
                    | Rvalue::Binary {
                        trap: ArithmeticTrap::None | ArithmeticTrap::Proved,
                        ..
                    },
                ..
            } => {}
            _ => return None,
        }
    }
    checked.then_some((written, replaced))
}

/// Whether `instruction` only reads the list `list`, which it names.
fn reads_list(instruction: &Instruction, list: &str) -> bool {
    matches!(
        instruction,
        Instruction::Assign {
            target,
            value: Rvalue::Call {
                callee: CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::Len | ListOp::Index | ListOp::IndexUnchecked),
                    receiver: Some(Operand::Place(receiver)),
                    ..
                },
                ..
            },
        } if receiver == list && root(target) != list
    )
}

/// Whether the copy of the loop may hold `instruction`: one that keeps
/// nothing between passes but the locals it assigns.
fn copied_instruction(instruction: &Instruction) -> bool {
    match instruction {
        Instruction::IndexInRange { .. } => true,
        Instruction::Release { place } => place.starts_with("%t"),
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee: CallTarget::Runtime { op, receiver, .. },
                    ..
                },
            ..
        } => {
            matches!(
                op,
                RuntimeOp::Function(_)
                    | RuntimeOp::Scalar(_)
                    | RuntimeOp::List(
                        ListOp::Len
                            | ListOp::Index
                            | ListOp::IndexUnchecked
                            | ListOp::IndexScalar(_)
                            | ListOp::IndexScalarUnchecked(_)
                            | ListOp::SetIndexScalar(_)
                    )
            ) && !matches!(receiver, Some(Operand::MovePlace(_)))
        }
        _ => super::peeled_loops::plain_instruction(instruction),
    }
}

/// The instructions of `block` from the read of a row into `temp` at
/// `position` to its release, when they only read scalars and the length
/// of the row: the ones the copy leaves out. No list is written while
/// `temp` holds the row, so `temp` reads what the row's box holds.
fn read_row(
    function: &MirFunction,
    block: &BasicBlock,
    position: usize,
    temp: &str,
) -> Option<Vec<usize>> {
    if !temp.starts_with("%t") {
        return None;
    }
    let released = position
        + block.instructions[position..].iter().position(
            |instruction| matches!(instruction, Instruction::Release { place } if place == temp),
        )?;
    let within = &block.instructions[position + 1..released];
    let reads = within.iter().all(|instruction| {
        !stores_element(instruction)
            && (!mentioned_roots(instruction).contains(temp)
                || matches!(row_use(instruction, temp), Some(false)))
    });
    (reads && named_only_in(function, block, temp, position..released + 1))
        .then(|| vec![position, released])
}

/// A loan of a row in one block.
struct LoanedRow {
    /// The temporaries the loan lends the row to.
    temps: Vec<String>,
    written: bool,
    /// What stands in the copy for each instruction of the loan.
    replaced: Vec<(usize, Vec<Instruction>)>,
}

/// The loan `loan` of a row that `block` begins at `position`, when the
/// block ends it and only lends it to operations that read or write
/// scalars of the row, or loans one such scalar from it at a time.
fn loaned_row(
    function: &MirFunction,
    block: &BasicBlock,
    position: usize,
    loan: &str,
    element: Option<ScalarElement>,
) -> Option<LoanedRow> {
    let ended = position
        + block.instructions[position..]
            .iter()
            .position(|instruction| {
                matches!(instruction, Instruction::EndLoan { loan: ended } if ended == loan)
            })?;
    if !named_only_in(function, block, loan, position..ended + 1) {
        return None;
    }
    let mut loaned = LoanedRow {
        temps: Vec::new(),
        written: false,
        replaced: vec![(position, Vec::new()), (ended, Vec::new())],
    };
    let mut lent = None::<(&str, usize)>;
    for at in position + 1..ended {
        let instruction = &block.instructions[at];
        match instruction {
            Instruction::Lend { place, temp, .. } if place == loan && lent.is_none() => {
                lent = Some((temp, at));
                loaned.replaced.push((at, Vec::new()));
            }
            Instruction::EndLend { place, temp, .. } if place == loan => {
                let (name, from) = lent.take().filter(|(name, _)| name == temp)?;
                if !named_only_in(function, block, name, from..at + 1) {
                    return None;
                }
                loaned.temps.push(name.to_string());
                loaned.replaced.push((at, Vec::new()));
            }
            Instruction::ReborrowElement {
                loan: inner,
                parent,
                ..
            } if parent == loan => {
                let (written, replaced) =
                    viewed_element(function, block, at, inner, loan, element?)?;
                loaned.written |= written;
                loaned.replaced.extend(replaced);
            }
            _ => {
                let mentioned = mentioned_roots(instruction);
                if mentioned.contains(loan) {
                    return None;
                }
                if let Some((temp, _)) = lent.filter(|(temp, _)| mentioned.contains(temp)) {
                    loaned.written |= row_use(instruction, temp)?;
                }
            }
        }
    }
    lent.is_none().then_some(loaned)
}

/// Whether `instruction`, which names the row `temp`, writes a scalar of
/// it, or `None` when it does anything but read or write one or read the
/// row's length.
fn row_use(instruction: &Instruction, temp: &str) -> Option<bool> {
    let named = |operand: &Operand| matches!(operand, Operand::Place(place) | Operand::MovePlace(place) if root(place) == temp);
    match instruction {
        Instruction::IndexInRange { list, index } => {
            (list == temp && root(index) != temp).then_some(false)
        }
        Instruction::Assign {
            target,
            value:
                Rvalue::Call {
                    callee:
                        CallTarget::Runtime {
                            op: RuntimeOp::List(op),
                            receiver: Some(Operand::Place(receiver)),
                            ..
                        },
                    args,
                    ..
                },
        } if receiver == temp
            && root(target) != temp
            && !args
                .iter()
                .any(|arg| named(&arg.value) || arg.writeback_place.is_some()) =>
        {
            match op {
                ListOp::Len | ListOp::IndexScalar(_) | ListOp::IndexScalarUnchecked(_) => {
                    Some(false)
                }
                ListOp::SetIndexScalar(_) => Some(true),
                _ => None,
            }
        }
        _ => None,
    }
}

fn stores_element(instruction: &Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Assign {
            value: Rvalue::Call {
                callee: CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::SetIndexScalar(_)),
                    ..
                },
                ..
            },
            ..
        }
    )
}

/// Whether `instruction` changes nothing but one of the fields `scalars`.
fn stores_scalar(instruction: &Instruction, scalars: &HashSet<String>) -> bool {
    assigned(instruction).is_some_and(|(target, _)| {
        scalars.contains(target)
            && instruction_accesses(instruction)
                .into_iter()
                .all(|(place, access)| {
                    place == target || matches!(access, Access::Read | Access::Consume)
                })
    })
}

/// Whether `function` names `local` only in the instructions `range` of
/// `block`.
fn named_only_in(
    function: &MirFunction,
    block: &BasicBlock,
    local: &str,
    range: std::ops::Range<usize>,
) -> bool {
    function.blocks.iter().all(|other| {
        !terminator_place_mentions(&other.terminator)
            .into_iter()
            .any(|place| root(place) == local)
            && other
                .instructions
                .iter()
                .enumerate()
                .all(|(at, instruction)| {
                    (other.label == block.label && range.contains(&at))
                        || !(mentioned_roots(instruction).contains(local)
                            || changes(instruction, local))
                })
    })
}

/// Writes the copy of the loop `plan` before it, and the blocks that find
/// its rows and choose between the two.
fn copy_loop(
    function: &mut MirFunction,
    lists: &HashMap<String, Type>,
    plan: RowLoop,
    held: &mut usize,
) {
    let inside = |label: &str| plan.blocks.contains(label);
    let label = |name: &str| format!("{name}#rows");
    let rows = plan
        .rows
        .iter()
        .map(|(key, written)| {
            let local = format!("{ROW}{held}");
            *held += 1;
            (key, (local, *written))
        })
        .collect::<Vec<_>>();
    let locals = rows
        .iter()
        .map(|(key, (local, _))| (*key, local.as_str()))
        .collect::<HashMap<_, _>>();
    let mut renamed = own_temporaries(function, &inside)
        .into_iter()
        .map(|local| {
            let name = label(&local);
            (local, name)
        })
        .collect::<HashMap<_, _>>();
    let mut types = Vec::new();
    for typed in &function.local_types {
        if let Some(name) = renamed.get(&typed.name) {
            if !plan.named.contains_key(&typed.name) {
                types.push(MirLocalType {
                    name: name.clone(),
                    ty: typed.ty.clone(),
                });
            }
        }
    }
    for instead in plan.replaced.values().flatten() {
        if let Instruction::Assign { target, .. } = instead {
            if target.ends_with("#stored") {
                types.push(MirLocalType {
                    name: target.clone(),
                    ty: Type::Unit,
                });
            }
        }
    }
    for (temp, key) in &plan.named {
        renamed.insert(temp.clone(), locals[key].to_string());
    }

    let mut blocks = Vec::new();
    let find = |index: usize| format!("{}#row{index}", plan.header);
    for (index, (key, (local, written))) in rows.iter().enumerate() {
        let (list, base, offset) = key;
        let ready = format!("{local}_ready");
        let mut instructions = Vec::new();
        let selector = match base {
            None => Operand::Int(u128::from(offset.unsigned_abs())),
            Some(base) if *offset == 0 => Operand::Place(base.clone()),
            Some(base) => {
                let at = format!("{local}_index");
                types.push(MirLocalType {
                    name: at.clone(),
                    ty: Type::named("int64"),
                });
                instructions.push(Instruction::Assign {
                    target: at.clone(),
                    value: Rvalue::Binary {
                        op: if *offset < 0 {
                            BinaryOp::Sub
                        } else {
                            BinaryOp::Add
                        },
                        left: Operand::Place(base.clone()),
                        right: Operand::Int(u128::from(offset.unsigned_abs())),
                        span: crate::diag::Span::new(0, 0),
                        trap: ArithmeticTrap::None,
                    },
                });
                Operand::Place(at)
            }
        };
        types.push(MirLocalType {
            name: local.clone(),
            ty: lists[list].clone(),
        });
        types.push(MirLocalType {
            name: ready.clone(),
            ty: Type::named("bool"),
        });
        let argument = |name: Option<&str>, value| MirArg {
            name: name.map(str::to_string),
            value,
            writeback_place: None,
        };
        let mark = if *written { FINDS_WRITTEN } else { FINDS_READ };
        instructions.push(Instruction::Assign {
            target: local.clone(),
            value: Rvalue::Call {
                callee: CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::Index),
                    receiver: Some(Operand::Place(list.clone())),
                    receiver_place: None,
                },
                args: vec![
                    argument(Some(mark), selector),
                    argument(None, Operand::Int(0)),
                    argument(None, Operand::Int(0)),
                ],
                type_args: Default::default(),
            },
        });
        blocks.push(BasicBlock {
            label: find(index),
            instructions,
            terminator: Terminator::Branch {
                condition: Operand::Place(ready),
                then_label: if index + 1 < rows.len() {
                    find(index + 1)
                } else {
                    label(&plan.header)
                },
                else_label: plan.header.clone(),
            },
        });
    }
    for block in function.blocks.iter().filter(|block| inside(&block.label)) {
        let mut copy = BasicBlock {
            label: label(&block.label),
            instructions: block
                .instructions
                .iter()
                .enumerate()
                .flat_map(
                    |(at, instruction)| match plan.replaced.get(&(block.label.clone(), at)) {
                        Some(instead) => instead.clone(),
                        None => vec![instruction.clone()],
                    },
                )
                .collect(),
            terminator: block.terminator.clone(),
        };
        for instruction in &mut copy.instructions {
            rename_instruction(instruction, &renamed);
        }
        retarget(&mut copy.terminator, |target| {
            if inside(target) {
                label(target)
            } else {
                target.to_string()
            }
        });
        if let Terminator::Branch { condition, .. } = &mut copy.terminator {
            rename_operand(condition, &renamed);
        }
        blocks.push(copy);
    }
    for (key, _) in &rows {
        let (_, Some(at), _) = key else { continue };
        let Some(view) = at.strip_prefix(&view_index("")) else {
            continue;
        };
        if function.local_types.iter().any(|typed| typed.name == *at) {
            continue;
        }
        types.push(MirLocalType {
            name: at.clone(),
            ty: Type::named("int64"),
        });
        for block in &mut function.blocks {
            let begun =
                block
                    .instructions
                    .iter()
                    .enumerate()
                    .find_map(|(position, instruction)| match instruction {
                        Instruction::BeginElementLoan { loan, selector, .. } if loan == view => {
                            Some((position, selector.clone()))
                        }
                        _ => None,
                    });
            if let Some((position, selector)) = begun {
                block.instructions.insert(
                    position,
                    Instruction::Assign {
                        target: at.clone(),
                        value: Rvalue::Use(selector),
                    },
                );
            }
        }
    }
    function.local_types.extend(types);
    for block in function
        .blocks
        .iter_mut()
        .filter(|block| !plan.blocks.contains(&block.label))
    {
        retarget(&mut block.terminator, |target| {
            if target == plan.header {
                find(0)
            } else {
                target.to_string()
            }
        });
    }
    let at = function
        .blocks
        .iter()
        .position(|block| block.label == plan.header)
        .unwrap_or(function.blocks.len());
    function.blocks.splice(at..at, blocks);
}

impl FunctionCompiler<'_> {
    /// Lowers the find of a row that `row_find` reads from `value`: puts the
    /// row's box in the row local `target`, and whether the row is ready
    /// (see the module documentation) in the local the copy's entry tests.
    /// It calls nothing and changes nothing.
    pub(super) fn find_loop_row(
        &mut self,
        target: &str,
        value: &Rvalue,
    ) -> std::result::Result<(), String> {
        let (list, index, written) =
            row_find(value).ok_or_else(|| format!("`{target}` finds no row"))?;
        let list_type = super::direct_type_to_type(&self.type_of_place(list)?);
        let (_, element) =
            row_kind(&list_type).ok_or_else(|| format!("`{list}` holds no rows of scalars"))?;
        let (scalars, _) = super::scalar_list_slot(element);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let holders = super::ownership_layout().ref_count_offset;
        let flags = MemFlags::trusted();
        let row_var = self.local_vars(target)?[0];
        let ready_var = self.local_vars(&format!("{target}_ready"))?[0];
        let zero = self.builder.iconst(types::I64, 0);
        let join_block = self.builder.create_block();
        self.builder.append_block_param(join_block, types::I64);
        let missed_block = self.builder.create_block();
        if let Some(found) = self.loan_list(list, "list")? {
            let handle = self.load_loan_list(&found, missed_block)?;
            let index =
                self.load_operand_with_integer_hint(index, Some(super::ScalarKind::Int64))?;
            let index = index.values[0];
            let next = |compiler: &mut Self, holds: Val| {
                let block = compiler.builder.create_block();
                compiler
                    .builder
                    .brif(holds, block, &[], join_block, &[zero]);
                compiler.builder.switch_to_block(block);
                compiler.builder.seal_block(block);
            };
            next(self, handle);
            let access = self.builder.uload32(flags, handle, layout.access_offset);
            let boxes = self.builder.icmp_imm(
                IntCC::Equal,
                access,
                aura_runtime::native_runtime::DirectListAccess::Boxes as i64,
            );
            next(self, boxes);
            // Room covers every row while nothing shares the list's storage.
            // A negative index is past either, taken as unsigned.
            let mut limit = self
                .builder
                .load(types::I64, flags, handle, layout.len_offset);
            let mut inside = self.builder.icmp(IntCC::UnsignedLessThan, index, limit);
            if written {
                limit = self.builder.uload32(flags, handle, layout.capacity_offset);
                let own = self.builder.icmp(IntCC::UnsignedLessThan, index, limit);
                inside = self.builder.band(inside, own);
                if list.contains('.') {
                    let count = self.builder.uload32(flags, handle, holders);
                    let alone = self.builder.icmp_imm(IntCC::Equal, count, 1);
                    inside = self.builder.band(inside, alone);
                }
            }
            next(self, inside);
            let rows = self
                .builder
                .load(types::I64, flags, handle, layout.elements_offset);
            let slot = self.scalar_list_element(rows, index, 8);
            let row = self.builder.load(types::I64, flags, slot, 0);
            next(self, row);
            let access = self.builder.uload32(flags, row, layout.access_offset);
            let mut ready = self.builder.icmp_imm(IntCC::Equal, access, scalars as i64);
            if written {
                let count = self.builder.uload32(flags, row, holders);
                let alone = self.builder.icmp_imm(IntCC::Equal, count, 1);
                ready = self.builder.band(ready, alone);
                let room = self.builder.uload32(flags, row, layout.capacity_offset);
                let len = self.builder.load(types::I64, flags, row, layout.len_offset);
                let own = self
                    .builder
                    .icmp(IntCC::UnsignedGreaterThanOrEqual, room, len);
                ready = self.builder.band(ready, own);
            }
            let found = self.builder.select(ready, row, zero);
            self.builder.jump(join_block, &[found]);
        } else {
            self.builder.jump(missed_block, &[]);
        }
        self.builder.switch_to_block(missed_block);
        self.builder.seal_block(missed_block);
        self.builder.jump(join_block, &[zero]);
        self.builder.switch_to_block(join_block);
        self.builder.seal_block(join_block);
        let found = self.builder.block_params(join_block)[0];
        self.builder.def_var(row_var, found);
        let ready = self.builder.icmp_imm(IntCC::NotEqual, found, 0);
        let ready = self.builder.uextend(types::I64, ready);
        self.builder.def_var(ready_var, ready);
        Ok(())
    }
}

#[cfg(test)]
#[path = "native_codegen_row_loops_tests.rs"]
mod tests;
