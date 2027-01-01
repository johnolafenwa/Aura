//! Explicit access and arithmetic checks (Batch 7 step 8f).
//!
//! Every numeric `Binary` and `Unary` names its trap, so a backend emits
//! the check MIR names instead of choosing one. The operator and the
//! operand types decide the trap: see [`binary_trap`] and [`unary_trap`].
//!
//! An `IndexInRange { list, index }` fact proves `0 <= index <
//! list.len()`. The accesses it covers say so themselves:
//!
//! - an element read `list.__index(index, ..)` becomes
//!   `ListOp::IndexUnchecked` or `ListOp::IndexScalarUnchecked`;
//! - the advance `index = index + 1` has trap `None`, since `index` is
//!   below a list length;
//! - an element loan of `list[index]` has `checked: false`.
//!
//! A fact stays in force across retains, releases, lends, other facts,
//! and the element reads it covers. Any other instruction ends it, and so
//! does a release or a lend that names the list or the index. A read
//! needs the list unchanged since the fact, while an advance needs only
//! the index.
//!
//! `resolve_checks` names each trap and marks what each fact covers. It
//! runs just before the ownership pass: in `lower`, and at the native
//! boundary for an implicit module. `validate_checks`
//! runs at the native boundary and refuses a trap the table does not give
//! and an unchecked access no fact covers. The interpreter reads an
//! unchecked read as a checked one, and checks each fact.

use super::check_regions::{self, RegionKind};
use super::ownership::root_of;
use super::{
    ArithmeticTrap, BasicBlock, Instruction, MirArg, MirFunction, MirLoanValidationContext,
    MirModule, Operand, ProofStep, Rvalue,
};
use crate::ast::{BinaryOp, UnaryOp};
use crate::runtime_ops::{ListOp, RuntimeOp};
use crate::sema::Type;

/// The numeric layout class of an operand: one of the types MIR computes
/// inline, or `Other` for any value a runtime helper computes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NumericKind {
    Int8,
    Int16,
    Int32,
    Int64,
    Uint8,
    Uint16,
    Uint32,
    Uint64,
    Float32,
    Float64,
    Bool,
    Unit,
    Other,
}

