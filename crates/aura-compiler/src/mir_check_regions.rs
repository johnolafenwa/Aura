//! The code a check runs to find its answer (ADR-0350).
//!
//! A check is a condition and a stop when it is false. When a proof shows
//! that it holds, a build may leave out both, and with the condition the
//! values only it reads: the copies `old(...)` takes, a `decreases`
//! measure. Lowering for the verifier and for such a build puts a pair of
//! marks around each of these stretches of code. The verifier names a
//! stretch by the place of its first mark when every step in it is proved
//! not to stop the program, and [`remove`] then takes it out.
//!
//! A stretch is taken out only when nothing after it could tell. It must
//! change nothing but locals of its own (see [`Region::own_locals`]), and
//! nothing outside it may read those.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    instruction_place_mentions, mir_successors, terminator_place_mentions, CallTarget, Instruction,
    MethodDispatch, MirArg, MirFunction, Operand, ProofStep, Rvalue, Terminator,
};
use crate::runtime_ops::{ArrayOp, FunctionOp, RuntimeOp, SpanOp};

/// What a marked stretch of code computes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RegionKind {
    /// The condition of the check whose failure block is `fail`. The
    /// stretch ends at the branch into it.
    Condition { fail: String },
    /// The value of a local that only checks read.
    Value,
    /// The checks of a class invariant that hold for `self` on entry to a
    /// method: its callers prove them.
    EntryInvariant,
    /// The checks of a class invariant anywhere else.
    Invariant,
}

/// A marked stretch of a function: after the instruction `begin`, up to the
/// instruction `end`, each a block and a position.
#[derive(Clone, Debug)]
pub(crate) struct Region {
    pub(crate) kind: RegionKind,
    pub(crate) begin: (usize, usize),
    pub(crate) end: (usize, usize),
    /// Every block it reaches, with the first and the last.
    blocks: BTreeSet<usize>,
}

fn root(place: &str) -> &str {
    place.split('.').next().unwrap_or(place)
}

/// The marked stretches of `function` whose end is found, in block order.
pub(crate) fn regions(function: &MirFunction) -> Vec<Region> {
    let mut ends: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let mut begins = Vec::new();
    for (block, code) in function.blocks.iter().enumerate() {
        for (position, instruction) in code.instructions.iter().enumerate() {
            match instruction {
                Instruction::ProofStep(ProofStep::Begin { region, kind }) => {
                    begins.push((*region, kind.clone(), (block, position)));
                }
                Instruction::ProofStep(ProofStep::End { region }) => {
                    ends.insert(*region, (block, position));
                }
                _ => {}
            }
        }
    }
    if begins.is_empty() {
        return Vec::new();
    }
    let labels: BTreeMap<&str, usize> = function
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (block.label.as_str(), index))
        .collect();
    begins
        .into_iter()
        .filter_map(|(region, kind, begin)| {
            let end = *ends.get(&region)?;
            let mut blocks = BTreeSet::from([begin.0]);
            if begin.0 == end.0 {
                return (begin.1 < end.1).then_some(Region {
                    kind,
                    begin,
                    end,
                    blocks,
                });
            }
            let mut work = vec![begin.0];
            while let Some(block) = work.pop() {
                if block == end.0 {
                    continue;
                }
                for label in mir_successors(&function.blocks[block].terminator) {
                    let next = *labels.get(label)?;
                    // A jump back to the start leaves the stretch.
                    if next == begin.0 {
                        return None;
                    }
                    if blocks.insert(next) {
                        work.push(next);
                    }
                }
            }
            blocks.contains(&end.0).then_some(Region {
                kind,
                begin,
                end,
                blocks,
            })
        })
        .collect()
}

/// Whether running `op` changes nothing but the places it is given.
fn changes_only_its_places(op: RuntimeOp) -> bool {
    match op {
        RuntimeOp::List(_)
        | RuntimeOp::Dict(_)
        | RuntimeOp::Set(_)
        | RuntimeOp::Str(_)
        | RuntimeOp::Scalar(_)
        | RuntimeOp::Value(_) => true,
        RuntimeOp::Array(op) => matches!(
            op,
            ArrayOp::Shape
                | ArrayOp::Len
                | ArrayOp::Clone
                | ArrayOp::Get
                | ArrayOp::Sum
                | ArrayOp::Min
                | ArrayOp::Max
                | ArrayOp::Mean
                | ArrayOp::FastSum
                | ArrayOp::FastMean
                | ArrayOp::Index
                | ArrayOp::Slice
                | ArrayOp::ReadAt
        ),
        RuntimeOp::Span(op) => !matches!(op, SpanOp::Extract | SpanOp::Restore | SpanOp::Fill),
        RuntimeOp::Function(op) => matches!(
            op,
            FunctionOp::ArrayFromList
                | FunctionOp::ListWithCapacity
                | FunctionOp::DictWithCapacity
                | FunctionOp::SetWithCapacity
                | FunctionOp::ListEmpty
                | FunctionOp::DictEmpty
                | FunctionOp::SetEmpty
                | FunctionOp::Range
                | FunctionOp::Abs
                | FunctionOp::Min
                | FunctionOp::Max
                | FunctionOp::Sqrt
                | FunctionOp::Round
                | FunctionOp::Divmod
                | FunctionOp::Ord
                | FunctionOp::Chr
        ),
        RuntimeOp::Host(op) => op.name().starts_with("math::is_"),
        _ => false,
    }
}

