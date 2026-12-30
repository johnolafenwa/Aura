//! Evaluate a positive modular recurrence in groups. Over k steps of
//! `x = (x * a + v) % m` the coefficients of x and the k inputs are
//! successive powers of a, reduced modulo m. Thus one remainder suffices.
//! The planner bounds both the original checked operations and this
//! weighted sum. Runtime guards protect the initial state, storage and
//! any elements whose type alone does not supply the bound.
//!
//! The original loop handles the tail. A failed guard enters that loop
//! with the cursor and accumulator from before the unprocessed group.

use super::*;
use crate::mir::{instruction_place_mentions, terminator_place_mentions};

const WIDTH: usize = 8;

pub(super) struct Fold {
    list: String,
    cursor: String,
    limit: String,
    state: String,
    kind: ScalarElement,
    weights: Weights,
}

struct Weights {
    modulus: i64,
    // State, then elements in source order.
    coefficients: [i64; WIDTH + 1],
    max_element: i64,
}

impl Weights {
    fn checked(factor: i64, modulus: i64) -> Option<Self> {
        if factor < 1 || modulus <= 1 {
            return None;
        }
        // For x in [0, m), x*a and x*a+v must fit before every
        // original remainder. Every admitted v is nonnegative.
        let scalar = i64::MAX - (modulus - 1).checked_mul(factor)?;
        let mut coefficients = [1; WIDTH + 1];
        for i in (0..WIDTH).rev() {
            coefficients[i] = coefficients[i + 1] * factor % modulus;
        }
        let room = i64::MAX - (modulus - 1).checked_mul(coefficients[0])?;
        let total = coefficients[1..]
            .iter()
            .try_fold(0i64, |a, &b| a.checked_add(b))?;
        // All terms are nonnegative. Bounding the sum also bounds
        // each product and every intermediate addition.
        Some(Self {
            modulus,
            coefficients,
            max_element: scalar.min(room / total),
        })
    }
}

#[derive(Clone, Copy)]
enum Term {
    State,
    Item,
    Constant(i64),
    Product(i64),
    Sum(i64),
    Reduced(i64, i64),
}

fn assignment(instruction: &Instruction) -> Option<(&str, &Rvalue)> {
    let Instruction::Assign { target, value } = instruction else {
        return None;
    };
    Some((target, value))
}

/// Interpret the small assignment chain, requiring a single write to
/// the accumulator and no calls, observable checks or other effects.
fn recurrence<'a>(
    body: &'a BasicBlock,
    item: &'a str,
    kind: ScalarElement,
    ty: &impl Fn(&str) -> Option<&'a Type>,
    temps: &mut HashSet<&'a str>,
) -> Option<(&'a str, Weights)> {
    let (last, rest) = body.instructions.split_last()?;
    let (state, Rvalue::Use(Operand::Place(result))) = assignment(last)? else {
        return None;
    };
    let int = Type::named("int64");
    if state.contains('.') || temps.contains(state) || ty(state)? != &int {
        return None;
    }
    let mut terms = HashMap::from([(state, Term::State)]);
    terms.insert(item, Term::Item);
    for inst in rest {
        let (name, expr) = assignment(inst)?;
        if !name.starts_with("%t") || name == state || ty(name)? != &int || !temps.insert(name) {
            return None;
        }
        // Each local must feed the result exactly once. In particular
        // an unused, possibly overflowing calculation cannot disappear.
        let mut get = |arg: &Operand| match arg {
            Operand::Place(place) if place != item || kind == ScalarElement::Int64 => {
                terms.remove(place.as_str())
            }
            Operand::Int(n) => Some(Term::Constant(i64::try_from(*n).ok()?)),
            _ => None,
        };
        let term = match expr {
            Rvalue::Use(value) => get(value)?,
            Rvalue::Cast {
                value: Operand::Place(value),
                ty,
                ..
            } if value == item && ty == &int => terms.remove(item)?,
            Rvalue::Binary {
                op, left, right, ..
            } => match (op, get(left)?, get(right)?) {
                (BinaryOp::Mul, Term::State, Term::Constant(factor))
                | (BinaryOp::Mul, Term::Constant(factor), Term::State) => Term::Product(factor),
                (BinaryOp::Add, Term::Product(factor), Term::Item)
                | (BinaryOp::Add, Term::Item, Term::Product(factor)) => Term::Sum(factor),
                (BinaryOp::Mod, Term::Sum(factor), Term::Constant(modulus)) => {
                    Term::Reduced(factor, modulus)
                }
                _ => return None,
            },
            _ => return None,
        };
        terms.insert(name, term);
    }
    let Term::Reduced(factor, modulus) = terms.remove(result.as_str())? else {
        return None;
    };
    if !terms.is_empty() {
        return None;
    }
    Some((state, Weights::checked(factor, modulus)?))
}