impl NumericKind {
    pub(crate) fn of(ty: &Type) -> Self {
        match ty {
            Type::Unit => Self::Unit,
            Type::Named(name, args) if args.is_empty() => match name.as_str() {
                "int8" => Self::Int8,
                "int16" => Self::Int16,
                "int32" => Self::Int32,
                "int64" => Self::Int64,
                "uint8" => Self::Uint8,
                "uint16" => Self::Uint16,
                "uint32" => Self::Uint32,
                "uint64" => Self::Uint64,
                "float32" => Self::Float32,
                "float64" => Self::Float64,
                "bool" => Self::Bool,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }

    fn is_integer(self) -> bool {
        self.is_signed_integer()
            || matches!(
                self,
                Self::Uint8 | Self::Uint16 | Self::Uint32 | Self::Uint64
            )
    }

    fn is_signed_integer(self) -> bool {
        matches!(self, Self::Int8 | Self::Int16 | Self::Int32 | Self::Int64)
    }

    fn is_float(self) -> bool {
        matches!(self, Self::Float32 | Self::Float64)
    }

    /// Whether a value of this kind is one machine word that MIR computes
    /// on inline: a number or a `bool`.
    pub(crate) fn is_scalar(self) -> bool {
        !matches!(self, Self::Unit | Self::Other)
    }

    /// The kind an integer literal loads as: the `hint` when it fits,
    /// otherwise `int64` when it fits in 64 signed bits.
    fn of_literal(value: u128, hint: Option<Self>) -> Self {
        let fits = match hint {
            Some(Self::Uint64) => u64::try_from(value).is_ok(),
            Some(kind) if kind.is_integer() => i64::try_from(value).is_ok(),
            _ => false,
        };
        match hint {
            Some(kind) if fits => kind,
            _ if i64::try_from(value).is_ok() => Self::Int64,
            _ => Self::Other,
        }
    }
}

/// The trap of `left op right`. An operand MIR does not compute inline
/// goes to a runtime helper, and so do powers, shifts, bitwise operators
/// other than an integer `&`, `|`, or `^`, and float floor division and
/// remainder.
pub(crate) fn binary_trap(op: BinaryOp, left: NumericKind, right: NumericKind) -> ArithmeticTrap {
    if left == NumericKind::Other || right == NumericKind::Other {
        return ArithmeticTrap::Runtime;
    }
    let integer = [left, right].into_iter().find(|kind| kind.is_integer());
    let float = left.is_float() || right.is_float();
    match op {
        // An integer `&`, `|`, or `^` of two values of one type stays in
        // that type.
        BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor
            if integer.is_some() && left == right =>
        {
            ArithmeticTrap::None
        }
        BinaryOp::Pow
        | BinaryOp::BitAnd
        | BinaryOp::BitOr
        | BinaryOp::BitXor
        | BinaryOp::Shl
        | BinaryOp::Shr => ArithmeticTrap::Runtime,
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul if integer.is_some() => {
            ArithmeticTrap::Overflow
        }
        // Signed floor division overflows on `MIN // -1`.
        BinaryOp::FloorDiv if integer.is_some_and(NumericKind::is_signed_integer) => {
            ArithmeticTrap::DivisionByZeroOrOverflow
        }
        BinaryOp::FloorDiv | BinaryOp::Mod if integer.is_some() => ArithmeticTrap::DivisionByZero,
        BinaryOp::FloorDiv | BinaryOp::Mod if float => ArithmeticTrap::Runtime,
        BinaryOp::Div if integer.is_some() => ArithmeticTrap::DivisionByZero,
        // A float `/` follows IEEE 754: a zero divisor gives an infinity or
        // NaN, so it cannot fail.
        BinaryOp::Div if float => ArithmeticTrap::None,
        _ => ArithmeticTrap::None,
    }
}

/// The trap of `op value`. Integer negation overflows on `MIN`.
pub(crate) fn unary_trap(op: UnaryOp, value: NumericKind) -> ArithmeticTrap {
    match op {
        UnaryOp::BitNot if value.is_integer() => ArithmeticTrap::None,
        UnaryOp::BitNot => ArithmeticTrap::Runtime,
        _ if value == NumericKind::Other => ArithmeticTrap::Runtime,
        UnaryOp::Neg if value.is_integer() => ArithmeticTrap::Overflow,
        UnaryOp::Neg | UnaryOp::Not => ArithmeticTrap::None,
    }
}

impl MirLoanValidationContext<'_> {
    /// The trap the table gives `value`, an rvalue stored to `target`, or
    /// `None` when `value` names no trap.
    fn table_trap(
        &self,
        function: &MirFunction,
        target: &str,
        value: &Rvalue,
    ) -> Option<ArithmeticTrap> {
        let target_hint = || {
            self.place_type(function, target)
                .ok()
                .flatten()
                .map(|ty| NumericKind::of(&ty))
                .filter(|kind| kind.is_integer())
        };
        match value {
            Rvalue::Binary {
                op, left, right, ..
            } => {
                // An integer literal loads with the target's kind, or else
                // with the other operand's, as each backend loads it.
                let place_integer = |operand: &Operand| match operand {
                    Operand::Place(_) | Operand::MovePlace(_) => {
                        Some(self.numeric_kind(function, operand, None))
                            .filter(|kind| kind.is_integer())
                    }
                    _ => None,
                };
                let hint = |operand: &Operand, other: &Operand| {
                    target_hint()
                        .or_else(|| place_integer(operand))
                        .or_else(|| {
                            matches!(operand, Operand::Int(_))
                                .then(|| place_integer(other))
                                .flatten()
                        })
                };
                let left_kind = self.numeric_kind(function, left, hint(left, right));
                let right_kind = self.numeric_kind(function, right, hint(right, left));
                Some(binary_trap(*op, left_kind, right_kind))
            }
            Rvalue::Unary { op, value, .. } => {
                let kind = self.numeric_kind(function, value, target_hint());
                Some(unary_trap(*op, kind))
            }
            _ => None,
        }
    }

    fn numeric_kind(
        &self,
        function: &MirFunction,
        operand: &Operand,
        hint: Option<NumericKind>,
    ) -> NumericKind {
        match operand {
            Operand::Int(value) => NumericKind::of_literal(*value, hint),
            other => self
                .operand_type(function, other)
                .ok()
                .flatten()
                .map_or(NumericKind::Other, |ty| NumericKind::of(&ty)),
        }
    }
}

/// The target and the rvalue of an instruction that computes one.
fn computed(instruction: &Instruction) -> Option<(&str, &Rvalue)> {
    match instruction {
        Instruction::Assign { target, value } => Some((target, value)),
        Instruction::WriteLoan { loan, value } => Some((loan, value)),
        _ => None,
    }
}

/// A fact in force. `list` is `None` once the list may have changed, and
/// the fact then covers only an advance.
struct Fact<'a> {
    list: Option<&'a str>,
    index: &'a str,
}