impl Region {
    /// Whether instruction `at`, or the terminator of its block when `at`
    /// is past the last one, belongs to the stretch.
    pub(crate) fn holds(&self, at: (usize, usize)) -> bool {
        self.blocks.contains(&at.0)
            && (at.0 != self.begin.0 || at.1 > self.begin.1)
            && (at.0 != self.end.0 || at.1 < self.end.1)
    }

    /// The code of the stretch.
    fn code<'f>(&self, function: &'f MirFunction) -> Vec<&'f Instruction> {
        let mut code = Vec::new();
        for &block in &self.blocks {
            for (position, instruction) in function.blocks[block].instructions.iter().enumerate() {
                if self.holds((block, position)) {
                    code.push(instruction);
                }
            }
        }
        code
    }

    /// The locals the stretch gives a value, when those are all it can
    /// change: it writes to no other place, moves no value out of one, and
    /// calls only operations that read their operands and functions that
    /// `pure` accepts. `None` for any other code, and for code this does
    /// not know.
    pub(crate) fn own_locals(
        &self,
        function: &MirFunction,
        pure: &dyn Fn(&str) -> bool,
    ) -> Option<BTreeSet<String>> {
        let code = self.code(function);
        let mut own = BTreeSet::new();
        for instruction in &code {
            match instruction {
                Instruction::Assign { target, .. } if !target.contains('.') => {
                    own.insert(target.clone());
                }
                Instruction::ReadLoan { target, .. } if !target.contains('.') => {
                    own.insert(target.clone());
                }
                Instruction::BeginLoan { loan, mutable, .. }
                | Instruction::BeginElementLoan { loan, mutable, .. }
                | Instruction::Reborrow { loan, mutable, .. }
                | Instruction::ReborrowElement { loan, mutable, .. }
                    if !mutable =>
                {
                    own.insert(loan.clone());
                }
                _ => {}
            }
        }
        for &block in &self.blocks {
            if block == self.end.0 {
                continue;
            }
            match &function.blocks[block].terminator {
                Terminator::Goto(_) | Terminator::Unreachable => {}
                Terminator::Branch { condition, .. } => self.reads(condition, &own)?,
                Terminator::Match { scrutinee, .. } => self.reads(scrutinee, &own)?,
                Terminator::ForRange { binding, .. } => {
                    own.insert(root(binding).to_string());
                }
                // A failure of a check inside the condition: the verifier
                // proves that it is not reached.
                Terminator::AssertFail { .. } => {}
                Terminator::Return(_) => return None,
            }
        }
        let owns = |place: &str| own.contains(root(place)).then_some(());
        for instruction in code {
            match instruction {
                Instruction::Assign { target, value } => {
                    owns(target)?;
                    self.computes(value, &own, pure)?;
                }
                Instruction::ReadLoan { target, .. } => owns(target)?,
                Instruction::BeginLoan { loan, .. }
                | Instruction::Reborrow { loan, .. }
                | Instruction::EndLoan { loan } => owns(loan)?,
                Instruction::BeginElementLoan { loan, selector, .. }
                | Instruction::ReborrowElement { loan, selector, .. } => {
                    owns(loan)?;
                    self.reads(selector, &own)?;
                }
                Instruction::EndOwner { place } => owns(place)?,
                Instruction::Eval { value } => self.reads(value, &own)?,
                Instruction::Safepoint
                | Instruction::IndexInRange { .. }
                | Instruction::SourceLocation { .. }
                | Instruction::SourceName { .. }
                | Instruction::ProofStep(_) => {}
                _ => return None,
            }
        }
        Some(own)
    }

    /// `operand` moves no value out of a place outside the stretch.
    fn reads(&self, operand: &Operand, own: &BTreeSet<String>) -> Option<()> {
        match operand {
            Operand::MovePlace(place) if !own.contains(root(place)) => None,
            _ => Some(()),
        }
    }

    fn arguments(&self, args: &[MirArg], own: &BTreeSet<String>) -> Option<()> {
        args.iter().try_for_each(|arg| {
            if arg
                .writeback_place
                .as_deref()
                .is_some_and(|place| !own.contains(root(place)))
            {
                return None;
            }
            self.reads(&arg.value, own)
        })
    }

    fn computes(
        &self,
        value: &Rvalue,
        own: &BTreeSet<String>,
        pure: &dyn Fn(&str) -> bool,
    ) -> Option<()> {
        let all = |operands: &[Operand]| operands.iter().try_for_each(|item| self.reads(item, own));
        match value {
            Rvalue::Use(value)
            | Rvalue::Unary { value, .. }
            | Rvalue::Cast { value, .. }
            | Rvalue::NoneTest { value }
            | Rvalue::UnionInject { value, .. }
            | Rvalue::TraitObjectHolds { value, .. }
            | Rvalue::TupleElement { tuple: value, .. }
            | Rvalue::VariantPayload {
                scrutinee: value, ..
            }
            | Rvalue::Member { object: value, .. } => self.reads(value, own),
            Rvalue::Binary { left, right, .. } => {
                self.reads(left, own)?;
                self.reads(right, own)
            }
            Rvalue::UnionTagTest { .. } | Rvalue::ModuleConstant { .. } => Some(()),
            Rvalue::TupleTakeElement { place, .. } | Rvalue::UnionTakePayload { place, .. } => {
                own.contains(root(place)).then_some(())
            }
            Rvalue::VecLiteral { elements, .. }
            | Rvalue::TupleLiteral { elements, .. }
            | Rvalue::SetLiteral { elements, .. }
            | Rvalue::EnumVariant {
                payloads: elements, ..
            } => all(elements),
            Rvalue::MapLiteral { entries, .. } => entries.iter().try_for_each(|entry| {
                self.reads(&entry.key, own)?;
                self.reads(&entry.value, own)
            }),
            Rvalue::Call { callee, args, .. } => {
                self.arguments(args, own)?;
                match callee {
                    CallTarget::Runtime {
                        op,
                        receiver,
                        receiver_place,
                    } if changes_only_its_places(*op) => {
                        if let Some(receiver) = receiver {
                            self.reads(receiver, own)?;
                        }
                        let kept = crate::verify::runtime_op_is_pure(*op)
                            || receiver_place
                                .as_deref()
                                .is_none_or(|place| own.contains(root(place)));
                        kept.then_some(())
                    }
                    CallTarget::Name(name) if pure(name) => Some(()),
                    CallTarget::Member {
                        object,
                        dispatch: Some(MethodDispatch::Static { function }),
                        ..
                    } if pure(function) => self.reads(object, own),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The local an instruction defines or ends, which
/// `instruction_place_mentions` leaves out.
fn defined(instruction: &Instruction) -> Option<&str> {
    match instruction {
        Instruction::Assign { target, .. } => Some(target),
        Instruction::BeginLoan { loan, .. }
        | Instruction::BeginElementLoan { loan, .. }
        | Instruction::BeginReturnedLoan { loan, .. }
        | Instruction::Reborrow { loan, .. }
        | Instruction::ReborrowElement { loan, .. } => Some(loan),
        _ => None,
    }
}

/// Whether code of `function` outside `region` names a local in `own`.
fn read_outside(function: &MirFunction, region: &Region, own: &BTreeSet<String>) -> bool {
    let mut mentions = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for (position, instruction) in block.instructions.iter().enumerate() {
            if !region.holds((index, position)) {
                instruction_place_mentions(instruction, &mut mentions);
                mentions.extend(defined(instruction));
            }
        }
        if !region.holds((index, block.instructions.len())) {
            if let Terminator::ForRange { binding, .. } = &block.terminator {
                mentions.push(binding);
            }
            mentions.extend(terminator_place_mentions(&block.terminator));
        }
    }
    mentions.iter().any(|place| own.contains(root(place)))
}

/// Drops each block nothing jumps to.
fn drop_unreached_blocks(function: &mut MirFunction) {
    let mut reached = BTreeSet::new();
    let mut work = vec![function.entry.as_str()];
    let blocks: BTreeMap<&str, &Terminator> = function
        .blocks
        .iter()
        .map(|block| (block.label.as_str(), &block.terminator))
        .collect();
    while let Some(label) = work.pop() {
        if reached.insert(label.to_string()) {
            if let Some(terminator) = blocks.get(label) {
                work.extend(mir_successors(terminator));
            }
        }
    }
    function
        .blocks
        .retain(|block| reached.contains(&block.label));
}

/// Drops each copy into a compiler-made local that nothing reads, such as
/// the last `decreases` measure once no check compares it.
fn drop_unread_copies(function: &mut MirFunction) {
    let mut read = BTreeSet::new();
    let mut mentions = Vec::new();
    for block in &function.blocks {
        for instruction in &block.instructions {
            instruction_place_mentions(instruction, &mut mentions);
            if !matches!(instruction, Instruction::Assign { .. }) {
                mentions.extend(defined(instruction));
            }
        }
        mentions.extend(terminator_place_mentions(&block.terminator));
    }
    read.extend(mentions.into_iter().map(|place| root(place).to_string()));
    for block in &mut function.blocks {
        block.instructions.retain(|instruction| {
            !matches!(
                instruction,
                Instruction::Assign {
                    target,
                    value: Rvalue::Use(Operand::Place(_) | Operand::Int(_) | Operand::Bool(_)),
                } if target.starts_with("%t") && !target.contains('.') && !read.contains(target)
            )
        });
    }
}

/// Takes the code of `region` out of `function`, and adds to `seams` the
/// blocks where the code before it now meets the code after it.
fn take_out(function: &mut MirFunction, region: &Region, seams: &mut BTreeSet<String>) {
    let (begin, end) = (region.begin, region.end);
    seams.insert(function.blocks[end.0].label.clone());
    if let (RegionKind::Condition { .. }, Terminator::Goto(pass)) =
        (&region.kind, &function.blocks[end.0].terminator)
    {
        seams.insert(pass.clone());
    }
    if begin.0 == end.0 {
        function.blocks[begin.0].instructions.drain(begin.1..=end.1);
        return;
    }
    let after = function.blocks[end.0].label.clone();
    function.blocks[end.0].instructions.drain(..=end.1);
    let first = &mut function.blocks[begin.0];
    first.instructions.truncate(begin.1);
    first.terminator = Terminator::Goto(after);
}

/// Joins each block in `seams` to the one block that jumps to it, so the
/// code has the shape it would have without the check.
fn join_seams(function: &mut MirFunction, seams: &BTreeSet<String>) {
    for label in seams {
        let mut into = function
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| mir_successors(&block.terminator).contains(&label.as_str()));
        let (Some((before, block)), None) = (into.next(), into.next()) else {
            continue;
        };
        let Some(after) = function
            .blocks
            .iter()
            .position(|block| &block.label == label)
        else {
            continue;
        };
        if !matches!(block.terminator, Terminator::Goto(_))
            || before == after
            || &function.entry == label
        {
            continue;
        }
        let joined = function.blocks.remove(after);
        let before = before - usize::from(after < before);
        let block = &mut function.blocks[before];
        block.instructions.extend(joined.instructions);
        block.terminator = joined.terminator;
    }
}

/// Takes out of `function` each marked stretch that `proved` accepts and
/// that nothing else needs, and returns how many held class invariants.
/// The caller has already removed the branch each proved check ends in.
pub(super) fn remove(
    function: &mut MirFunction,
    proved: &dyn Fn(&RegionKind, usize) -> bool,
) -> usize {
    let numbers = |function: &MirFunction, region: &Region| match &function.blocks[region.begin.0]
        .instructions[region.begin.1]
    {
        Instruction::ProofStep(ProofStep::Begin { region, .. }) => *region,
        _ => unreachable!("a region starts at its mark"),
    };
    let mut invariants = 0;
    let mut seams = BTreeSet::new();
    loop {
        // A value that a dropped check read is not needed any more, so
        // each round can free the next.
        drop_unreached_blocks(function);
        drop_unread_copies(function);
        let found = regions(function).into_iter().find(|region| {
            proved(&region.kind, numbers(function, region))
                && region
                    .own_locals(function, &|_| true)
                    .is_some_and(|own| !read_outside(function, region, &own))
        });
        let Some(region) = found else {
            join_seams(function, &seams);
            return invariants;
        };
        invariants += usize::from(matches!(
            region.kind,
            RegionKind::Invariant | RegionKind::EntryInvariant
        ));
        take_out(function, &region, &mut seams);
    }
}

/// Drops the marks, which only the verifier and [`remove`] read.
pub(super) fn drop_marks(function: &mut MirFunction) {
    for block in &mut function.blocks {
        block
            .instructions
            .retain(|instruction| !matches!(instruction, Instruction::ProofStep(_)));
    }
}

#[cfg(test)]
#[path = "mir_check_regions_tests.rs"]
mod tests;