pub(super) fn plans(function: &MirFunction) -> HashMap<String, Fold> {
    let blocks = function
        .blocks
        .iter()
        .map(|b| (b.label.as_str(), b))
        .collect();
    let types = function
        .local_types
        .iter()
        .map(|l| (l.name.as_str(), &l.ty))
        .chain(function.params.iter().map(|p| (p.name.as_str(), &p.ty)))
        .collect();
    function
        .blocks
        .iter()
        .filter_map(|entry| {
            let fold = plan(function, entry, &blocks, &types)?;
            Some((entry.label.clone(), fold))
        })
        .collect()
}

fn plan<'a>(
    function: &'a MirFunction,
    entry: &'a BasicBlock,
    blocks: &HashMap<&str, &'a BasicBlock>,
    types: &HashMap<&str, &'a Type>,
) -> Option<Fold> {
    let [.., length, start] = entry.instructions.as_slice() else {
        return None;
    };
    let (cursor, Rvalue::Use(Operand::Int(0))) = assignment(start)? else {
        return None;
    };
    let (
        limit,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::Len),
                    receiver: Some(Operand::Place(list)),
                    receiver_place: Some(source),
                },
            args,
            ..
        },
    ) = assignment(length)?
    else {
        return None;
    };
    if list != source || list.contains('.') || !args.is_empty() {
        return None;
    }
    let header = fills::next(entry, blocks)?;
    let [test] = header.instructions.as_slice() else {
        return None;
    };
    let (
        flag,
        Rvalue::Binary {
            op: BinaryOp::Less,
            left: Operand::Place(left),
            right: Operand::Place(right),
            ..
        },
    ) = assignment(test)?
    else {
        return None;
    };
    let Terminator::Branch {
        condition: Operand::Place(test),
        then_label,
        ..
    } = &header.terminator
    else {
        return None;
    };
    if flag != test || left != cursor || right != limit {
        return None;
    }
    let step = *blocks.get(then_label.as_str())?;
    let [Instruction::IndexInRange { list: bound, index }, read, advance] =
        step.instructions.as_slice()
    else {
        return None;
    };
    let (
        item,
        Rvalue::Call {
            callee:
                CallTarget::Runtime {
                    op: RuntimeOp::List(ListOp::IndexScalarUnchecked(kind)),
                    receiver: Some(Operand::Place(base)),
                    receiver_place: Some(place),
                },
            args,
            ..
        },
    ) = assignment(read)?
    else {
        return None;
    };
    let (
        updated,
        Rvalue::Binary {
            op: BinaryOp::Add,
            left: Operand::Place(old),
            right: Operand::Int(1),
            ..
        },
    ) = assignment(advance)?
    else {
        return None;
    };
    if [bound, base, place].iter().any(|s| *s != list)
        || index != cursor
        || updated != cursor
        || old != cursor
        || !matches!(args.first(), Some(MirArg { value:Operand::Place(at),writeback_place:None, ..}) if at == cursor)
        || !matches!(
            kind,
            ScalarElement::Uint8
                | ScalarElement::Uint16
                | ScalarElement::Uint32
                | ScalarElement::Int64
        )
    {
        return None;
    }
    let ty = |name: &str| types.get(name).copied();
    let Type::Named(name, args) = ty(list)? else {
        return None;
    };
    let [element] = args.as_slice() else {
        return None;
    };
    let int = Type::named("int64");
    if name != "list"
        || ty(item)? != element
        || ScalarElement::of(element)? != *kind
        || ty(cursor)? != &int
        || ty(limit)? != &int
    {
        return None;
    }
    let body = fills::next(step, blocks)?;
    let back = fills::next(body, blocks)?;
    if !matches!(back.instructions.as_slice(), [Instruction::Safepoint])
        || fills::next(back, blocks)?.label != header.label
    {
        return None;
    }
    let mut temps = HashSet::new();
    for temp in [item, flag, cursor, limit] {
        if !temp.starts_with("%t") || !temps.insert(temp) {
            return None;
        }
    }
    let (state, weights) = recurrence(body, item, *kind, &ty, &mut temps)?;
    if weights.max_element < 1 {
        return None;
    }
    if function.params.iter().any(|p| p.name == state) {
        return None;
    }
    // Nothing outside this loop may observe a temporary that the
    // grouped iterations skip. The cursor and limit are established in
    // the entry and the header always computes its test again.
    let mut mentions = Vec::new();
    for block in &function.blocks {
        if [body, step, header].iter().any(|b| std::ptr::eq(*b, block)) {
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
    Some(Fold {
        list: list.clone(),
        cursor: cursor.into(),
        limit: limit.into(),
        state: state.into(),
        kind: *kind,
        weights,
    })
}

impl FunctionCompiler<'_> {
    pub(super) fn emit_modular_fold(&mut self, fold: Fold) -> Result<(), String> {
        for name in [&fold.list, &fold.state, &fold.cursor, &fold.limit] {
            if !self.variables.contains_key(name)
                || self.view_places.contains_key(name)
                || self.loan_locals.contains(name)
                || self.scalar_stacks.contains_key(name)
            {
                return Ok(());
            }
        }
        let list = self.load_root(&fold.list)?.values[0];
        let initial = self.load_root(&fold.state)?.values[0];
        let end = self.load_root(&fold.limit)?.values[0];
        let start = self.builder.iconst(types::I64, 0);
        let width = WIDTH as i64;
        let weights = fold.weights;

        let available = self.builder.create_block();
        let body = self.builder.create_block();
        let done = self.builder.create_block();
        let index = self.builder.append_block_param(body, types::I64);
        let state = self.builder.append_block_param(body, types::I64);
        let resume = self.builder.append_block_param(done, types::I64);
        let result = self.builder.append_block_param(done, types::I64);
        let normalized = self
            .builder
            .icmp_imm(IntCC::UnsignedLessThan, initial, weights.modulus);
        let enough = self
            .builder
            .icmp_imm(IntCC::SignedGreaterThanOrEqual, end, width);
        let valid = self.builder.band(normalized, enough);
        self.builder
            .brif(valid, available, &[], done, &[start, initial]);

        self.builder.switch_to_block(available);
        self.builder.seal_block(available);
        let layout = aura_runtime::native_runtime::direct_list_layout();
        let (access, stride) = scalar_list_slot(fold.kind);
        let actual = self.builder.uload32(
            MemFlags::trusted_in(AliasClass::BoxAccess),
            list,
            layout.access_offset,
        );
        let viewed = self.builder.icmp_imm(IntCC::Equal, actual, access as i64);
        // Read no length or pointer until the access code proves this
        // list has an in-place, confined scalar view.
        let ready = self.builder.create_block();
        self.builder
            .brif(viewed, ready, &[], done, &[start, initial]);

        self.builder.switch_to_block(ready);
        self.builder.seal_block(ready);
        let len = self.builder.load(
            types::I64,
            MemFlags::trusted_in(AliasClass::BoxLen),
            list,
            layout.len_offset,
        );
        let elements = self.builder.load(
            types::I64,
            MemFlags::trusted_in(AliasClass::BoxElements),
            list,
            layout.elements_offset,
        );
        let covers = self
            .builder
            .icmp(IntCC::UnsignedGreaterThanOrEqual, len, end);
        let last = self.builder.iadd_imm(end, -width);
        self.builder
            .brif(covers, body, &[start, initial], done, &[start, initial]);

        self.builder.switch_to_block(body);
        let mut terms = Vec::with_capacity(WIDTH);
        for offset in 0..WIDTH {
            let at = self.builder.iadd_imm(index, offset as i64);
            let address = self.scalar_list_element(elements, at, stride);
            terms.push(self.load_list_element(fold.kind, address));
        }
        let max = match fold.kind {
            ScalarElement::Uint8 => u8::MAX as i64,
            ScalarElement::Uint16 => u16::MAX as i64,
            ScalarElement::Uint32 => u32::MAX as i64,
            _ => i64::MAX,
        };
        if fold.kind == ScalarElement::Int64 || max > weights.max_element {
            // The unsigned OR bounds each operand. Its sign bit also
            // rejects every negative input. A false miss is harmless.
            let combined = terms
                .iter()
                .copied()
                .reduce(|a, b| self.builder.bor(a, b))
                .unwrap();
            let fit = self.builder.icmp_imm(
                IntCC::UnsignedLessThanOrEqual,
                combined,
                weights.max_element,
            );
            let compute = self.builder.create_block();
            self.builder.brif(fit, compute, &[], done, &[index, state]);
            self.builder.switch_to_block(compute);
            self.builder.seal_block(compute);
        }
        let mut sum = self.builder.imul_imm(state, weights.coefficients[0]);
        for (input, &coefficient) in terms.into_iter().zip(&weights.coefficients[1..]) {
            let term = self.builder.imul_imm(input, coefficient);
            sum = self.builder.iadd(sum, term);
        }
        let modulus = self.builder.iconst(types::I64, weights.modulus);
        let reduced = self.builder.urem(sum, modulus);
        let next = self.builder.iadd_imm(index, width);
        let more = self
            .builder
            .icmp(IntCC::UnsignedLessThanOrEqual, next, last);
        self.builder
            .brif(more, body, &[next, reduced], done, &[next, reduced]);
        self.builder.seal_block(body);

        self.builder.switch_to_block(done);
        self.builder.seal_block(done);
        for (name, value) in [(&fold.cursor, resume), (&fold.state, result)] {
            self.store_place(
                name,
                ValueRef {
                    values: vec![value],
                    ty: DirectType::Scalar(ScalarKind::Int64),
                },
            )?;
        }
        Ok(())
    }
}