/// What an instruction is to the facts in force.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Covered {
    /// An element read of a list a fact covers.
    Read,
    /// The advance of an index a fact covers.
    Advance,
    /// An element loan of a list element a fact covers.
    Loan,
    /// Nothing a fact covers.
    No,
}

/// The list and index an element read `target = list.__index(index, ..)`
/// reads, whatever op it names.
fn element_read(instruction: &Instruction) -> Option<(&str, &str)> {
    let Instruction::Assign {
        target,
        value: Rvalue::Call { callee, args, .. },
    } = instruction
    else {
        return None;
    };
    if let Some((array, index, _)) = super::fixed_arrays::access_places(instruction) {
        return Some((array, index));
    }
    let parts = callee.member_parts()?;
    let (Operand::Place(list), "__index", None) = (parts.object, parts.field, parts.trait_name)
    else {
        return None;
    };
    let Some(MirArg {
        value: Operand::Place(index),
        ..
    }) = args.first()
    else {
        return None;
    };
    (target != list && target != index).then_some((list.as_str(), index.as_str()))
}

/// The numeric kind of a plain local or parameter in `function`.
fn local_numeric_kind(function: &MirFunction, name: &str) -> Option<NumericKind> {
    function
        .local_types
        .iter()
        .find(|local| local.name == name)
        .map(|local| NumericKind::of(&local.ty))
        .or_else(|| {
            function
                .params
                .iter()
                .find(|param| param.name == name)
                .map(|param| NumericKind::of(&param.ty))
        })
}

/// The 64-bit index `index = index + 1` advances. Narrower integers can still
/// overflow on `+ 1` even when `0 <= index < len(list)`.
fn advance<'a>(function: &MirFunction, instruction: &'a Instruction) -> Option<&'a str> {
    match instruction {
        Instruction::Assign {
            target,
            value:
                Rvalue::Binary {
                    op: BinaryOp::Add,
                    left: Operand::Place(left),
                    right: Operand::Int(1),
                    ..
                },
        } if target == left
            && matches!(
                local_numeric_kind(function, target),
                Some(NumericKind::Int64 | NumericKind::Uint64)
            ) =>
        {
            Some(target)
        }
        _ => None,
    }
}

/// The list and index of an element loan of `list[index]` that selects
/// the element itself.
fn element_loan(instruction: &Instruction) -> Option<(&str, &str)> {
    match instruction {
        Instruction::BeginElementLoan {
            source,
            selector: Operand::Place(index),
            projection,
            ..
        } if projection.is_empty() => Some((source, index)),
        _ => None,
    }
}

/// The view of a list and the index of an element loan taken through it. A
/// proof marks the loan itself, so no fact names the view.
fn element_reborrow(instruction: &Instruction) -> Option<(&str, &str)> {
    match instruction {
        Instruction::ReborrowElement {
            parent,
            selector: Operand::Place(index),
            projection,
            ..
        } if projection.is_empty() => Some((parent, index)),
        _ => None,
    }
}

/// The list and index of a scalar store `list.__set_index(index, value, ..)`.
fn element_store(instruction: &Instruction) -> Option<(&str, &str)> {
    let Instruction::Assign {
        value:
            Rvalue::Call {
                callee:
                    super::CallTarget::Runtime {
                        op: RuntimeOp::List(ListOp::SetIndexScalar(_)),
                        receiver: Some(Operand::Place(list)),
                        ..
                    },
                args,
                ..
            },
        ..
    } = instruction
    else {
        return None;
    };
    match args.first() {
        Some(MirArg {
            value: Operand::Place(index),
            ..
        }) => Some((list, index)),
        _ => None,
    }
}

