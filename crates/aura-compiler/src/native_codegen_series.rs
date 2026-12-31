//! Sum a proved polynomial over a unit-step integer range. The body may
//! select or exclude one residue class. This pass only sees proved traps
//! after the ordinary verifier and check removal. It never removes a
//! remaining runtime check or runs where a loop must poll the scheduler.
//!
//! Compute the low word of the exact sum. The verifier has already proved
//! the original additions and products fit, including every prefix. The
//! *formula* can have larger intermediates, so use wrapping operations and
//! divide factors before multiplying. Never mark these operations no-wrap.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};
use fills::next;
use range_loops::assigned;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Polynomial([i64; 4]);

impl Polynomial {
    const INDEX: Self = Self([0, 1, 0, 0]);

    fn constant(n: i64) -> Self {
        Self([n, 0, 0, 0])
    }

    fn add(self, rhs: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i].wrapping_add(rhs.0[i])))
    }

    fn multiply(self, rhs: Self) -> Option<Self> {
        let mut result = [0i64; 4];
        for (i, a) in self.0.into_iter().enumerate() {
            for (j, b) in rhs.0.into_iter().enumerate() {
                if a != 0 && b != 0 {
                    let coefficient = result.get_mut(i + j)?;
                    *coefficient = coefficient.wrapping_add(a.wrapping_mul(b));
                }
            }
        }
        Some(Self(result))
    }

    /// Substitute first + step * k for the range index.
    fn progression(self, first: i64, step: i64) -> Self {
        let x = Self([first, step, 0, 0]);
        let [a, b, c, d] = self.0;
        [c, b, a].into_iter().fold(Self::constant(d), |p, value| {
            p.multiply(x)
                .expect("substitution preserves degree")
                .add(Self::constant(value))
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Filter {
    divisor: i64,
    residue: i64,
    exclude: bool,
}

pub(super) struct Series {
    total: String,
    limit: String,
    exit: String,
    polynomial: Polynomial,
    filter: Option<Filter>,
    /// A helper can require a runtime upper bound on the input.
    guard: Option<(String, i64)>,
}

type Blocks<'a> = HashMap<&'a str, &'a BasicBlock>;

pub(super) fn plans(module: &MirModule, function: &MirFunction) -> HashMap<String, Series> {
    if !function.blocks.iter().any(|b| {
        b.instructions.iter().any(|i| {
            matches!(
                i,
                Instruction::Assign {
                    value: Rvalue::Binary {
                        op: BinaryOp::Add,
                        trap: ArithmeticTrap::Proved,
                        ..
                    },
                    ..
                }
            )
        })
    }) {
        return HashMap::new();
    }
    let blocks = function
        .blocks
        .iter()
        .map(|b| (b.label.as_str(), b))
        .collect();
    function
        .blocks
        .iter()
        .filter_map(|entry| Some((entry.label.clone(), plan(module, function, entry, &blocks)?)))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Term {
    Poly(Polynomial),
    Total,
    Updated(Polynomial),
    Remainder(i64),
    Test(Filter),
    /// The condition is true for every index below this endpoint.
    WhenBelow(i64),
    OtherBool,
}

/// Only a checked, single update of the form total + P(index) is allowed.
/// Keep the accumulator out of the polynomial, including through copies.
fn expression(value: &Rvalue, terms: &HashMap<&str, Term>) -> Option<Term> {
    use Term::*;
    let read = |operand: &Operand| match operand {
        Operand::Place(name) => terms.get(name.as_str()).copied(),
        Operand::Bool(_) => Some(OtherBool),
        _ => Some(Poly(Polynomial::constant(range_loops::int_constant(
            operand,
        )?))),
    };
    if let Rvalue::Use(arg) = value {
        return read(arg);
    }
    let Rvalue::Binary {
        op,
        left,
        right,
        trap,
        ..
    } = value
    else {
        return None;
    };
    match (op, trap, read(left)?, read(right)?) {
        (BinaryOp::Add, ArithmeticTrap::Proved, Poly(x), Poly(y)) => Some(Poly(x.add(y))),
        (BinaryOp::Mul, ArithmeticTrap::Proved, Poly(x), Poly(y)) => Some(Poly(x.multiply(y)?)),
        (BinaryOp::Add, ArithmeticTrap::Proved, Total, Poly(x)) => Some(Updated(x)),
        (
            BinaryOp::Mod,
            ArithmeticTrap::Proved,
            Poly(Polynomial::INDEX),
            Poly(Polynomial([divisor, 0, 0, 0])),
        ) if divisor > 0 => Some(Remainder(divisor)),
        (
            BinaryOp::Eq | BinaryOp::NotEq,
            ArithmeticTrap::None,
            Remainder(divisor),
            Poly(Polynomial([residue, 0, 0, 0])),
        ) if (0..divisor).contains(&residue) => Some(Test(Filter {
            divisor,
            residue,
            exclude: *op == BinaryOp::NotEq,
        })),
        (
            BinaryOp::LessEq,
            ArithmeticTrap::None,
            Poly(Polynomial([0, 0, 0, 0])),
            Poly(Polynomial::INDEX),
        ) => Some(WhenBelow(i64::MAX)),
        (
            BinaryOp::Less,
            ArithmeticTrap::None,
            Poly(Polynomial::INDEX),
            Poly(Polynomial([n, 0, 0, 0])),
        ) if n > 0 => Some(WhenBelow(n)),
        (
            BinaryOp::LessEq,
            ArithmeticTrap::None,
            Poly(Polynomial::INDEX),
            Poly(Polynomial([n, 0, 0, 0])),
        ) if n >= 0 => Some(WhenBelow(n.saturating_add(1))),
        (
            BinaryOp::Less
            | BinaryOp::LessEq
            | BinaryOp::Greater
            | BinaryOp::GreaterEq
            | BinaryOp::Eq
            | BinaryOp::NotEq,
            ArithmeticTrap::None,
            _,
            _,
        ) => Some(OtherBool),
        _ => None,
    }
}

/// A unary helper can contribute an expression of the loop index. Follow
/// its actual scalar instructions, never a claimed result. A condition
/// such as `x < 100` is true on the whole range when the endpoint is at
/// most 100. Record that guard before following the true arm. For any
/// other branch both paths must be effect-free and return the same term.
/// This includes the short-circuit calculations left by proved assertions.
fn helper(
    module: &MirModule,
    value: &Rvalue,
    terms: &HashMap<&str, Term>,
    bound: &mut i64,
) -> Option<Term> {
    let Rvalue::Call {
        callee: CallTarget::Name(name),
        args,
        type_args,
    } = value
    else {
        return expression(value, terms);
    };
    let [MirArg {
        name: None,
        value: Operand::Place(arg),
        writeback_place: None,
    }] = args.as_slice()
    else {
        return None;
    };
    if !type_args.is_empty() || terms.get(arg.as_str()) != Some(&Term::Poly(Polynomial::INDEX)) {
        return None;
    }
    let f = module.functions.iter().find(|f| f.name == *name)?;
    let [param] = f.params.as_slice() else {
        return None;
    };
    let int = Type::named("int64");
    let boolean = Type::named("bool");
    if f.receiver.is_some()
        || param.ty != int
        || param.passing != MirReceiverKind::Borrow
        || (f.return_type != int && f.return_type != boolean)
    {
        return None;
    }
    let initial = HashMap::from([(param.name.as_str(), Term::Poly(Polynomial::INDEX))]);
    let mut paths = vec![(f.entry.as_str(), initial)];
    let mut result = None;
    // Limit the analysis even if a callee contains a cycle or many paths.
    for _ in 0..64 {
        let Some((label, mut locals)) = paths.pop() else {
            return result;
        };
        let block = f.blocks.iter().find(|b| b.label == label)?;
        for instruction in &block.instructions {
            let (target, value) = assigned(instruction)?;
            let ty = &f.local_types.iter().find(|l| l.name == target)?.ty;
            if !target.starts_with("%t")
                || target.contains(['.', '['])
                || (*ty != int && *ty != boolean)
            {
                return None;
            }
            let term = expression(value, &locals)?;
            locals.insert(target, term);
        }
        match &block.terminator {
            Terminator::Goto(next) => paths.push((next, locals)),
            Terminator::Branch {
                condition: Operand::Place(flag),
                then_label,
                else_label,
            } => {
                if let Term::WhenBelow(n) = locals.get(flag.as_str())? {
                    *bound = (*bound).min(*n);
                } else {
                    paths.push((else_label, locals.clone()));
                }
                paths.push((then_label, locals));
            }
            Terminator::Return(Operand::Place(name)) => {
                let value = *locals.get(name.as_str())?;
                if !matches!(value, Term::Poly(_) | Term::Test(_))
                    || result.replace(value).is_some_and(|old| old != value)
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    None
}

/// Only compare the accumulator and scalar temporaries. In particular,
/// never skip a projection, a borrowed read or a call in an invariant.
fn invariant_value(value: &Rvalue, total: &str) -> bool {
    let scalar = |op: &Operand| match op {
        Operand::Int(_) | Operand::Bool(_) => true,
        Operand::Place(p) => p == total || p.starts_with("%t") && !p.contains(['.', '[']),
        _ => false,
    };
    match value {
        Rvalue::Use(op) => scalar(op),
        Rvalue::Binary {
            left,
            right,
            op,
            trap,
            ..
        } if scalar(left) && scalar(right) => matches!(
            (op, trap),
            (
                BinaryOp::Add | BinaryOp::Mul | BinaryOp::Sub,
                ArithmeticTrap::Proved
            ) | (
                BinaryOp::Less
                    | BinaryOp::LessEq
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEq
                    | BinaryOp::Eq
                    | BinaryOp::NotEq,
                ArithmeticTrap::None
            )
        ),
        _ => false,
    }
}

/// Proved loop clauses leave their scalar calculations, including the
/// two arms of a short-circuit comparison. Both arms must rejoin without
/// an assertion, call, unchecked effect or other exit.
fn test_block<'a>(
    header: &'a BasicBlock,
    blocks: &Blocks<'a>,
    region: &mut Vec<&'a BasicBlock>,
    cursor: &str,
    limit: &str,
) -> Option<(&'a BasicBlock, &'a str)> {
    let mut b = header;
    loop {
        if region.len() > 16 {
            return None;
        }
        region.push(b);
        match &b.terminator {
            Terminator::Goto(_) => b = next(b, blocks)?,
            Terminator::Branch {
                condition: Operand::Place(flag),
                then_label,
                else_label,
            } => {
                let yes = *blocks.get(then_label.as_str())?;
                let (target, value) = assigned(b.instructions.last()?)?;
                if target != flag {
                    return None;
                }
                if matches!(value, Rvalue::Binary {
                    op: BinaryOp::Less,
                    left: Operand::Place(left),
                    right: Operand::Place(right),
                    ..
                } if left == cursor && right == limit)
                {
                    return Some((yes, else_label));
                }
                let no = *blocks.get(else_label.as_str())?;
                b = next(yes, blocks)?;
                if next(no, blocks)?.label != b.label {
                    return None;
                }
                region.extend([yes, no]);
            }
            _ => return None,
        }
    }
}

/// Follow only empty joins to the one loop poll and the original header.
fn returns_to<'a>(
    mut b: &'a BasicBlock,
    header: &BasicBlock,
    blocks: &Blocks<'a>,
    region: &mut Vec<&'a BasicBlock>,
) -> Option<()> {
    for _ in 0..4 {
        region.push(b);
        match &b.instructions[..] {
            [] => b = next(b, blocks)?,
            [Instruction::Safepoint] if next(b, blocks)?.label == header.label => return Some(()),
            _ => return None,
        }
    }
    None
}

fn plan<'a>(
    module: &MirModule,
    f: &MirFunction,
    entry: &'a BasicBlock,
    blocks: &Blocks<'a>,
) -> Option<Series> {
    let [.., start, stop] = entry.instructions.as_slice() else {
        return None;
    };
    let (cursor, Rvalue::Use(Operand::Int(0))) = assigned(start)? else {
        return None;
    };
    let (limit, Rvalue::Use(_)) = assigned(stop)? else {
        return None;
    };
    let header = next(entry, blocks)?;
    let (index, Rvalue::Use(Operand::Place(from))) = assigned(header.instructions.first()?)? else {
        return None;
    };
    if from != cursor
        || cursor == limit
        || [cursor, limit, index].iter().any(|n| !n.starts_with("%t"))
    {
        return None;
    }
    let mut region = Vec::new();
    let (step, exit) = test_block(header, blocks, &mut region, cursor, limit)?;
    let [increment] = step.instructions.as_slice() else {
        return None;
    };
    let (
        target,
        Rvalue::Binary {
            op: BinaryOp::Add,
            left: Operand::Place(old),
            right: Operand::Int(1),
            trap: ArithmeticTrap::Proved,
            ..
        },
    ) = assigned(increment)?
    else {
        return None;
    };
    if target != cursor || old != cursor {
        return None;
    }
    let prelude = region.len();
    region.push(step);
    let body = next(step, blocks)?;
    region.push(body);
    let mut terms = HashMap::from([(index, Term::Poly(Polynomial::INDEX))]);
    let mut bound = i64::MAX;
    let (update, filter) = match &body.terminator {
        Terminator::Goto(_) => (body, None),
        Terminator::Branch {
            condition: Operand::Place(test),
            then_label,
            else_label,
        } => {
            for inst in &body.instructions {
                let (target, value) = assigned(inst)?;
                let term = helper(module, value, &terms, &mut bound)?;
                if terms.insert(target, term).is_some() {
                    return None;
                }
            }
            let Term::Test(filter) = terms.get(test.as_str())? else {
                return None;
            };
            returns_to(
                blocks.get(else_label.as_str())?,
                header,
                blocks,
                &mut region,
            )?;
            let update = *blocks.get(then_label.as_str())?;
            region.push(update);
            (update, Some(*filter))
        }
        _ => return None,
    };
    returns_to(next(update, blocks)?, header, blocks, &mut region)?;
    let last = update.instructions.last()?;
    let (total, _) = assigned(last)?;
    if total.contains(['.', '['])
        || !entry
            .instructions
            .iter()
            .any(|i| assigned(i).is_some_and(|(n, _)| n == total))
        || [index, cursor, limit].contains(&total)
        || terms.insert(total, Term::Total).is_some()
        || range_loops::escapes(f, total)
    {
        return None;
    }
    for inst in &update.instructions {
        let (target, value) = assigned(inst)?;
        let term = helper(module, value, &terms, &mut bound)?;
        if terms.insert(target, term).is_some() && !std::ptr::eq(inst, last) {
            return None;
        }
    }
    let Term::Updated(polynomial) = terms[total] else {
        return None;
    };
    let ty = |n: &str| f.local_types.iter().find(|l| l.name == n).map(|l| &l.ty);
    let int = Type::named("int64");
    let boolean = Type::named("bool");
    if [total, index, cursor, limit]
        .iter()
        .any(|n| ty(n) != Some(&int))
    {
        return None;
    }
    if exit == entry.label
        || region
            .iter()
            .any(|b| b.label == exit || b.label == entry.label)
    {
        return None;
    }
    let mut temps = HashSet::new();
    for (position, b) in region.iter().enumerate() {
        for inst in &b.instructions {
            if matches!(inst, Instruction::Safepoint) || std::ptr::eq(inst, last) {
                continue;
            }
            let (target, value) = assigned(inst)?;
            if !target.starts_with("%t")
                || target == total
                || target == limit
                || (target == cursor && !std::ptr::eq(inst, increment))
                || (target == index && !std::ptr::eq(inst, header.instructions.first()?))
            {
                return None;
            }
            let target_ty = ty(target)?;
            if target_ty != &int && target_ty != &boolean {
                return None;
            }
            if position < prelude && !invariant_value(value, total) {
                return None;
            }
            temps.insert(target);
        }
    }
    // A skipped temporary must not be live after the range. The cursor
    // is initialized by the entry, which we retain, so exclude that one
    // definition from the scan and require every use to be inside.
    let mut mentions = Vec::new();
    for b in &f.blocks {
        if region.iter().any(|r| std::ptr::eq(*r, b)) {
            continue;
        }
        mentions.clear();
        for inst in &b.instructions {
            if !std::ptr::eq(inst, start) {
                instruction_place_mentions(inst, &mut mentions);
            }
        }
        mentions.extend(terminator_place_mentions(&b.terminator));
        if mentions
            .iter()
            .any(|p| temps.contains(list_snapshots::root(p)))
        {
            return None;
        }
    }
    Some(Series {
        total: total.into(),
        limit: limit.into(),
        exit: exit.into(),
        polynomial,
        filter,
        guard: (bound < i64::MAX).then(|| (cursor.into(), bound)),
    })
}

impl FunctionCompiler<'_> {
    /// Sum P(0) through P(n-1). For t=n(n-1)/2, the first three power
    /// sums are t, t+n(n-1)(n-2)/3 and t*t. Divide the even factor by
    /// two and the factor divisible by three by three before multiplying.
    fn sum_polynomial(&mut self, polynomial: Polynomial, n: Val) -> Val {
        let [a, b, c, d] = polynomial.0;
        let mut result = self.builder.imul_imm(n, a);
        let one_less = self.builder.iadd_imm(n, -1);
        let two = self.builder.iconst(types::I64, 2);
        let half = self.builder.udiv(n, two);
        let parity = self.builder.urem(n, two);
        let other = self.builder.iadd(one_less, parity);
        let triangle = self.builder.imul(half, other);
        let linear = self.builder.imul_imm(triangle, b.wrapping_add(c));
        result = self.builder.iadd(result, linear);
        if c != 0 {
            let three = self.builder.iconst(types::I64, 3);
            let third = self.builder.udiv(n, three);
            let residue = self.builder.urem(n, three);
            let first = self.builder.icmp_imm(IntCC::Equal, residue, 0);
            let last = self.builder.icmp_imm(IntCC::Equal, residue, 2);
            let two_less = self.builder.iadd_imm(n, -2);
            let x = self.builder.select(first, one_less, n);
            let y = self.builder.select(last, one_less, two_less);
            let pair = self.builder.imul(x, y);
            let product = self.builder.imul(third, pair);
            let term = self.builder.imul_imm(product, c);
            result = self.builder.iadd(result, term);
        }
        if d != 0 {
            let square = self.builder.imul(triangle, triangle);
            let cubic = self.builder.imul_imm(square, d);
            result = self.builder.iadd(result, cubic);
        }
        result
    }

    pub(super) fn emit_series(&mut self, series: Series) -> Result<Option<Terminator>, String> {
        let cursor = series.guard.as_ref().map(|(cursor, _)| cursor);
        for name in [&series.total, &series.limit].into_iter().chain(cursor) {
            if !self.variables.contains_key(name)
                || self.view_places.contains_key(name)
                || self.loan_locals.contains(name)
            {
                return Ok(None);
            }
        }
        let limit = self.load_root(&series.limit)?.values[0];
        let total = self.load_root(&series.total)?.values[0];
        let zero = self.builder.iconst(types::I64, 0);
        let positive = self.builder.icmp_imm(IntCC::SignedGreaterThan, limit, 0);
        let n = self.builder.select(positive, limit, zero);
        // Outside a helper's safe interval sum zero terms. The ordinary
        // loop starts from zero, with the filter and all checks intact.
        // Inside the interval resume at the end of the range.
        let n = if let Some((cursor, bound)) = &series.guard {
            let safe = self
                .builder
                .icmp_imm(IntCC::SignedLessThanOrEqual, n, *bound);
            let advance = self.builder.select(safe, n, zero);
            self.store_place(
                cursor,
                ValueRef {
                    values: vec![advance],
                    ty: DirectType::Scalar(ScalarKind::Int64),
                },
            )?;
            advance
        } else {
            n
        };
        let p = series.polynomial;
        let sum = if let Some(Filter {
            divisor,
            residue,
            exclude,
        }) = series.filter
        {
            // The selected indices are residue + divisor * k for
            // 0 <= k < count. All inputs to the division are unsigned.
            let any = self.builder.icmp_imm(IntCC::SignedGreaterThan, n, residue);
            let last = self.builder.iadd_imm(n, -1 - residue);
            let step = self.builder.iconst(types::I64, divisor);
            let groups = self.builder.udiv(last, step);
            let size = self.builder.iadd_imm(groups, 1);
            let count = self.builder.select(any, size, zero);
            let selected = self.sum_polynomial(p.progression(residue, divisor), count);
            if exclude {
                let all = self.sum_polynomial(p, n);
                self.builder.isub(all, selected)
            } else {
                selected
            }
        } else {
            self.sum_polynomial(p, n)
        };
        let value = self.builder.iadd(total, sum);
        self.store_place(
            &series.total,
            ValueRef {
                values: vec![value],
                ty: DirectType::Scalar(ScalarKind::Int64),
            },
        )?;
        Ok(series
            .guard
            .is_none()
            .then_some(Terminator::Goto(series.exit)))
    }
}

#[cfg(test)]
#[path = "native_codegen_series_tests.rs"]
mod tests;