/// A floor remainder by a positive constant is in `0..modulus`.
/// Adding a whole number of moduli and reducing again gives the same
/// value. Only follow the actual SSA words, within one MIR block.
#[derive(Clone, Copy)]
pub(super) struct Remainder {
    modulus: i64,
    original: Val,
    shifted: Option<Val>,
}

impl FunctionCompiler<'_> {
    pub(super) fn signed_remainder(&mut self, input: Val, by: Val) -> Val {
        let divisor = self.integer_constant(by).filter(|&m| m > 0);
        if let Some(r) = self.remainder {
            if divisor == Some(r.modulus) && (input == r.original || Some(input) == r.shifted) {
                return r.original;
            }
        }
        let original = self.compile_signed_floor_divmod(input, by, false);
        self.remainder = divisor.map(|modulus| Remainder {
            modulus,
            original,
            shifted: None,
        });
        original
    }

    /// The original arithmetic and any trap still execute. Require the
    /// translation to fit even if the operation was allowed to wrap.
    pub(super) fn note_remainder_shift(
        &mut self,
        op: BinaryOp,
        left: Val,
        right: Val,
        result: Val,
    ) {
        let Some(r) = self.remainder else { return };
        let offset = match op {
            BinaryOp::Add if left == r.original => self.integer_constant(right),
            BinaryOp::Add if right == r.original => self.integer_constant(left),
            BinaryOp::Sub if left == r.original => {
                self.integer_constant(right).and_then(i64::checked_neg)
            }
            _ => None,
        };
        if offset.is_some_and(|c| c % r.modulus == 0 && c.checked_add(r.modulus - 1).is_some()) {
            self.remainder = Some(Remainder {
                shifted: Some(result),
                ..r
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modular_folds_preserve_checked_intermediates() {
        for (factor, modulus) in [
            (1, 2),
            (3, 17),
            (42, 31),
            (65537, 2147483647),
            (11, 997),
            (1, i64::MAX / 10),
        ] {
            let w = Weights::checked(factor, modulus).unwrap();
            for initial in [0, 1, modulus - 1] {
                let mut state = initial;
                let mut sum = initial.checked_mul(w.coefficients[0]).unwrap();
                for &coefficient in &w.coefficients[1..] {
                    state = state
                        .checked_mul(factor)
                        .unwrap()
                        .checked_add(w.max_element)
                        .unwrap()
                        % modulus;
                    sum = sum
                        .checked_add(coefficient.checked_mul(w.max_element).unwrap())
                        .unwrap();
                }
                assert_eq!(sum % modulus, state);
            }
        }
        for (factor, modulus) in [
            (0, 1),
            (-1, 10),
            (1, 0),
            (2, i64::MAX),
            (i64::MAX, 27),
            (99999, 9_000_000_001),
        ] {
            assert!(Weights::checked(factor, modulus).is_none());
        }
    }
}