/// Calls `visit` with each instruction of `block` and what the facts in
/// force before it cover, then applies the instruction to the facts.
fn walk_facts<'a>(
    function: &MirFunction,
    block: &'a BasicBlock,
    mut visit: impl FnMut(usize, &'a Instruction, Covered),
) {
    let mut facts: Vec<Fact<'a>> = Vec::new();
    let covers = |facts: &[Fact<'_>], list: Option<&str>, index: &str| {
        facts
            .iter()
            .any(|fact| fact.index == index && (list.is_none() || fact.list == list))
    };
    for (position, instruction) in block.instructions.iter().enumerate() {
        let read =
            element_read(instruction).filter(|(list, index)| covers(&facts, Some(list), index));
        let covered = if read.is_some() {
            Covered::Read
        } else if advance(function, instruction).is_some_and(|index| covers(&facts, None, index)) {
            Covered::Advance
        } else if element_loan(instruction)
            .is_some_and(|(list, index)| covers(&facts, Some(list), index))
        {
            Covered::Loan
        } else {
            Covered::No
        };
        visit(position, instruction, covered);
        match instruction {
            Instruction::IndexInRange { list, index } => facts.push(Fact {
                list: Some(list),
                index,
            }),
            Instruction::Retain { .. } | Instruction::ProofStep(_) => {}
            Instruction::Release { place } => changes(&mut facts, place),
            Instruction::Lend { place, temp, .. } | Instruction::EndLend { place, temp, .. } => {
                changes(&mut facts, place);
                changes(&mut facts, temp);
            }
            Instruction::Assign { target, .. } if covered == Covered::Read => {
                changes(&mut facts, target)
            }
            _ => facts.clear(),
        }
    }
}

/// Applies a release, a lend, or a store that names `place`: the place
/// may hold another value after it.
fn changes(facts: &mut Vec<Fact<'_>>, place: &str) {
    let root = root_of(place);
    facts.retain(|fact| root_of(fact.index) != root);
    for fact in facts {
        if fact.list.is_some_and(|list| root_of(list) == root) {
            fact.list = None;
        }
    }
}

enum Rewrite {
    FixedAccess(&'static str),
    Trap(ArithmeticTrap),
    UncheckedRead(RuntimeOp),
    UncheckedLoan,
}

/// Names the trap of every numeric operation and marks each access a fact
/// covers. It runs just before the ownership pass.
pub(crate) fn resolve_checks(module: &mut MirModule) {
    let rewrites = {
        // A module the validator cannot read keeps its operations; the
        // validator reports what is wrong with it.
        let Ok(context) = MirLoanValidationContext::new(module) else {
            return;
        };
        collect_module_rewrites(module, Some(&context))
    };
    apply_rewrites(module, rewrites);
}

/// Marks each access a fact covers, and names no trap. The native boundary
/// runs it after runtime operations resolve, so a hand-built element read
/// spelled as a member call gets the unchecked form lowering gives it.
/// Marking is idempotent, and it only drops checks that a fact proves.
pub(crate) fn mark_covered_accesses(module: &mut MirModule) {
    let rewrites = collect_module_rewrites(module, None);
    apply_rewrites(module, rewrites);
}

fn collect_module_rewrites(
    module: &MirModule,
    context: Option<&MirLoanValidationContext<'_>>,
) -> Rewrites {
    let mut rewrites = Vec::new();
    for (function_index, function) in module.functions.iter().enumerate() {
        collect_rewrites(context, function, Some(function_index), &mut rewrites);
    }
    if let Some(top_level) = &module.top_level {
        collect_rewrites(context, top_level, None, &mut rewrites);
    }
    rewrites
}

fn apply_rewrites(module: &mut MirModule, rewrites: Rewrites) {
    for (function, block, position, rewrite) in rewrites {
        let function = match function {
            Some(index) => &mut module.functions[index],
            None => module
                .top_level
                .as_mut()
                .expect("a top-level rewrite has a top-level function"),
        };
        apply_rewrite(&mut function.blocks[block].instructions[position], rewrite);
    }
}

type Rewrites = Vec<(Option<usize>, usize, usize, Rewrite)>;

/// The rewrites of `function`: the marks of what each fact covers, and,
/// with a `context`, the trap of every other numeric operation.
fn collect_rewrites(
    context: Option<&MirLoanValidationContext<'_>>,
    function: &MirFunction,
    function_index: Option<usize>,
    rewrites: &mut Rewrites,
) {
    for (block_index, block) in function.blocks.iter().enumerate() {
        walk_facts(function, block, |position, instruction, covered| {
            let mut push =
                |rewrite| rewrites.push((function_index, block_index, position, rewrite));
            match covered {
                Covered::Read => {
                    if let Some((_, _, name)) = super::fixed_arrays::access_places(instruction) {
                        use super::fixed_arrays::{READ, READ_PROVED, WRITE, WRITE_PROVED};
                        match name {
                            READ => push(Rewrite::FixedAccess(READ_PROVED)),
                            WRITE => push(Rewrite::FixedAccess(WRITE_PROVED)),
                            _ => {}
                        }
                    }

                    if let Some(op) = unchecked_form(instruction) {
                        push(Rewrite::UncheckedRead(op));
                    }
                    return;
                }
                Covered::Advance => {
                    push(Rewrite::Trap(ArithmeticTrap::None));
                    return;
                }
                Covered::Loan => {
                    push(Rewrite::UncheckedLoan);
                    return;
                }
                Covered::No => {}
            }
            if let Some(trap) = context
                .zip(computed(instruction))
                .and_then(|(context, (target, value))| context.table_trap(function, target, value))
            {
                push(Rewrite::Trap(trap));
            }
        });
    }
}

/// The unchecked form of a list element read.
fn unchecked_form(instruction: &Instruction) -> Option<RuntimeOp> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        super::CallTarget::Runtime {
                            op: RuntimeOp::List(op),
                            ..
                        },
                    ..
                },
            ..
        } => op.unchecked().map(RuntimeOp::List),
        _ => None,
    }
}

fn apply_rewrite(instruction: &mut Instruction, rewrite: Rewrite) {
    match (instruction, rewrite) {
        (
            Instruction::Assign { value, .. } | Instruction::WriteLoan { value, .. },
            Rewrite::Trap(new),
        ) => {
            if let Rvalue::Binary { trap, .. } | Rvalue::Unary { trap, .. } = value {
                // A proof still stands for the check the table names.
                if !(*trap == ArithmeticTrap::Proved && new.provable()) {
                    *trap = new;
                }
            }
        }
        (
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee: super::CallTarget::Runtime { op, .. },
                        ..
                    },
                ..
            },
            Rewrite::UncheckedRead(unchecked),
        ) => *op = unchecked,
        (
            Instruction::Assign {
                value:
                    Rvalue::Call {
                        callee: super::CallTarget::Name(name),
                        ..
                    },
                ..
            },
            Rewrite::FixedAccess(proved),
        ) => *name = proved.to_owned(),
        (Instruction::BeginElementLoan { checked, .. }, Rewrite::UncheckedLoan) => *checked = false,
        _ => {}
    }
}

/// Refuses a trap the table does not give, except `None` on an advance a
/// fact covers, and an unchecked read or loan that no fact covers.
pub(crate) fn validate_checks(module: &MirModule) -> std::result::Result<(), String> {
    let context = MirLoanValidationContext::new(module)?;
    for function in module.functions.iter().chain(module.top_level.iter()) {
        for block in &function.blocks {
            let mut result = Ok(());
            walk_facts(function, block, |_, instruction, covered| {
                if result.is_ok() {
                    result = validate_instruction(&context, function, instruction, covered);
                }
            });
            result?;
        }
    }
    Ok(())
}

fn validate_instruction(
    context: &MirLoanValidationContext<'_>,
    function: &MirFunction,
    instruction: &Instruction,
    covered: Covered,
) -> std::result::Result<(), String> {
    let uncovered = |access: &str, (list, index): (&str, &str)| {
        format!(
            "invalid MIR function `{}` {access} `{list}[{index}]` without a bounds check, but no `IndexInRange` covers it",
            function.name
        )
    };
    if let Instruction::Assign {
        value:
            Rvalue::Call {
                callee: super::CallTarget::Name(name),
                ..
            },
        ..
    } = instruction
    {
        if super::fixed_arrays::checked_form(name) != name && covered != Covered::Read {
            return Err(format!(
                "invalid MIR function `{}` accesses a fixed array without a covering IndexInRange",
                function.name
            ));
        }
    }
    if let Some(op) = unchecked_read_op(instruction) {
        if covered != Covered::Read {
            return Err(match element_read(instruction) {
                Some(read) => uncovered("reads", read),
                None => format!(
                    "invalid MIR function `{}` reads with `{op}` outside an element read",
                    function.name
                ),
            });
        }
    }
    if let Instruction::BeginElementLoan { checked: false, .. } = instruction {
        if covered != Covered::Loan {
            return Err(match element_loan(instruction) {
                Some(loan) => uncovered("lends", loan),
                None => format!(
                    "invalid MIR function `{}` begins an element loan through a projection without a bounds check",
                    function.name
                ),
            });
        }
    }
    let Some((target, value)) = computed(instruction) else {
        return Ok(());
    };
    let (Rvalue::Binary { trap, .. } | Rvalue::Unary { trap, .. }) = value else {
        return Ok(());
    };
    let expected = context
        .table_trap(function, target, value)
        .expect("a numeric rvalue has a table trap");
    if *trap == expected
        || (*trap == ArithmeticTrap::None && covered == Covered::Advance)
        || (*trap == ArithmeticTrap::Proved && expected.provable())
    {
        return Ok(());
    }
    Err(format!(
        "invalid MIR function `{}` names trap `{trap:?}` for `{target}`, but its operands need `{expected:?}`",
        function.name
    ))
}

fn unchecked_read_op(instruction: &Instruction) -> Option<RuntimeOp> {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        super::CallTarget::Runtime {
                            op: op @ RuntimeOp::List(list_op),
                            ..
                        },
                    ..
                },
            ..
        } if list_op.is_unchecked() => Some(*op),
        _ => None,
    }
}

#[cfg(test)]
#[path = "mir_checks_tests.rs"]
mod tests;

/// What `--remove-proved-checks` removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProvedChecks {
    /// Element reads and loans that skip their bounds check.
    pub bounds: usize,
    /// Integer operations that skip their overflow or divisor check.
    pub arithmetic: usize,
    /// `assert`s and `ensures`, loop `invariant`, and `decreases` clauses
    /// that are no longer checked.
    pub assertions: usize,
}

impl ProvedChecks {
    pub fn total(self) -> usize {
        self.bounds + self.arithmetic + self.assertions
    }
}

/// Removes the checks `aura verify` proved: it marks each `list` element
/// read or loan proved in range and not negative (see [`mark_proved_access`]),
/// and puts an `IndexInRange` fact before each such fixed-array access, so
/// those accesses skip their bounds check;
/// it names trap `Proved` on each integer operation proved not to fail;
/// and it turns each `assert` or clause check proved to hold into a jump
/// past it, and takes out the code that only such checks read (see
/// `check_regions`). `proved` names sites by function, block, and position in
/// `verified`, the module the verifier read, where a block's terminator
/// is at the position after its last instruction. `verified` was lowered
/// with source locations, which `module` may lack, so positions are
/// matched by the instructions both share. A site that does not match is
/// left checked.
pub(crate) fn remove_proved_checks(
    module: &mut MirModule,
    verified: &MirModule,
    proved: &std::collections::BTreeSet<(String, usize, usize)>,
) -> ProvedChecks {
    let mut removed = ProvedChecks::default();
    // The marked code each function may lose, and the failure blocks of the
    // checks it no longer makes.
    let mut regions: std::collections::BTreeMap<usize, std::collections::BTreeSet<usize>> =
        Default::default();
    let mut held = std::collections::BTreeSet::new();
    // The functions whose callers prove the class invariant they check on
    // entry.
    let mut entered = std::collections::BTreeSet::new();
    // Each target block's facts, by position.
    let mut inserts: std::collections::BTreeMap<(usize, usize), Vec<(usize, Instruction)>> =
        Default::default();
    for (name, block, position) in proved {
        match proved_change(module, verified, name, *block, *position) {
            Some(ProvedChange::Fact(function, block, position, fact)) => inserts
                .entry((function, block))
                .or_default()
                .push((position, *fact)),
            Some(ProvedChange::Trap(function, block, position)) => {
                let instruction =
                    &mut module.functions[function].blocks[block].instructions[position];
                if let Instruction::Assign {
                    value: Rvalue::Binary { trap, .. } | Rvalue::Unary { trap, .. },
                    ..
                } = instruction
                {
                    *trap = ArithmeticTrap::Proved;
                    removed.arithmetic += 1;
                }
            }
            Some(ProvedChange::Branch(function, block)) => {
                let terminator = &mut module.functions[function].blocks[block].terminator;
                if let super::Terminator::Branch {
                    then_label,
                    else_label,
                    ..
                } = terminator
                {
                    held.insert((function, else_label.clone()));
                    *terminator = super::Terminator::Goto(then_label.clone());
                    removed.assertions += 1;
                }
            }
            Some(ProvedChange::Entry(function)) => {
                entered.insert(function);
            }
            Some(ProvedChange::Region(function, region)) => {
                regions.entry(function).or_default().insert(region);
            }
            None => {}
        }
    }
    for ((function, block), mut facts) in inserts {
        facts.sort_by_key(|(position, _)| std::cmp::Reverse(*position));
        let instructions = &mut module.functions[function].blocks[block].instructions;
        for (position, fact) in facts {
            if !mark_proved_access(&mut instructions[position]) {
                instructions.insert(position, fact);
            }
            removed.bounds += 1;
        }
    }
    for (index, function) in module.functions.iter_mut().enumerate() {
        if let Some(regions) = regions.get(&index) {
            removed.assertions += check_regions::remove(function, &|kind, region| {
                regions.contains(&region)
                    && match kind {
                        RegionKind::Condition { fail } => held.contains(&(index, fail.clone())),
                        RegionKind::Value | RegionKind::Invariant => true,
                        RegionKind::EntryInvariant => entered.contains(&index),
                    }
            });
        }
    }
    for function in module.functions.iter_mut().chain(&mut module.top_level) {
        check_regions::drop_marks(function);
    }
    mark_covered_accesses(module);
    removed
}

/// The name `remove_proved_checks` gives the line argument of an element read
/// or scalar store it proves in range. A program cannot spell it, and it names no parameter.
const PROVED_READ: &str = "%proved";

/// Marks `instruction`, when it is a read `list.__index(index, line,
/// column)`, a scalar store `list.__set_index(index, value, line, column)`, or
/// a loan of `list[index]`, as one a proof put in range, and says whether it
/// is.
///
/// The access keeps its checked form, and no fact covers it. The ownership
/// pass and many passes of native code know a shape of code by the checked
/// access it holds: a loop that checks its accesses once where it is
/// entered, a byte read from a `str` in place, a list of constants that is
/// only read. An unchecked access and its fact would hide those shapes, and
/// the program would run slower without the check than with it. The emitter
/// reads the mark and leaves the check out.
fn mark_proved_access(instruction: &mut Instruction) -> bool {
    match instruction {
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        super::CallTarget::Runtime {
                            op: RuntimeOp::List(op),
                            ..
                        },
                    args,
                    ..
                },
            ..
        } if op.unchecked().is_some() && args.len() == 3 => {
            args[1].name = Some(PROVED_READ.to_string());
            true
        }
        Instruction::Assign {
            value:
                Rvalue::Call {
                    callee:
                        super::CallTarget::Runtime {
                            op: RuntimeOp::List(ListOp::SetIndexScalar(_)),
                            ..
                        },
                    args,
                    ..
                },
            ..
        } if args.len() == 4 => {
            args[2].name = Some(PROVED_READ.to_string());
            true
        }
        Instruction::BeginElementLoan { proved, .. }
        | Instruction::ReborrowElement { proved, .. } => {
            *proved = true;
            true
        }
        _ => false,
    }
}

/// Whether `args` are those of an element read a proof put in range.
pub(crate) fn is_proved_read(args: &[MirArg]) -> bool {
    matches!(args, [index, line, column]
        if index.name.is_none()
            && line.name.as_deref() == Some(PROVED_READ)
            && column.name.is_none())
}

/// Whether `args` are those of a scalar store a proof put in range.
pub(crate) fn is_proved_store(args: &[MirArg]) -> bool {
    matches!(args, [index, value, line, column]
        if index.name.is_none()
            && value.name.is_none()
            && line.name.as_deref() == Some(PROVED_READ)
            && column.name.is_none())
}

/// The block whose terminator is the only jump to `label`: a `Branch`
/// whose failure edge it is.
fn only_branch_into(function: &MirFunction, label: &str) -> Option<usize> {
    let mut into = function
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| super::mir_successors(&block.terminator).contains(&label));
    let (index, block) = into.next()?;
    if into.next().is_some() {
        return None;
    }
    match &block.terminator {
        super::Terminator::Branch {
            then_label,
            else_label,
            ..
        } if else_label == label && then_label != label => Some(index),
        _ => None,
    }
}

/// Whether `block` ends in a branch on a union tag test, whose `then` edge
/// MIR validation reads as the proof of that tag.
fn tests_union_tag(block: &BasicBlock) -> bool {
    let super::Terminator::Branch {
        condition: Operand::Place(condition),
        ..
    } = &block.terminator
    else {
        return false;
    };
    block
        .instructions
        .iter()
        .rev()
        .find_map(|instruction| match instruction {
            Instruction::Assign { target, value } if target == condition => {
                Some(matches!(value, Rvalue::UnionTagTest { .. }))
            }
            _ => None,
        })
        .unwrap_or(false)
}

/// The change a proved site makes in `module`.
enum ProvedChange {
    /// An `IndexInRange` fact to put at a function's block's position.
    Fact(usize, usize, usize, Box<Instruction>),
    /// The integer operation at a function's block's position.
    Trap(usize, usize, usize),
    /// The check that ends a function's block.
    Branch(usize, usize),
    /// The class invariant a function checks on entry.
    Entry(usize),
    /// A function's marked stretch of check code, by its number.
    Region(usize, usize),
}

/// The change that removes the check at `position` of block `block` of
/// `name` in `verified`, and where it goes in `module`: the function,
/// block, and position of the same check there.
fn proved_change(
    module: &MirModule,
    verified: &MirModule,
    name: &str,
    block: usize,
    position: usize,
) -> Option<ProvedChange> {
    let debug_only = |instruction: &&Instruction| {
        matches!(
            instruction,
            Instruction::SourceLocation { .. }
                | Instruction::SourceName { .. }
                | Instruction::ProofStep(_)
        )
    };
    let source = verified.functions.iter().find(|f| f.name == name)?;
    let source_block = source.blocks.get(block)?;
    let (function_index, target) = module
        .functions
        .iter()
        .enumerate()
        .find(|(_, f)| f.name == name)?;
    let (block_index, target_block) = target
        .blocks
        .iter()
        .enumerate()
        .find(|(_, b)| b.label == source_block.label)?;
    if position == crate::verify::ENTRY_INVARIANT_SITE {
        return Some(ProvedChange::Entry(function_index));
    }
    if position == crate::verify::CHECK_FAILURE_SITE {
        // The check whose failure block this is: the one branch into the
        // same failure, the same in both lowerings.
        if !matches!(
            source_block.terminator,
            super::Terminator::AssertFail { .. }
        ) || format!("{:?}", source_block.terminator) != format!("{:?}", target_block.terminator)
        {
            return None;
        }
        let source_branch = only_branch_into(source, &source_block.label)?;
        let target_branch = only_branch_into(target, &target_block.label)?;
        let same = source.blocks[source_branch].label == target.blocks[target_branch].label
            && format!("{:?}", source.blocks[source_branch].terminator)
                == format!("{:?}", target.blocks[target_branch].terminator);
        // A union tag test's branch is the proof of the tag that a later
        // payload take relies on, as the owned-match recheck is: keep it.
        if tests_union_tag(&target.blocks[target_branch]) {
            return None;
        }
        return same.then_some(ProvedChange::Branch(function_index, target_branch));
    }
    let instruction = source_block.instructions.get(position)?;
    if let Instruction::ProofStep(ProofStep::Begin { region, kind }) = instruction {
        // Both lowerings number the stretches alike.
        return target_block
            .instructions
            .iter()
            .any(|found| {
                matches!(found, Instruction::ProofStep(ProofStep::Begin { region: number, kind: found })
                    if number == region && found == kind)
            })
            .then_some(ProvedChange::Region(function_index, *region));
    }
    // The check is the n-th instruction both lowerings emit.
    let shared = source_block.instructions[..position]
        .iter()
        .filter(|instruction| !debug_only(instruction))
        .count();
    let (target_position, found) = target_block
        .instructions
        .iter()
        .enumerate()
        .filter(|(_, instruction)| !debug_only(instruction))
        .nth(shared)?;
    (format!("{found:?}") == format!("{instruction:?}")).then_some(())?;
    if let Instruction::Assign {
        value: Rvalue::Binary { trap, .. } | Rvalue::Unary { trap, .. },
        ..
    } = found
    {
        return trap.provable().then_some(ProvedChange::Trap(
            function_index,
            block_index,
            target_position,
        ));
    }
    let (list, index) = element_read(found)
        .or_else(|| element_loan(found))
        .or_else(|| element_reborrow(found))
        .or_else(|| element_store(found))?;
    let fact = Instruction::IndexInRange {
        list: list.to_string(),
        index: index.to_string(),
    };
    Some(ProvedChange::Fact(
        function_index,
        block_index,
        target_position,
        Box::new(fact),
    ))
}
